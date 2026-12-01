//! 控制端的直连（见 [`super`] 的模块说明）：被控端发来一轮候选地址和它的证书指纹（`HostMsg::Direct`），回答本端的
//! 地址和本端证书的指纹，通过三层递进穿透引擎建立直连：
//! 1. **阶段 1（0–1.2s）抗 DPI 双向 Disco Ping/Pong + `prflx` 实时发现**：立即向全部候选发送 36 字节认证 Disco Ping；
//!    任一候选（或未在候选表里的对端真实 NAT 映射 `prflx`）只要返回 Disco Ping/Pong，立刻为该地址开启 QUIC Long Header
//!    无特征掩码并直接向已确认畅通的洞口发起 mTLS 1.3 QUIC 握手；
//! 2. **旧版兼容回退（450ms / 1100ms）**：若对端未响应 Disco（例如官方 `v0.4.1`），自动回退发起明文 / 伪装 QUIC 握手；
//! 3. **阶段 2（1.2s 起，硬对称 NAT 提前至 400ms）Birthday Paradox 多端口突破**：对公网 IPv4 并发执行主 socket 随机端口喷射
//!    + 128 个轻量辅助 socket 池，攻克「随机对称型 NAT4 ↔ 端口受限 NAT3」。

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use airhand_proto::SessionLane;
use airhand_proto::session::DirectOffer;
use anyhow::Result;
use quinn::{Connection, Endpoint};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use super::birthday;
use super::disco::DiscoEvent;
use super::tls::{Cert, SERVER_NAME, client_config};
use super::{Paths, Punch, candidates, usable};
use crate::lanes::{Feed, accept_direct, open_lane};

/// 最多花这么久连被控端的直连（覆盖阶段 1 Disco + 阶段 2 Birthday Paradox + QUIC 握手）
const CONNECT_TIMEOUT: Duration = Duration::from_secs(14);
/// 若对端未响应 Disco（旧版 `v0.4.1` 或特殊过滤），在该延迟后启动兼容 QUIC 尝试
const LEGACY_WAVE1_DELAY: Duration = Duration::from_millis(450);
/// 第二波伪装 QUIC 回退延迟（应对远端单侧校园网 DPI 且 Disco 丢包的极端场景）
const LEGACY_WAVE2_DELAY: Duration = Duration::from_millis(1100);
/// 未收到 Disco 时启动阶段 2 生日悖论的延迟（已检测到硬对称 NAT 时提前触发）
const BIRTHDAY_DELAY_NORMAL: Duration = Duration::from_millis(1200);
const BIRTHDAY_DELAY_HARD_NAT: Duration = Duration::from_millis(400);
/// 控制端 Disco Ping 节拍
const PUNCH_EVERY: Duration = Duration::from_millis(150);
const PUNCHES: usize = 45;
/// 已验证洞口的 QUIC 握手若意外失败，允许隔一小段时间自动补拨一次
const REDIAL_MIN_GAP: Duration = Duration::from_millis(500);

/// 控制端会话的直连任务要的东西
pub(crate) struct Session {
    pub endpoint: Endpoint,
    pub punch: Punch,
    pub session_id: u64,
    /// 服务器看到的本机地址（`SessionGrant::observed`）
    pub observed: SocketAddr,
    /// 会话的两条路：直连通了接上去、断了拿下来
    pub paths: Paths,
    /// 直连上来的流、数据报交给这个会话
    pub feed: Feed,
    /// 被控端发来的候选地址（会话的读任务转过来的）
    pub offers: mpsc::Receiver<DirectOffer>,
    /// 回答被控端（`ControllerMsg::Direct`，排进命令队列）
    pub answer: Box<dyn Fn(DirectOffer) + Send + Sync>,
}

/// 会话的直连任务（见模块说明）。被控端不再发候选地址（会话结束）时返回
pub(crate) async fn run(s: Session) {
    let Session {
        endpoint,
        punch,
        session_id,
        observed,
        paths,
        feed,
        mut offers,
        answer,
    } = s;
    let cert = match Cert::generate() {
        Ok(c) => c,
        Err(e) => {
            warn!(session_id, "direct paths are unavailable: {e:#}");
            return;
        }
    };
    let mut next: Option<DirectOffer> = None;
    loop {
        let offer = match next.take() {
            Some(o) => o,
            None => match offers.recv().await {
                Some(o) => o,
                None => return,
            },
        };
        let started = Instant::now();
        let ours = candidates(&endpoint, &punch, paths.relay(), observed, offer.round).await;
        // 先注册 Disco 会话再发 answer：被控端一收到就会发 Disco Ping，确保首包即秒回 Pong
        let (disco_rx, disco_guard) = punch.register_disco(offer.cert, offer.round, false);
        let addrs = usable(&offer.addrs, &endpoint);
        info!(
            session_id,
            round = offer.round,
            ours = ?ours.addrs,
            theirs = ?addrs,
            hard_symmetric = ours.hard_symmetric,
            relay_masked = punch.relay_is_masked(),
            "host offered a direct P2P path"
        );
        answer(DirectOffer {
            round: offer.round,
            addrs: ours.addrs,
            cert: cert.fingerprint,
        });
        let conn = tokio::select! {
            c = connect(
                &endpoint,
                &punch,
                &cert,
                offer.cert,
                offer.round,
                &addrs,
                ours.hard_symmetric,
                disco_rx,
                birthday::Config::default(),
            ) => c,
            // 被控端已经开始下一轮了
            o = offers.recv() => {
                drop(disco_guard);
                next = o;
                if next.is_none() { return; }
                continue;
            }
        };
        drop(disco_guard);
        let (conn, aux_endpoint) = match conn {
            Ok(c) => c,
            Err(e) => {
                info!(
                    session_id,
                    round = offer.round,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "no direct path this round: {e:#}"
                );
                continue;
            }
        };
        // 被控端用的是这边开了控制通道的那一条：开不了就用不上
        let send = match open_lane(&conn, session_id, SessionLane::Control).await {
            Ok(s) => s,
            Err(e) => {
                debug!(session_id, "can't open the direct lanes: {e:#}");
                conn.close(0u32.into(), b"lanes");
                if let Some(ep) = aux_endpoint {
                    ep.close(0u32.into(), b"lanes");
                }
                continue;
            }
        };
        info!(
            session_id,
            round = offer.round,
            peer = %conn.remote_address(),
            via_birthday = aux_endpoint.is_some(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "direct path established"
        );
        let mut tasks = JoinSet::new();
        tasks.spawn(accept_direct(conn.clone(), session_id, feed.clone(), None));
        tasks.spawn(paths.attach(conn.clone(), send));
        tokio::select! {
            e = conn.closed() => info!(session_id, "direct path closed: {e}"),
            o = offers.recv() => next = o,
        }
        paths.detach();
        drop(tasks);
        conn.close(0u32.into(), b"closed");
        if let Some(ep) = aux_endpoint {
            ep.close(0u32.into(), b"closed");
        }
        if next.is_none() && offers.is_closed() {
            return;
        }
    }
}

fn is_local_or_mesh(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || (o[0] == 100 && (64..=127).contains(&o[1]))
        }
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// 往被控端的候选地址与实时发现的 `prflx` 地址建立直连（先连上的胜出；其余随之取消）。
/// 返回 `(Connection, Option<Endpoint>)`：若通过 Birthday Paradox 辅助 socket 胜出，调用方需保持辅助 `Endpoint` 存活。
#[allow(clippy::too_many_arguments)]
pub(super) async fn connect(
    endpoint: &Endpoint,
    punch: &Punch,
    cert: &Cert,
    host: [u8; 32],
    round: u32,
    addrs: &[SocketAddr],
    hard_symmetric: bool,
    mut disco_rx: mpsc::UnboundedReceiver<DiscoEvent>,
    birthday_cfg: birthday::Config,
) -> Result<(Connection, Option<Endpoint>)> {
    if addrs.is_empty() {
        anyhow::bail!("the host has no usable address");
    }
    let config = client_config(cert, host)?;
    let relay_masked = punch.relay_is_masked();
    let peer_pub = birthday::target_public_v4(addrs, birthday_cfg.allow_non_public);
    let birthday_delay = if hard_symmetric {
        BIRTHDAY_DELAY_HARD_NAT
    } else {
        BIRTHDAY_DELAY_NORMAL
    };

    let last_err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let res = tokio::time::timeout(CONNECT_TIMEOUT, async {
        // 立即发首轮 Disco Ping（0ms），让两端洞口第一时间建立
        for &addr in addrs {
            punch.send_disco_ping(addr, &host, round, false, false);
        }

        let mut attempts: JoinSet<Result<Connection, quinn::ConnectionError>> = JoinSet::new();
        let mut birthday_task: JoinSet<Result<(Connection, Endpoint)>> = JoinSet::new();
        let mut dialed_at: HashMap<SocketAddr, Instant> = HashMap::new();
        let mut punch_targets: Vec<SocketAddr> = addrs.to_vec();
        let mut known_set: HashSet<SocketAddr> = addrs.iter().copied().collect();
        let mut disco_seen = false;
        let mut legacy_wave1_fired = false;
        let mut legacy_wave2_fired = false;
        let mut birthday_started = false;
        let mut punch_count: usize = 1;

        let dial = |attempts: &mut JoinSet<Result<Connection, quinn::ConnectionError>>,
                    dialed_at: &mut HashMap<SocketAddr, Instant>,
                    addr: SocketAddr,
                    force: bool| {
            let now = Instant::now();
            if !force
                && dialed_at
                    .get(&addr)
                    .is_some_and(|t| now.duration_since(*t) < REDIAL_MIN_GAP)
            {
                return;
            }
            dialed_at.insert(addr, now);
            if let Ok(connecting) = endpoint.connect_with(config.clone(), addr, SERVER_NAME) {
                attempts.spawn(connecting);
            }
        };

        let punch_sleep = tokio::time::sleep(Duration::from_millis(40));
        tokio::pin!(punch_sleep);
        let legacy_wave1 = tokio::time::sleep(LEGACY_WAVE1_DELAY);
        tokio::pin!(legacy_wave1);
        let legacy_wave2 = tokio::time::sleep(LEGACY_WAVE2_DELAY);
        tokio::pin!(legacy_wave2);
        let birthday_sleep = tokio::time::sleep(birthday_delay);
        tokio::pin!(birthday_sleep);

        loop {
            tokio::select! {
                Some(ev) = disco_rx.recv() => {
                    let (peer, observed_self, supports_mask, from_aux, kind_label) = match ev {
                        DiscoEvent::Pong { from, observed, supports_mask, from_aux } => {
                            (from, observed, supports_mask, from_aux, "pong")
                        }
                        DiscoEvent::Ping { from, supports_mask, from_aux } => {
                            (from, None, supports_mask, from_aux, "ping")
                        }
                    };
                    let is_prflx = known_set.insert(peer);
                    if is_prflx {
                        punch_targets.push(peer);
                    }
                    if !disco_seen || is_prflx || from_aux {
                        info!(
                            round,
                            %peer,
                            ?observed_self,
                            kind = kind_label,
                            supports_mask,
                            from_aux,
                            prflx = is_prflx,
                            "controller verified P2P pinhole via Disco, dialing QUIC"
                        );
                    }
                    disco_seen = true;
                    if supports_mask {
                        punch.enable_mask_for(peer);
                    }
                    // 对已验证畅通的洞口立刻发起伪装 QUIC 握手（首包直接穿过已打开的双向 NAT 洞口）
                    dial(&mut attempts, &mut dialed_at, peer, false);
                }

                Some(done) = attempts.join_next(), if !attempts.is_empty() => {
                    match done {
                        Ok(Ok(conn)) => return Ok((conn, None)),
                        Ok(Err(e)) => {
                            debug!(round, "direct QUIC attempt failed: {e}");
                            *last_err.lock().unwrap() = Some(e.to_string());
                        }
                        Err(e) => {
                            *last_err.lock().unwrap() = Some(e.to_string());
                        }
                    }
                }

                Some(done) = birthday_task.join_next(), if !birthday_task.is_empty() => {
                    match done {
                        Ok(Ok((conn, aux_ep))) => return Ok((conn, Some(aux_ep))),
                        Ok(Err(e)) => {
                            debug!(round, "birthday controller task ended: {e:#}");
                            *last_err.lock().unwrap() = Some(format!("{e:#}"));
                        }
                        Err(e) => {
                            *last_err.lock().unwrap() = Some(e.to_string());
                        }
                    }
                }

                _ = &mut punch_sleep, if punch_count < PUNCHES => {
                    punch_count += 1;
                    for &addr in &punch_targets {
                        punch.send_disco_ping(addr, &host, round, false, false);
                    }
                    punch_sleep
                        .as_mut()
                        .reset(tokio::time::Instant::now() + PUNCH_EVERY);
                }

                _ = &mut legacy_wave1, if !legacy_wave1_fired => {
                    legacy_wave1_fired = true;
                    if !disco_seen {
                        debug!(
                            round,
                            relay_masked,
                            "no Disco reply yet, starting fallback QUIC wave 1"
                        );
                        for &addr in addrs {
                            // 若本端连中转已命中校园网 DPI，则对公网 WAN 候选直接启用 Long Header 掩码；
                            // 局域网/Tailscale 保留明文以兼容旧版 v0.4.1
                            if relay_masked && !is_local_or_mesh(addr.ip()) {
                                punch.enable_mask_for(addr);
                            }
                            dial(&mut attempts, &mut dialed_at, addr, true);
                        }
                    }
                }

                _ = &mut legacy_wave2, if !legacy_wave2_fired => {
                    legacy_wave2_fired = true;
                    if !disco_seen {
                        debug!(round, "no Disco reply yet, starting masked QUIC wave 2");
                        for &addr in addrs {
                            if !is_local_or_mesh(addr.ip()) {
                                punch.enable_mask_for(addr);
                            }
                            dial(&mut attempts, &mut dialed_at, addr, true);
                        }
                    }
                }

                _ = &mut birthday_sleep, if !birthday_started => {
                    birthday_started = true;
                    if !disco_seen && let Some(target_v4) = peer_pub {
                        info!(
                            round,
                            target = %target_v4,
                            hard_symmetric,
                            "Stage 1 Disco quiet, starting Stage 2 Birthday Paradox NAT4 punch"
                        );
                        let p = punch.clone();
                        let c = cert.clone_cert();
                        birthday_task.spawn(async move {
                            birthday::run_controller(p, target_v4, &c, host, round, birthday_cfg)
                                .await
                        });
                    }
                }
            }
        }
    })
    .await;
    match res {
        Ok(inner) => inner,
        Err(_) => match last_err.into_inner().unwrap() {
            Some(detail) => anyhow::bail!("timed out connecting the direct path (last: {detail})"),
            None => anyhow::bail!("timed out connecting the direct path"),
        },
    }
}
