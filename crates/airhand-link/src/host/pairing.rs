//! 被控端的配对（协议见 `airhand_proto::handshake` 的"配对"）：配对码、配对过的控制端、未成功尝试的预算。
//!
//! 桌面版和 Android 共用这一份，保存在哪里由平台决定（[`PairingStore`]：桌面版写 config.toml，Android 交给 Kotlin）：
//!
//! * 没配对过的控制端都要输入配对码（只凭控制码不行：服务器知道所有控制码）。配对码显示在本机上
//!   （桌面的托盘菜单、手机的"共享本机"页），从不经过服务器；
//! * 每次配对握手开始时先占一个名额：未成功的尝试（输错、中断、超时）加上在途的，最多 [`MAX_FAILURES`] 次。
//!   用完了就暂停配对（`locked`，保存下来，重启之后也一样），本机用户换一个配对码才恢复：中间人（包括中转服务器）
//!   一共只能猜这么几次；
//! * 换配对码、忘掉配对过的控制端之后，之前开始的握手不能再记住控制端（代际）；
//! * 更换控制码时配对码也换一个、配对过的控制端全部忘掉（[`Pairing::reset`]）。

use std::sync::Mutex;

use airhand_proto::handshake::PublicKey;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::secure::{PairingAttempt, hex, unhex32};

/// 未成功和在途的配对尝试合计上限
pub const MAX_FAILURES: u32 = 5;

/// 最多记住这么多个配对过的控制端（再多就忘掉最早的）
pub const MAX_PAIRED: usize = 64;

/// 配对过的控制端的名称最多这么多个字符
const MAX_NAME: usize = 64;

/// 配对过的一个控制端
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paired {
    /// 公钥（64 位小写十六进制）
    pub key: String,
    /// 它配对时报的名称
    pub name: String,
    /// 配对的时间（Unix 毫秒）
    pub since: i64,
    /// 来源标记：`"account"` 表示同账号云同步自动互信（踢出设备后自动吊销），`None` 表示手动 6 位码配对
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// 要保存、要显示的配对状态
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PairingState {
    /// 一次性临时配对码（[`airhand_proto::PAIRING_DIGITS`] 位数字，单次使用后自动换新、不记住设备）
    pub code: String,
    /// 永久连接码 / 固定访问密码（6 位数字，可选；使用后不换新，且会将该设备写入 `paired` 以便后续免密直连）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permanent_code: Option<String>,
    /// 有人多次输错，暂停了配对：本机用户换一个配对码才恢复
    pub locked: bool,
    pub paired: Vec<Paired>,
}

/// 配对状态保存在哪里、显示在哪里（各平台实现）
pub trait PairingStore: Send + Sync + 'static {
    /// 配对状态变了：保存下来，刷新界面。在配对状态的锁里调用，保存的顺序和变化的顺序一致；
    /// 不要在这里回头调用 [`Pairing`]。保存不了只能记日志：这次运行里照样有效
    fn changed(&self, state: &PairingState);
}

pub struct Pairing {
    state: Mutex<Inner>,
    store: Box<dyn PairingStore>,
}

struct Inner {
    saved: PairingState,
    /// 未成功几次（配对成功、换配对码时清零；不保存：重启之后从零数，但暂停是保存的）
    failures: u32,
    /// 在途的尝试
    pending: u32,
    /// 换配对码、忘掉配对过的控制端时加一：之前开始的尝试不能再提交
    generation: u64,
}

/// 新的配对码：[`airhand_proto::PAIRING_DIGITS`] 位随机数字
fn new_code() -> String {
    format!("{:06}", rand::random_range(0..1_000_000u32))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// 生成一个与旧配对码（以及可选的永久连接码）都不同的新 6 位随机数字
fn new_code_excluding2(prev: &str, other: Option<&str>) -> String {
    loop {
        let next = new_code();
        if next != prev && other != Some(next.as_str()) {
            return next;
        }
    }
}

/// 保存过的配对状态，去掉不对的：配对码不对就没有（[`Pairing::new`] 换一个新的），公钥不对的控制端去掉
fn sanitize(saved: Option<PairingState>) -> (Option<String>, Option<String>, bool, Vec<Paired>) {
    let Some(s) = saved else {
        return (None, None, false, Vec::new());
    };
    let permanent_code = s
        .permanent_code
        .as_deref()
        .and_then(airhand_proto::parse_pairing);
    // 若持久化数据中临时码与永久码意外相同，丢弃临时码让构造时重新生成，避免握手被误判为一次性配对
    let code = airhand_proto::parse_pairing(&s.code)
        .filter(|c| permanent_code.as_deref() != Some(c.as_str()));
    let mut paired: Vec<Paired> = s
        .paired
        .into_iter()
        .filter_map(|p| {
            let key = p.key.trim().to_ascii_lowercase();
            unhex32(&key)?;
            Some(Paired {
                key,
                name: p.name.chars().take(MAX_NAME).collect(),
                since: p.since,
                source: p.source,
            })
        })
        .collect();
    let extra = paired.len().saturating_sub(MAX_PAIRED);
    paired.drain(..extra);
    (code, permanent_code, s.locked, paired)
}

impl Pairing {
    /// `saved`：上次保存的。没有、或者配对码不对时生成一个新的配对码（并保存）
    pub fn new(saved: Option<PairingState>, store: impl PairingStore) -> Self {
        let (code, permanent_code, locked, paired) = sanitize(saved);
        let fresh = code.is_none();
        let pairing = Self {
            state: Mutex::new(Inner {
                saved: PairingState {
                    code: code.unwrap_or_else(|| new_code_excluding2("", permanent_code.as_deref())),
                    permanent_code,
                    // 新的配对码不会是暂停的
                    locked: locked && !fresh,
                    paired,
                },
                failures: 0,
                pending: 0,
                generation: 0,
            }),
            store: Box::new(store),
        };
        if fresh {
            let st = pairing.lock();
            pairing.store.changed(&st.saved);
        }
        pairing
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 现在的配对状态
    pub fn state(&self) -> PairingState {
        self.lock().saved.clone()
    }

    /// 本机用户换一个配对码：暂停的配对也随之恢复，之前开始的配对作废。配对过的控制端不受影响
    pub fn new_code(&self) {
        let mut st = self.lock();
        st.saved.code = new_code_excluding2(&st.saved.code, st.saved.permanent_code.as_deref());
        st.saved.locked = false;
        st.failures = 0;
        st.pending = 0;
        st.generation += 1;
        self.store.changed(&st.saved);
        info!("new pairing code");
    }

    /// 忘掉所有配对过的控制端：它们下次要重新输入配对码
    pub fn forget(&self) {
        let mut st = self.lock();
        st.saved.paired.clear();
        // 已经拿到旧授权、尚未提交的配对不能在清空之后重新加入
        st.pending = 0;
        st.generation += 1;
        self.store.changed(&st.saved);
        info!("forgot all paired controllers");
    }

    /// 忘掉指定的单个已配对控制端（按公钥匹配）：不影响其他已配对设备，也不更换当前配对码
    pub fn forget_one(&self, key: &str) -> bool {
        let target = key.trim().to_ascii_lowercase();
        if target.is_empty() {
            return false;
        }
        let mut st = self.lock();
        let before = st.saved.paired.len();
        st.saved.paired.retain(|p| p.key != target);
        if st.saved.paired.len() == before {
            return false;
        }
        // 避免尚未提交的旧配对握手把刚移除的设备重新写回
        st.pending = 0;
        st.generation += 1;
        self.store.changed(&st.saved);
        info!("forgot one paired controller");
        true
    }

    /// 设置或关闭 6 位永久连接码（传入 `None` 或空串关闭；传入 6 位数字启用并解除锁定）
    pub fn set_permanent_code(&self, raw: Option<&str>) -> Result<(), &'static str> {
        let parsed = match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(s) => match airhand_proto::parse_pairing(s) {
                Some(valid) => Some(valid),
                None => return Err("permanent code must be 6 digits"),
            },
        };
        let mut st = self.lock();
        // 防止永久连接码与当前一次性临时码撞码（否则握手会优先命中临时码分支而不记住设备）
        if parsed.as_deref() == Some(st.saved.code.as_str()) {
            st.saved.code = new_code_excluding2(&st.saved.code, parsed.as_deref());
        }
        st.saved.permanent_code = parsed;
        st.saved.locked = false;
        st.failures = 0;
        st.pending = 0;
        st.generation += 1;
        self.store.changed(&st.saved);
        info!(enabled = st.saved.permanent_code.is_some(), "updated permanent pairing code");
        Ok(())
    }

    /// 随机生成一个新的 6 位永久连接码（与当前临时码、旧永久码均不相同）
    pub fn new_permanent_code(&self) {
        let mut st = self.lock();
        let next = loop {
            let candidate = new_code();
            if candidate != st.saved.code
                && st.saved.permanent_code.as_deref() != Some(candidate.as_str())
            {
                break candidate;
            }
        };
        st.saved.permanent_code = Some(next);
        st.saved.locked = false;
        st.failures = 0;
        st.pending = 0;
        st.generation += 1;
        self.store.changed(&st.saved);
        info!("generated new permanent pairing code");
    }

    /// 更换控制码：配对码也换一个，配对过的控制端全部忘掉（永久连接码一并清除，避免旧码继续可用）
    pub fn reset(&self) {
        let mut st = self.lock();
        let next = new_code_excluding2(&st.saved.code, None);
        st.saved = PairingState {
            code: next,
            permanent_code: None,
            locked: false,
            paired: Vec::new(),
        };
        st.failures = 0;
        st.pending = 0;
        st.generation += 1;
        self.store.changed(&st.saved);
        info!("new pairing code, forgot all paired controllers");
    }

    /// 原子地占一个配对名额；暂停了、预算用完了为 `None`（见 [`crate::secure::Gate::begin_pairing`]）
    pub fn begin(&self) -> Option<Box<dyn PairingAttempt + '_>> {
        let mut st = self.lock();
        if st.saved.locked || st.failures + st.pending >= MAX_FAILURES {
            return None;
        }
        st.pending += 1;
        Some(Box::new(Attempt {
            pairing: self,
            code: st.saved.code.clone(),
            permanent_code: st.saved.permanent_code.clone(),
            generation: st.generation,
            completed: false,
        }))
    }

    /// 这个控制端配对过
    pub fn is_known(&self, key: &PublicKey) -> bool {
        let k = hex(key);
        self.lock().saved.paired.iter().any(|p| p.key == k)
    }

    #[cfg(test)]
    fn pending(&self) -> u32 {
        self.lock().pending
    }
}

struct Attempt<'a> {
    pairing: &'a Pairing,
    code: String,
    permanent_code: Option<String>,
    generation: u64,
    completed: bool,
}

impl PairingAttempt for Attempt<'_> {
    fn code(&self) -> &str {
        &self.code
    }

    fn permanent_code(&self) -> Option<&str> {
        self.permanent_code.as_deref()
    }

    fn complete(mut self: Box<Self>, key: PublicKey, name: &str) -> bool {
        let mut st = self.pairing.lock();
        if st.generation != self.generation || st.saved.locked {
            return false;
        }
        st.pending -= 1;
        self.completed = true;
        // 6 位一次性控制码仅限本次会话有效：不写入永久已配对列表，
        // 握手通过后立即轮换新码并递增代际，断开后同一设备再次连接仍需输入新码。
        let _ = (key, name);
        st.failures = 0;
        st.saved.code = new_code_excluding2(&st.saved.code, st.saved.permanent_code.as_deref());
        st.pending = 0;
        st.generation += 1;
        self.pairing.store.changed(&st.saved);
        info!("one-time pairing succeeded; rotated code without persisting controller");
        true
    }

    fn complete_permanent(mut self: Box<Self>, key: PublicKey, name: &str) -> bool {
        let mut st = self.pairing.lock();
        if st.generation != self.generation || st.saved.locked || st.saved.permanent_code.is_none() {
            return false;
        }
        st.pending -= 1;
        self.completed = true;
        // 永久连接码：保持固定不变，并将该控制端写入已配对列表，后续可直接免密连接（也可在已配对列表里单独删除）
        let k = hex(&key);
        let paired = &mut st.saved.paired;
        paired.retain(|p| p.key != k);
        paired.push(Paired {
            key: k,
            name: name.chars().take(MAX_NAME).collect(),
            since: now_ms(),
            source: None,
        });
        let extra = paired.len().saturating_sub(MAX_PAIRED);
        paired.drain(..extra);
        st.failures = 0;
        self.pairing.store.changed(&st.saved);
        info!("permanent pairing succeeded; persisted paired controller");
        true
    }
}

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let mut st = self.pairing.lock();
        if st.generation != self.generation {
            return;
        }
        st.pending -= 1;
        st.failures += 1;
        warn!(failures = st.failures, "a pairing attempt did not complete");
        if st.failures >= MAX_FAILURES && !st.saved.locked {
            st.saved.locked = true;
            self.pairing.store.changed(&st.saved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure::Identity;
    use std::sync::Arc;

    /// 记下每次保存的状态
    #[derive(Clone, Default)]
    struct Saved(Arc<Mutex<Vec<PairingState>>>);

    impl PairingStore for Saved {
        fn changed(&self, state: &PairingState) {
            self.0.lock().unwrap().push(state.clone());
        }
    }

    impl Saved {
        fn last(&self) -> PairingState {
            self.0.lock().unwrap().last().cloned().unwrap()
        }
        fn count(&self) -> usize {
            self.0.lock().unwrap().len()
        }
    }

    fn key() -> PublicKey {
        *Identity::generate().public()
    }

    /// 第一次没有配对码：生成一个并保存；保存过的照样用，不对的去掉
    #[test]
    fn loads_or_creates_the_state() {
        let store = Saved::default();
        let p = Pairing::new(None, store.clone());
        assert_eq!(store.count(), 1);
        assert_eq!(store.last(), p.state());
        assert_eq!(p.state().code.len(), airhand_proto::PAIRING_DIGITS);

        let good = hex(&key());
        let saved = PairingState {
            code: "482 913".into(),
            permanent_code: None,
            locked: true,
            paired: vec![
                Paired {
                    key: good.to_ascii_uppercase(),
                    name: "x".repeat(100),
                    since: 1,
                    source: None,
                },
                Paired {
                    key: "not a key".into(),
                    name: "bad".into(),
                    since: 2,
                    source: None,
                },
            ],
        };
        let store = Saved::default();
        let p = Pairing::new(Some(saved.clone()), store.clone());
        assert_eq!(store.count(), 0, "nothing changed, nothing to save");
        let s = p.state();
        assert_eq!((s.code.as_str(), s.locked), ("482913", true));
        assert_eq!(s.paired.len(), 1);
        assert_eq!(s.paired[0].key, good);
        assert_eq!(s.paired[0].name.chars().count(), MAX_NAME);
        assert!(p.begin().is_none(), "paused pairing stays paused");

        // 配对码坏了：换一个新的（不暂停），配对过的照样记得
        let p = Pairing::new(
            Some(PairingState {
                code: "12".into(),
                ..saved
            }),
            store.clone(),
        );
        assert!(!p.state().locked);
        assert_eq!(store.last(), p.state());
        assert_eq!(p.state().paired.len(), 1);
    }

    #[test]
    fn wrong_codes_pause_pairing_until_a_new_code() {
        let store = Saved::default();
        let p = Pairing::new(None, store.clone());
        let attempts: Vec<_> = (0..MAX_FAILURES).map(|_| p.begin().unwrap()).collect();
        assert_eq!(attempts[0].code(), p.state().code);
        assert!(
            p.begin().is_none(),
            "in-flight attempts already reserve the budget"
        );
        drop(attempts);
        assert!(p.begin().is_none());
        assert!(p.state().locked);
        assert!(store.last().locked, "the pause is saved");
        p.new_code();
        assert!(!p.state().locked);
        assert!(!store.last().locked);

        // 换配对码、忘掉配对过的、更换控制码之后，之前开始的尝试全部作废
        let stale = p.begin().unwrap();
        p.new_code();
        let k = key();
        assert!(!stale.complete(k, "stale"));
        assert!(!p.is_known(&k));
        let before = p.state().code;
        assert!(p.begin().unwrap().complete(k, "PC"));
        // 一次性控制码不写入永久已配对列表，但立刻轮换新码
        assert!(!p.is_known(&k));
        assert!(store.last().paired.is_empty());
        assert_ne!(p.state().code, before);
        let stale = p.begin().unwrap();
        p.forget();
        assert!(!stale.complete(k, "stale"));
        assert!(!p.is_known(&k));
        let code = p.state().code;
        let stale = p.begin().unwrap();
        p.reset();
        assert!(!stale.complete(k, "stale"));
        assert!(!p.is_known(&k));
        assert_ne!(p.state().code, code);
        assert_eq!(p.pending(), 0);
        assert!(store.last().paired.is_empty());
    }

    /// 已保存的配对列表在加载时自动限制数量上限（丢弃最早条目）
    #[test]
    fn paired_controllers_loaded_from_state_are_bounded() {
        let first = key();
        let mut entries = vec![Paired {
            key: hex(&first),
            name: "first".into(),
            since: 1,
            source: None,
        }];
        for i in 0..MAX_PAIRED {
            entries.push(Paired {
                key: hex(&key()),
                name: format!("d{i}"),
                since: (i + 2) as i64,
                source: None,
            });
        }
        let p = Pairing::new(
            Some(PairingState {
                code: "123456".into(),
                permanent_code: None,
                locked: false,
                paired: entries,
            }),
            Saved::default(),
        );
        assert_eq!(p.state().paired.len(), MAX_PAIRED);
        assert!(!p.is_known(&first));
    }

    /// 一次性控制码严格单次有效：握手成功后立即换新码且不记住该设备，并发旧码和断开后重连均被拒绝
    #[test]
    fn pairing_code_is_single_use_and_rotates_on_success() {
        let store = Saved::default();
        let p = Pairing::new(None, store.clone());
        let first_code = p.state().code;

        let a1 = p.begin().unwrap();
        let a2 = p.begin().unwrap();
        assert_eq!(a1.code(), first_code);
        assert_eq!(a2.code(), first_code);

        let k1 = key();
        let k2 = key();
        assert!(a1.complete(k1, "FirstPC"));
        // 关键：一次性控制码不加入已配对列表，断开后再次连接必须重新输入新码
        assert!(!p.is_known(&k1));
        assert!(p.state().paired.is_empty());

        // 成功后配对码已立即轮换并保存
        let rotated_code = p.state().code;
        assert_ne!(rotated_code, first_code);
        assert_eq!(store.last().code, rotated_code);
        assert_eq!(p.pending(), 0);

        // 之前拿着旧码并发开始的第二次尝试不能再成功
        assert!(!a2.complete(k2, "SecondPC"));
        assert!(!p.is_known(&k2));

        // 同一设备或新设备必须使用轮换后的新码，成功后再次轮换且仍不持久化
        let a3 = p.begin().unwrap();
        assert_eq!(a3.code(), rotated_code);
        assert!(a3.complete(k2, "SecondPC"));
        assert!(!p.is_known(&k2));
        assert_ne!(p.state().code, rotated_code);
    }

    /// 选择性删除单个已配对设备：仅移除目标设备，保留其余设备且不更换当前配对码
    #[test]
    fn forget_one_removes_only_target_and_keeps_pairing_code() {
        let store = Saved::default();
        let (k1, k2, k3) = (key(), key(), key());
        let p = Pairing::new(
            Some(PairingState {
                code: "654321".into(),
                permanent_code: None,
                locked: false,
                paired: vec![
                    Paired { key: hex(&k1), name: "WorkPC".into(), since: 1, source: None },
                    Paired { key: hex(&k2), name: "Phone".into(), since: 2, source: None },
                    Paired { key: hex(&k3), name: "Laptop".into(), since: 3, source: None },
                ],
            }),
            store.clone(),
        );
        assert_eq!(p.state().paired.len(), 3);

        let code_before = p.state().code;
        let stale = p.begin().unwrap();
        let saves_before = store.count();

        // 大小写和首尾空白兼容，仅删除 k2
        let k2_hex = format!("  {}  ", hex(&k2).to_ascii_uppercase());
        assert!(p.forget_one(&k2_hex));
        assert_eq!(store.count(), saves_before + 1);
        assert!(p.is_known(&k1));
        assert!(!p.is_known(&k2));
        assert!(p.is_known(&k3));
        assert_eq!(p.state().paired.len(), 2);
        // 配对码保持不变
        assert_eq!(p.state().code, code_before);
        // 删除前开始的在途握手全部作废
        assert!(!stale.complete(k2, "Phone"));
        assert!(!p.is_known(&k2));

        // 再次删除或删除不存在的 key 返回 false 且不触发额外保存
        assert!(!p.forget_one(&hex(&k2)));
        assert!(!p.forget_one(""));
        assert!(!p.forget_one("not-a-key"));
        assert_eq!(store.count(), saves_before + 1);
    }

    /// 永久连接码：固定不变、成功后将设备写入已配对列表，并可随时自定义或关闭
    #[test]
    fn permanent_code_persists_paired_device_and_stays_fixed() {
        let store = Saved::default();
        let p = Pairing::new(None, store.clone());
        assert!(p.state().permanent_code.is_none());

        assert!(p.set_permanent_code(Some("12345")).is_err());
        assert!(p.set_permanent_code(Some("886622")).is_ok());
        assert_eq!(p.state().permanent_code.as_deref(), Some("886622"));

        let k1 = key();
        let temp_before = p.state().code;
        let a1 = p.begin().unwrap();
        assert_eq!(a1.permanent_code(), Some("886622"));
        assert!(a1.complete_permanent(k1, "FriendPC"));
        // 永久连接码不变、临时码不变、设备已持久化到已配对列表
        assert_eq!(p.state().permanent_code.as_deref(), Some("886622"));
        assert_eq!(p.state().code, temp_before);
        assert!(p.is_known(&k1));
        assert_eq!(p.state().paired.len(), 1);
        assert_eq!(p.state().paired[0].name, "FriendPC");

        // 关闭永久连接码后，已配对的设备依然有效（可单独删除），但新设备无法再用旧永久码
        assert!(p.set_permanent_code(None).is_ok());
        assert!(p.state().permanent_code.is_none());
        assert!(p.is_known(&k1));
        assert!(p.forget_one(&hex(&k1)));
        assert!(!p.is_known(&k1));
    }

    #[test]
    fn permanent_code_never_collides_with_temp_code() {
        let store = Saved::default();
        let p = Pairing::new(None, store.clone());
        let initial_temp = p.state().code.clone();

        // 将永久码设为与当前临时码相同：临时码必须立即轮换，避免握手误判
        p.set_permanent_code(Some(&initial_temp)).unwrap();
        let st = p.state();
        assert_eq!(st.permanent_code.as_deref(), Some(initial_temp.as_str()));
        assert_ne!(st.code, initial_temp);

        // 从外部损坏/手动编辑的配置加载撞码状态时，也必须自动错开
        let p2 = Pairing::new(
            Some(PairingState {
                code: "123456".into(),
                permanent_code: Some("123456".into()),
                locked: false,
                paired: vec![],
            }),
            Saved::default(),
        );
        let st2 = p2.state();
        assert_eq!(st2.permanent_code.as_deref(), Some("123456"));
        assert_ne!(st2.code, "123456");
    }
}
