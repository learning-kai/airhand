//! 远端文件系统浏览（资源管理器、任意路径读写与预览）及远端交互式终端协议消息。
//!
//! 两者复用已建立的端到端加密会话（含 `transfer_only` 轻连接，无需打开桌面视频流）：
//! - `FsReq` / `FsResp` 走 `SessionLane::Bulk`（单帧上限 2 MB，读写分块默认 ≤ 256 KB）；
//! - `TermCtrl` 走 `SessionLane::Control`（低延迟敲键），`TermHost` 走 `SessionLane::Bulk`（不阻塞控制帧）。
//! - 线上 CBOR 用 `minicbor::bytes` 原样打包二进制；与界面之间的 JSON 用 Base64 字符串编码字节，紧凑高效。

use minicbor::{Decode, Encode};
use serde::{Deserialize, Serialize};

/// 单次远端文件读/写块的最大字节数（留足 CBOR / AEAD / Base64 裕量）
pub const FS_MAX_CHUNK: usize = 256 * 1024;
/// 单次终端输入最大字节数（保证落在 `MAX_CONTROL_MSG` 内）
pub const TERM_MAX_INPUT: usize = 16 * 1024;

/// 远端文件系统的根入口（磁盘盘符、常用目录快捷方式等）
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FsRoot {
    #[n(0)]
    pub label: String,
    #[n(1)]
    pub path: String,
    /// `"drive"` 或 `"shortcut"`
    #[n(2)]
    pub kind: String,
}

/// 远端目录列表中的一项
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FsEntry {
    #[n(0)]
    pub name: String,
    #[n(1)]
    pub path: String,
    #[n(2)]
    pub is_dir: bool,
    #[n(3)]
    pub size: u64,
    /// 最后修改时间（Unix 毫秒）
    #[n(4)]
    #[serde(default)]
    pub mtime: Option<u64>,
}

/// 控制端 → 被控端：远端文件浏览/读写请求
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FsReq {
    /// 获取盘符与常用目录快捷入口
    #[n(0)]
    Roots,
    /// 列出指定路径内容（空串时返回盘符/根目录列表）
    #[n(1)]
    List {
        #[n(0)]
        path: String,
    },
    /// 从 `offset` 起读取最多 `len` 字节（用于文件预览与下载）
    #[n(2)]
    Read {
        #[n(0)]
        path: String,
        #[n(1)]
        offset: u64,
        #[n(2)]
        len: u32,
    },
    /// 向远端路径写入一块数据（`truncate && offset == 0` 时覆盖/新建，之后分块追加）
    #[n(3)]
    Write {
        #[n(0)]
        path: String,
        #[n(1)]
        offset: u64,
        #[cbor(n(2), with = "minicbor::bytes")]
        #[serde(with = "serde_b64")]
        data: Vec<u8>,
        #[n(3)]
        #[serde(default)]
        truncate: bool,
    },
    /// 新建目录（自动创建缺失父目录）
    #[n(4)]
    Mkdir {
        #[n(0)]
        path: String,
    },
    /// 删除文件或目录（目录递归删除）
    #[n(5)]
    Delete {
        #[n(0)]
        path: String,
    },
    /// 重命名或移动文件/目录
    #[n(6)]
    Rename {
        #[n(0)]
        from: String,
        #[n(1)]
        to: String,
    },
    /// 请求主屏低分辨率 JPEG 预览缩略图（仅已认证同账号/已配对会话可用，绝不唤醒熄屏或触发锁屏）
    #[n(7)]
    Snapshot {
        #[n(0)]
        max_width: u16,
        #[n(1)]
        quality: u8,
    },
}

/// 被控端 → 控制端：远端文件请求响应
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FsResp {
    #[n(0)]
    Roots {
        #[n(0)]
        roots: Vec<FsRoot>,
        #[n(1)]
        home: String,
        #[n(2)]
        sep: String,
    },
    #[n(1)]
    Listing {
        #[n(0)]
        path: String,
        #[n(1)]
        #[serde(default)]
        parent: Option<String>,
        #[n(2)]
        entries: Vec<FsEntry>,
    },
    #[n(2)]
    Data {
        #[cbor(n(0), with = "minicbor::bytes")]
        #[serde(with = "serde_b64")]
        data: Vec<u8>,
        #[n(1)]
        offset: u64,
        #[n(2)]
        total: u64,
        #[n(3)]
        eof: bool,
    },
    #[n(3)]
    Ok {
        #[n(0)]
        #[serde(default)]
        written: u64,
    },
    #[n(4)]
    Err {
        #[n(0)]
        message: String,
    },
    /// 主屏缩略图响应（`data` 为 JPEG 字节；锁屏/防窥/熄屏时 `data` 为空）
    #[n(5)]
    Snapshot {
        #[cbor(n(0), with = "minicbor::bytes")]
        #[serde(with = "serde_b64")]
        data: Vec<u8>,
        #[n(1)]
        width: u16,
        #[n(2)]
        height: u16,
        #[n(3)]
        #[serde(default)]
        locked: bool,
    },
}

/// 控制端 → 被控端：远端终端控制命令
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TermCtrl {
    /// 打开一个新的交互式终端会话
    #[n(0)]
    Open {
        #[n(0)]
        term_id: u32,
        #[n(1)]
        cols: u16,
        #[n(2)]
        rows: u16,
        #[n(3)]
        #[serde(default)]
        cwd: Option<String>,
        #[n(4)]
        #[serde(default)]
        shell: Option<String>,
        /// 是否以管理员权限打开终端（Windows 服务模式下使用登录用户的提权管理员令牌或 SYSTEM 令牌）
        #[n(5)]
        #[serde(default)]
        elevated: Option<bool>,
    },
    /// 向终端写入原始按键/字节流（UTF-8 或 VT 序列）
    #[n(1)]
    Input {
        #[n(0)]
        term_id: u32,
        #[cbor(n(1), with = "minicbor::bytes")]
        #[serde(with = "serde_b64")]
        data: Vec<u8>,
    },
    /// 调整终端行列尺寸
    #[n(2)]
    Resize {
        #[n(0)]
        term_id: u32,
        #[n(1)]
        cols: u16,
        #[n(2)]
        rows: u16,
    },
    /// 关闭并结束指定终端进程
    #[n(3)]
    Close {
        #[n(0)]
        term_id: u32,
    },
}

/// 被控端 → 控制端：远端终端事件
#[derive(Encode, Decode, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TermHost {
    #[n(0)]
    Opened {
        #[n(0)]
        term_id: u32,
        #[n(1)]
        shell: String,
        #[n(2)]
        cwd: String,
    },
    #[n(1)]
    Output {
        #[n(0)]
        term_id: u32,
        #[cbor(n(1), with = "minicbor::bytes")]
        #[serde(with = "serde_b64")]
        data: Vec<u8>,
    },
    #[n(2)]
    Exited {
        #[n(0)]
        term_id: u32,
        #[n(1)]
        #[serde(default)]
        code: Option<i32>,
    },
    #[n(3)]
    Error {
        #[n(0)]
        term_id: u32,
        #[n(1)]
        message: String,
    },
}

/// 零依赖标准 Base64 编解码（仅用于 JSON 桥接；CBOR 线上传输保持原生字节数组）。
mod serde_b64 {
    use serde::{Deserializer, Serializer, de};

    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        let mut i = 0;
        while i < bytes.len() {
            let b0 = bytes[i] as u32;
            let b1 = if i + 1 < bytes.len() {
                bytes[i + 1] as u32
            } else {
                0
            };
            let b2 = if i + 2 < bytes.len() {
                bytes[i + 2] as u32
            } else {
                0
            };
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            if i + 1 < bytes.len() {
                out.push(TABLE[((n >> 6) & 63) as usize] as char);
            } else {
                out.push('=');
            }
            if i + 2 < bytes.len() {
                out.push(TABLE[(n & 63) as usize] as char);
            } else {
                out.push('=');
            }
            i += 3;
        }
        s.serialize_str(&out)
    }

    fn val(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let raw = <String as serde::Deserialize>::deserialize(d)?;
        let clean: Vec<u8> = raw
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        if clean.is_empty() {
            return Ok(Vec::new());
        }
        if clean.len() % 4 != 0 {
            return Err(de::Error::custom("invalid base64 length"));
        }
        let mut out = Vec::with_capacity((clean.len() / 4) * 3);
        for chunk in clean.chunks_exact(4) {
            let v0 = val(chunk[0]).ok_or_else(|| de::Error::custom("bad base64 char"))?;
            let v1 = val(chunk[1]).ok_or_else(|| de::Error::custom("bad base64 char"))?;
            let pad2 = chunk[2] == b'=';
            let pad3 = chunk[3] == b'=';
            let v2 = if pad2 {
                0
            } else {
                val(chunk[2]).ok_or_else(|| de::Error::custom("bad base64 char"))?
            };
            let v3 = if pad3 {
                0
            } else {
                val(chunk[3]).ok_or_else(|| de::Error::custom("bad base64 char"))?
            };
            let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
            out.push(((n >> 16) & 0xff) as u8);
            if !pad2 {
                out.push(((n >> 8) & 0xff) as u8);
            }
            if !pad3 {
                out.push((n & 0xff) as u8);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_and_term_roundtrip_cbor_and_json() {
        let req = FsReq::Write {
            path: "C:\\temp\\hello.txt".into(),
            offset: 0,
            data: b"hello world!".to_vec(),
            truncate: true,
        };
        let cbor = minicbor::to_vec(&req).unwrap();
        assert_eq!(minicbor::decode::<FsReq>(&cbor).unwrap(), req);
        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains("\"op\":\"write\""));
        assert!(json.contains("aGVsbG8gd29ybGQh"));
        assert_eq!(serde_json::from_str::<FsReq>(&json).unwrap(), req);

        let ev = TermHost::Output {
            term_id: 7,
            data: vec![0x1b, b'[', b'3', b'2', b'm', b'O', b'K'],
        };
        let cbor2 = minicbor::to_vec(&ev).unwrap();
        assert_eq!(minicbor::decode::<TermHost>(&cbor2).unwrap(), ev);
        let json2 = serde_json::to_string(&ev).unwrap();
        assert_eq!(serde_json::from_str::<TermHost>(&json2).unwrap(), ev);

        let snap_req = FsReq::Snapshot {
            max_width: 480,
            quality: 68,
        };
        let snap_req_cbor = minicbor::to_vec(&snap_req).unwrap();
        assert_eq!(minicbor::decode::<FsReq>(&snap_req_cbor).unwrap(), snap_req);
        let snap_req_json = serde_json::to_string(&snap_req).unwrap();
        assert_eq!(serde_json::from_str::<FsReq>(&snap_req_json).unwrap(), snap_req);

        let snap_resp = FsResp::Snapshot {
            data: vec![0xff, 0xd8, 0xff, 0xd9],
            width: 480,
            height: 270,
            locked: false,
        };
        let snap_resp_cbor = minicbor::to_vec(&snap_resp).unwrap();
        assert_eq!(
            minicbor::decode::<FsResp>(&snap_resp_cbor).unwrap(),
            snap_resp
        );
        let snap_resp_json = serde_json::to_string(&snap_resp).unwrap();
        assert_eq!(
            serde_json::from_str::<FsResp>(&snap_resp_json).unwrap(),
            snap_resp
        );
    }
}
