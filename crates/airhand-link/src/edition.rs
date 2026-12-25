//! 发行版默认地址与锁定策略（优先读取编译期 `AIRHAND_*` 环境变量 / CI Secrets，未设置时回退到默认个人中转节点）。

pub const EDITION_SERVER: &str = match option_env!("AIRHAND_SERVER") {
    Some(server) if !server.is_empty() => server,
    _ => "121.43.180.198:4433",
};
pub const EDITION_SERVER_FP: &str = match option_env!("AIRHAND_SERVER_FP") {
    Some(fingerprint) if !fingerprint.is_empty() => fingerprint,
    _ => "55eb6103075a55d9cf97e3ca91bfcca36094dbdb4aee5ba070c2552541f94b47",
};
pub const EDITION_SCANDROP_URL: &str = match option_env!("AIRHAND_SCANDROP_URL") {
    Some(url) if !url.is_empty() => url,
    _ => "http://121.43.180.198:8899",
};
pub const EDITION_AUTH_URL: &str = "";
pub const EDITION_LOCK_SERVERS: bool = false;
pub const EDITION_UPDATE_REPO: &str = "learning-kai/airhand";
