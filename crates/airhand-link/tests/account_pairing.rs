//! Keep the process-wide account requirement isolated from the standalone tests.
#![cfg(feature = "client")]

use std::time::{SystemTime, UNIX_EPOCH};

use airhand_link::secure::{
    self, Admission, Gate, Identity, InitiatorParams, PairingAttempt, ResponderParams,
};
use airhand_link::{Problem, account_pairing, wire};
use airhand_proto::handshake::{Confirm, PublicKey};
use airhand_proto::session::{QualitySettings, StreamView};

struct Host {
    identity: Identity,
    known: PublicKey,
    requires_account: bool,
}

struct Pin;

impl PairingAttempt for Pin {
    fn code(&self) -> &str {
        "462318"
    }
    fn complete(self: Box<Self>, _: PublicKey, _: &str) -> bool {
        true
    }
}

impl Gate for Host {
    fn identity(&self) -> Identity {
        self.identity.clone()
    }
    fn is_known(&self, key: &PublicKey) -> bool {
        self.known == *key
    }
    fn begin_pairing(&self) -> Option<Box<dyn PairingAttempt + '_>> {
        Some(Box::new(Pin))
    }
    fn account_binding_required(&self) -> bool {
        self.requires_account
    }
    fn approve_pairing(
        &self,
        _: secure::PairingApproval,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        Box::pin(async { true })
    }
}

fn activate(account: Option<&str>) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    account_pairing::set_active(account.map(|key| {
        serde_json::from_value(serde_json::json!({
            "account_id": key,
            "current": key.repeat(32),
            "previous": key.repeat(32),
            "expires_at": now + 60_000,
        }))
        .unwrap()
    }));
}

async fn connect(
    me: &Identity,
    host: &dyn Gate,
    account: Option<&str>,
    peer_account: Option<&str>,
    pairing: Option<&str>,
) -> Result<Admission, Problem> {
    let intro = secure::controller_intro(
        "controller",
        "test",
        QualitySettings::default(),
        false,
        vec![StreamView::display(1)],
        false,
    );
    activate(account);
    let (initiator, init) = secure::initiate(InitiatorParams {
        code: 123_456,
        me,
        host_key: Some(*host.identity().public()),
        pairing,
        intro: &intro,
    })
    .unwrap();
    let (client, server) = tokio::io::duplex(1 << 16);
    let (mut cr, mut cw) = tokio::io::split(client);
    let (mut hr, mut hw) = tokio::io::split(server);
    activate(peer_account);
    let responder = async move {
        let result = secure::respond(
            &init,
            &mut hw,
            async { Ok(&mut hr) },
            ResponderParams {
                code: 123_456,
                gate: host,
                approval_id: Some(1),
            },
        )
        .await;
        activate(account);
        let (mut session, _) = result?;
        let mut confirm = Vec::new();
        wire::read_frame(&mut hr, 1 << 16, &mut confirm).await?;
        session.opener.open(&mut confirm)?;
        let _: Confirm = airhand_proto::framing::decode_known(&confirm)?;
        Ok::<_, anyhow::Error>(session.admission)
    };
    let controller = async move { initiator.finish(&mut cr, &mut cw).await };
    let (client_result, host_result) = tokio::join!(controller, responder);
    client_result.map_err(|err| Problem::from_error(err, Problem::failed))?;
    Ok(host_result.unwrap())
}

#[tokio::test]
async fn only_confirmed_same_account_known_devices_skip_the_pin() {
    account_pairing::require_account();
    let me = Identity::generate();
    let mut host = Host {
        identity: Identity::generate(),
        known: *me.public(),
        requires_account: true,
    };
    let a = Some("ab");
    let b = Some("cd");
    assert_eq!(
        connect(&me, &host, a, a, None).await.unwrap(),
        Admission::Known
    );
    for (local, remote) in [(a, b), (a, None), (None, a), (None, None)] {
        assert!(matches!(
            connect(&me, &host, local, remote, None).await,
            Err(Problem::PairingRequired)
        ));
    }
    assert_eq!(
        connect(&me, &host, a, b, Some("462318")).await.unwrap(),
        Admission::Paired
    );
    assert!(matches!(
        connect(&me, &host, a, b, None).await,
        Err(Problem::PairingRequired)
    ));
    assert!(matches!(
        connect(&Identity::generate(), &host, a, a, None).await,
        Err(Problem::PairingRequired)
    ));
    // A legacy host accepts a known key without returning an account proof.
    host.requires_account = false;
    assert!(matches!(
        connect(&me, &host, a, None, None).await,
        Err(Problem::PairingRequired)
    ));

    // Host lease expired/stale during sleep or Doze: on-demand refresher restores the same-account
    // lease and completes Known admission without asking for a pairing code, while a different
    // account still fails with PairingRequired.
    host.requires_account = true;
    account_pairing::register_refresher(Some(std::sync::Arc::new(|| activate(Some("ab")))));
    assert_eq!(
        connect(&me, &host, a, None, None).await.unwrap(),
        Admission::Known
    );
    // A different host account must not be repaired by the old account's
    // refresher and must fall back to an explicit pairing attempt.
    account_pairing::register_refresher(None);
    assert!(matches!(
        connect(&me, &host, a, Some("99"), None).await,
        Err(Problem::PairingRequired)
    ));
    assert!(matches!(
        connect(&me, &host, b, None, None).await,
        Err(Problem::PairingRequired)
    ));
    // Signal refresher (Windows --agent IPC / Android JNI): non-blocking signal updates lease on a
    // separate thread while refresh_now awaits watch::Receiver::changed() asynchronously.
    account_pairing::register_signal_refresher(Some(std::sync::Arc::new(|| {
        // The agent may reconnect and publish a temporary empty lease first.
        activate(None);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            activate(Some("ab"));
        });
    })));
    assert_eq!(
        connect(&me, &host, a, None, None).await.unwrap(),
        Admission::Known
    );
    account_pairing::register_refresher(None);
    account_isolation_scenarios().await;
    lan_guest_scenarios().await;
}

struct LocalStore;
impl airhand_link::host::PairingStore for LocalStore {
    fn changed(&self, _: &airhand_link::host::PairingState) {}
}

// A duplex stream keeps both endpoints alive after a refusal. An actual LAN
// listener drops its last connection handle as soon as HostStreams::open exits.
async fn lan_guest_scenarios() {
    use airhand_link::controller::establish_direct;
    use airhand_link::direct_listen::{DirectListener, dial_direct};
    use airhand_link::host::{
        Acks, Flows, Pairing, PairingState, PairingStore, Platform, Request, Start, serve,
    };
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::{Notify, watch};
    use tokio::time::timeout;

    struct Approvals(watch::Sender<Option<u64>>);
    impl PairingStore for Approvals {
        fn changed(&self, _: &PairingState) {}
        fn approvals_changed(&self, pending: &[secure::PairingApproval]) {
            self.0.send_replace(pending.first().map(|p| p.id));
        }
    }

    // Drive the production session through confirmation and teardown without a capture device.
    struct GuestSession(Arc<Notify>);
    impl Platform for GuestSession {
        type Event = ();
        fn acks(&self) -> Arc<dyn Acks> {
            Arc::new(Flows::default())
        }
        fn confirmed(&mut self) {
            self.0.notify_one();
        }
        async fn start(&mut self, _: Start) -> anyhow::Result<()> {
            Ok(())
        }
        async fn request(&mut self, _: Request) -> anyhow::Result<()> {
            Ok(())
        }
        async fn next_event(&mut self) {
            std::future::pending().await
        }
        async fn event(&mut self, _: ()) -> anyhow::Result<()> {
            unreachable!()
        }
        async fn stop(self) {}
    }

    let confirmed = Arc::new(Notify::new());
    let ready = confirmed.clone();
    let (tx, mut approval) = watch::channel(None);
    let host = Arc::new(IsolatedHost {
        identity: Identity::generate(),
        pairing: Pairing::new(None, Approvals(tx)),
        allow: false.into(),
        approvals: 0.into(),
        local_decision: true,
    });
    let gate = host.clone();
    let listener = DirectListener::start(
        0,
        secure::hex(host.identity.public()),
        "host".into(),
        "Windows".into(),
        false,
        move |inc| {
            let gate = gate.clone();
            let ready = ready.clone();
            async move {
                let _ = serve(inc, &*gate, 4, 4, |admitted, _| {
                    assert!(admitted.rotate_pairing_code_after_session);
                    GuestSession(ready)
                })
                .await;
            }
        },
    ).unwrap();
    let target = format!("127.0.0.1:{}", listener.port());
    let guest = Identity::generate();
    let dial = async |pin: Option<&str>, saved: bool| {
        activate(Some("cd"));
        let intro = secure::controller_intro("guest", "Android", Default::default(), false, vec![], false);
        let (initiator, init) = secure::initiate(InitiatorParams {
            code: airhand_proto::DIRECT_PAIRING_CODE,
            me: &guest,
            host_key: saved.then(|| *host.identity.public()),
            pairing: pin,
            intro: &intro,
        }).unwrap();
        activate(Some("ab"));
        let dialed = dial_direct(&target, init).await.unwrap();
        let mut session = establish_direct(&dialed.router, &dialed.conn, dialed.session_id, initiator)
            .await
            .map_err(|e| Problem::from_error(e, Problem::failed))?;
        confirmed.notified().await;
        let pin = pin.expect("guest admission requires the PIN");
        assert_eq!(host.pairing.state().code, pin);
        session.control.0.finish().unwrap();
        timeout(Duration::from_secs(2), async {
            while host.pairing.state().code == pin {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the dedicated control stream ended but the old pairing code is still valid");
        Ok(())
    };
    let pin = host.pairing.state().code;
    let wrong = if pin == "000000" { "111111" } else { "000000" };
    for saved in [true, false] {
        assert_eq!(dial(None, saved).await, Err(Problem::PairingRequired));
    }
    assert_eq!(dial(Some(wrong), true).await, Err(Problem::PairingFailed));
    assert!(approval.borrow().is_none());
    // Closing the controller while the approval is on screen must dismiss it.
    let cancelled = async {
        let mut pending = std::pin::pin!(dial(Some(&pin), true));
        tokio::select! {
            _ = approval.wait_for(Option::is_some) => {}
            result = &mut pending => panic!("admission before approval: {result:?}"),
        }
    };
    timeout(Duration::from_secs(3), cancelled).await.unwrap();
    timeout(Duration::from_secs(3), approval.wait_for(Option::is_none))
        .await.expect("disconnect must cancel the prompt").unwrap();
    for allow in [false, true] {
        let decide = async {
            let id = approval.wait_for(Option::is_some).await.unwrap().unwrap();
            if allow {
                // A human can take longer than a normal handshake step.
                tokio::time::sleep(secure::STEP_TIMEOUT + Duration::from_millis(100)).await;
            }
            host.pairing.decide_approval(id, allow);
        };
        let result = timeout(secure::STEP_TIMEOUT + Duration::from_secs(4), async {
            tokio::join!(dial(Some(&pin), true), decide).0
        }).await.expect("a local decision must reach the controller promptly");
        assert_eq!(result, if allow { Ok(()) } else { Err(Problem::ConnectionRejected) });
        assert!(approval.borrow().is_none());
        assert!(!host.pairing.is_known(guest.public()));
        assert_eq!(dial(None, true).await, Err(Problem::PairingRequired));
    }
    assert_eq!(dial(Some(&pin), true).await, Err(Problem::PairingFailed));
    assert!(approval.borrow().is_none());
}

struct IsolatedHost {
    identity: Identity,
    pairing: airhand_link::host::Pairing,
    allow: std::sync::atomic::AtomicBool,
    approvals: std::sync::atomic::AtomicUsize,
    local_decision: bool,
}

impl Gate for IsolatedHost {
    fn guest_pairing_session_ended(&self) {
        self.pairing.rotate_shared_code();
    }
    fn identity(&self) -> Identity {
        self.identity.clone()
    }
    fn is_known(&self, key: &PublicKey) -> bool {
        self.pairing.is_known(key)
    }
    fn is_known_for_account(&self, key: &PublicKey, account: Option<&str>) -> bool {
        self.pairing.is_known_for_account(key, account)
    }
    fn begin_pairing(&self) -> Option<Box<dyn PairingAttempt + '_>> {
        self.pairing.begin()
    }
    fn approve_pairing(
        &self,
        request: secure::PairingApproval,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        use std::sync::atomic::Ordering;
        self.approvals.fetch_add(1, Ordering::Relaxed);
        if self.local_decision {
            return Box::pin(self.pairing.approve(request));
        }
        let allowed = self.allow.load(Ordering::Relaxed);
        Box::pin(async move { allowed })
    }
}

async fn account_isolation_scenarios() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let host = IsolatedHost {
        identity: Identity::generate(),
        pairing: airhand_link::host::Pairing::new(None, LocalStore),
        allow: AtomicBool::new(true),
        approvals: AtomicUsize::new(0),
        local_decision: false,
    };
    let owner = Identity::generate();
    let guest = Identity::generate();
    let pin = host.pairing.state().code;
    assert_eq!(
        connect(&owner, &host, Some("ab"), Some("ab"), Some(&pin))
            .await
            .unwrap(),
        Admission::Paired
    );
    assert_eq!(host.approvals.load(Ordering::Relaxed), 0);
    assert_eq!(
        connect(&owner, &host, Some("ab"), Some("ab"), None)
            .await
            .unwrap(),
        Admission::Known
    );
    for _ in 0..2 {
        assert!(matches!(
            connect(&guest, &host, Some("cd"), Some("ab"), None).await,
            Err(Problem::PairingRequired)
        ));
        assert_eq!(
            connect(&guest, &host, Some("cd"), Some("ab"), Some(&pin))
                .await
                .unwrap(),
            Admission::Paired
        );
    }
    assert_eq!(host.approvals.load(Ordering::Relaxed), 2);
    assert!(!host.pairing.is_known(guest.public()));
    host.allow.store(false, Ordering::Relaxed);
    assert!(matches!(
        connect(&guest, &host, Some("cd"), Some("ab"), Some(&pin)).await,
        Err(Problem::ConnectionRejected)
    ));
    assert!(!host.pairing.is_known(guest.public()));
    let previous_guest_code = host.pairing.state().code;
    host.pairing.rotate_shared_code();
    assert_ne!(host.pairing.state().code, previous_guest_code);
    assert!(
        host.pairing
            .is_known_for_account(owner.public(), Some("ab"))
    );
    assert_eq!(
        connect(&owner, &host, Some("ab"), Some("ab"), None)
            .await
            .unwrap(),
        Admission::Known
    );
    assert!(matches!(
        connect(&owner, &host, Some("cd"), Some("ab"), None).await,
        Err(Problem::PairingRequired)
    ));
    assert!(matches!(
        connect(&owner, &host, Some("ab"), Some("cd"), None).await,
        Err(Problem::PairingRequired)
    ));
    // Correct PIN with revoked host login still needs an authenticated host.
    assert!(matches!(
        connect(
            &guest,
            &host,
            Some("cd"),
            None,
            Some(&host.pairing.state().code)
        )
        .await,
        Err(Problem::ConnectionRejected)
    ));
}
