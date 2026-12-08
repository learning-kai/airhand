//! 发行版默认地址与锁定策略（公开源码不含私有服务地址，发布构建时由 CI Secrets / `AIRHAND_*` 环境变量注入）。

pub const EDITION_SERVER: &str = "121.43.180.198:4433";
pub const EDITION_SERVER_FP: &str = "55eb6103075a55d9cf97e3ca91bfcca36094dbdb4aee5ba070c2552541f94b47";
pub const EDITION_SCANDROP_URL: &str = "http://121.43.180.198:8899";
pub const EDITION_AUTH_URL: &str = "";
pub const EDITION_LOCK_SERVERS: bool = false;
pub const EDITION_UPDATE_REPO: &str = "learning-kai/airhand";
pub const EDITION_UPDATE_TOKEN: &str = "";
