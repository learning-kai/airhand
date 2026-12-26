//! UIKit can suspend the WebKit process before it suspends the native QUIC session.
//! Keep the native connection alive during a short app switch. Never extend the
//! host's ACK timeout or authorize a new session on the strength of a resume.

use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

const PAUSE: Duration = Duration::from_secs(12);
const RESUME: Duration = Duration::from_secs(4);

#[derive(Clone, Copy)]
enum Phase {
    Active,
    Paused(Instant),
    Resuming(Instant),
}

pub struct AppSwitch(watch::Sender<Phase>);

pub static APP_SWITCH: LazyLock<AppSwitch> =
    LazyLock::new(|| AppSwitch(watch::Sender::new(Phase::Active)));

impl AppSwitch {
    pub fn set_paused(&self, paused: bool) {
        self.0.send_if_modified(|phase| {
            match (*phase, paused) {
                (Phase::Paused(_), false) => *phase = Phase::Resuming(Instant::now() + RESUME),
                (Phase::Active | Phase::Resuming(_), true) => {
                    *phase = Phase::Paused(Instant::now() + PAUSE)
                }
                _ => return false,
            }
            true
        });
    }

    pub(super) fn in_transition(&self) -> bool {
        match *self.0.borrow() {
            Phase::Active => false,
            Phase::Paused(until) | Phase::Resuming(until) => Instant::now() < until,
        }
    }

    /// Backpressure stays in the bounded console queue until WebKit can read again.
    /// The subscription is only needed while paused, never on the normal frame path.
    pub(crate) async fn wait_for_webkit(&self) {
        if !matches!(*self.0.borrow(), Phase::Paused(_)) {
            return;
        }
        let mut state = self.0.subscribe();
        loop {
            let Phase::Paused(until) = *state.borrow_and_update() else {
                return;
            };
            if Instant::now() >= until
                || tokio::time::timeout_at(until, state.changed())
                    .await
                    .is_err()
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn resumes_on_foreground_and_bounds_a_missing_notification() {
        let switch = AppSwitch(watch::Sender::new(Phase::Active));
        assert!(!switch.in_transition());
        switch.set_paused(true);
        let wake = async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            switch.set_paused(false);
        };
        let start = Instant::now();
        tokio::join!(switch.wait_for_webkit(), wake);
        assert_eq!(start.elapsed(), Duration::from_secs(3));
        assert!(switch.in_transition());
        tokio::time::advance(RESUME).await;
        assert!(!switch.in_transition());
        switch.set_paused(true);
        let start = Instant::now();
        switch.wait_for_webkit().await;
        assert_eq!(start.elapsed(), PAUSE);
        assert!(!switch.in_transition());
    }
}
