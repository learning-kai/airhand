//! 发行版默认地址与锁定策略（公开源码不含私有服务器 IP、指纹与地址，发布构建时通过 GitHub Actions Secrets / `AIRHAND_*` 环境变量注入）。

pub const EDITION_SERVER: &str = match option_env!("AIRHAND_SERVER") {
    Some(server) if !server.is_empty() => server,
    _ => "",
};
pub const EDITION_SERVER_FP: &str = match option_env!("AIRHAND_SERVER_FP") {
    Some(fingerprint) if !fingerprint.is_empty() => fingerprint,
    _ => "",
};
pub const EDITION_SCANDROP_URL: &str = match option_env!("AIRHAND_SCANDROP_URL") {
    Some(url) if !url.is_empty() => url,
    _ => "",
};
pub const EDITION_AUTH_URL: &str = "";
pub const EDITION_LOCK_SERVERS: bool = false;
pub const EDITION_UPDATE_REPO: &str = "learning-kai/airhand";
