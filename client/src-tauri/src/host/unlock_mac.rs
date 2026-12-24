use airhand_proto::session::UnlockSecret;
use std::sync::Mutex;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn yunshu_submit_lock_password(bytes: *const u8, len: usize, submit: bool) -> bool;
}

const RETRY_INTERVAL: Duration = Duration::from_secs(30);
static LAST_ATTEMPT: Mutex<Option<Instant>> = Mutex::new(None);

pub fn reset_failures() {
    *LAST_ATTEMPT.lock().unwrap() = None;
}

pub fn submit_password(secret: &UnlockSecret, submit: bool) -> u64 {
    if secret.0.is_empty()
        || secret.0.len() > 512
        || secret.0.chars().any(char::is_control)
        || super::macos::screen_locked() != Some(true)
    {
        return 0;
    }
    super::power::wake_display();
    let mut last = LAST_ATTEMPT.lock().unwrap();
    let now = Instant::now();
    if let Some(previous) = *last {
        let delay = RETRY_INTERVAL.saturating_sub(now.duration_since(previous));
        if !delay.is_zero() {
            return delay.as_secs().max(1);
        }
    }
    drop(last);
    let submitted =
        unsafe { yunshu_submit_lock_password(secret.0.as_ptr(), secret.0.len(), submit) };
    if submitted {
        *LAST_ATTEMPT.lock().unwrap() = Some(Instant::now());
    } else {
        tracing::info!("macOS login window does not expose an accessible password field");
    }
    0
}
