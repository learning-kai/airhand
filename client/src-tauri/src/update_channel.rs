use serde::{Deserialize, Serialize};

/// 更新通道
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Channel {
    /// 只升级到正式版（默认）
    #[default]
    Stable,
    /// 也升级到预发布版（`-rc.N`）
    Prerelease,
}

impl Channel {
    /// 配置文件里的写法（`update_channel`）
    pub fn code(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Prerelease => "prerelease",
        }
    }

    /// [`Channel::code`] 反过来，认不出来时为 `None`
    pub fn from_code(code: &str) -> Option<Channel> {
        match code.trim() {
            "stable" => Some(Channel::Stable),
            "prerelease" => Some(Channel::Prerelease),
            _ => None,
        }
    }
}
