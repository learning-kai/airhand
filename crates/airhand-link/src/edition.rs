//! 发行版默认地址与锁定策略（公开源码不含私有服务地址，发布构建时由 CI Secrets / `AIRHAND_*` 环境变量注入）。

pub const EDITION_SERVER: &str = match option_env!("AIRHAND_SERVER") {
    Some(server) => server,
    None => "",
};
pub const EDITION_SERVER_FP: &str = match option_env!("AIRHAND_SERVER_FP") {
    Some(fingerprint) => fingerprint,
    None => "",
};
pub const EDITION_SCANDROP_URL: &str = "";
pub const EDITION_AUTH_URL: &str = "";
pub const EDITION_LOCK_SERVERS: bool = false;
pub const EDITION_UPDATE_REPO: &str = "learning-kai/airhand";
