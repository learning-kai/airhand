//! 共享跨平台纯 Rust SSH / SFTP / 实时主机探针核心（Windows / macOS / Linux / Android 共用）。
//!
//! 基于 `russh` (`ring` 后端，零 OpenSSL 依赖) 与 `russh-sftp`：
//! - 兼容 Tailscale (`100.x.y.z` / `*.ts.net` / Tailscale SSH 免密)、局域网与公网 IP/域名；
//! - 支持密码、私钥（OpenSSH PEM / PuTTY PPK + 口令）、Keyboard-Interactive（PAM/2FA）与多跳 JumpHost (`ProxyJump`)；
//! - 单条 SSH 多路复用连接同时承载交互式 PTY、SFTP 文件管理与 LumeTerm 风格无代理 Linux 系统探针（CPU/RAM/Load/Disk）。

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use russh::client::{self, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key};
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SshPowerAction {
    Restart,
    Shutdown,
}

impl SshPowerAction {
    fn command(self) -> &'static str {
        match self {
            Self::Restart => "systemctl reboot",
            Self::Shutdown => "systemctl poweroff",
        }
    }
}

fn power_exit_result(status: Option<u32>, stderr: &[u8]) -> Result<()> {
    match status {
        Some(0) => Ok(()),
        Some(code) => {
            let reason: String = String::from_utf8_lossy(stderr).chars()
                .filter(|c| !c.is_control() || *c == ' ').take(240).collect();
            bail!("SSH power request returned exit status {code}. {reason}")
        }
        None => bail!("SSH closed without an exit status; the power request outcome is unknown"),
    }
}
use tokio::sync::{Mutex as AsyncMutex, RwLock, mpsc};
use tracing::{debug, info, warn};

/// 扫描到的 Tailscale / 局域网 SSH 可用主机信息
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredSshHost {
    pub host: String,
    pub dns_name: String,
    pub hostname: String,
    pub os: String,
    pub port: u16,
    pub network: String,
    pub ssh_open: bool,
    pub tailscale_ssh: bool,
    pub banner: String,
    pub rtt_ms: Option<u32>,
}

const SSH_BANNER_TIMEOUT: Duration = Duration::from_millis(1200);
const SSH_BANNER_MAX_BYTES: usize = 8192;
const SSH_BANNER_MAX_LINE_BYTES: usize = 255;
const SSH_CLIENT_IDENTIFICATION: &[u8] = b"SSH-2.0-Airhand_Probe\r\n";

/// Read the SSH identification line after any permitted pre-banner lines.
/// SSH peers may split the identification string across TCP packets. Bound both
/// the total preamble and each line so an arbitrary service cannot hold the
/// probe open indefinitely or make it buffer an unbounded response.
async fn exchange_ssh_identification(stream: &mut TcpStream) -> std::io::Result<Option<String>> {
    stream.write_all(SSH_CLIENT_IDENTIFICATION).await?;

    let mut reader = BufReader::new(stream);
    let mut consumed = 0;
    let mut line = Vec::with_capacity(SSH_BANNER_MAX_LINE_BYTES);

    loop {
        let byte = reader.read_u8().await?;
        consumed += 1;
        if consumed > SSH_BANNER_MAX_BYTES {
            return Ok(None);
        }

        if byte == b'\n' {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.starts_with(b"SSH-") {
                if !line.is_ascii() {
                    return Ok(None);
                }
                return Ok(String::from_utf8(line).ok());
            }
            line.clear();
            continue;
        }

        line.push(byte);
        if line.len() > SSH_BANNER_MAX_LINE_BYTES {
            return Ok(None);
        }
    }
}

/// 并发探测单个目标的 SSH 端口（默认 22），验证 TCP 连通性、测量 RTT 并严格校验 `SSH-` 协议横幅：
/// 避免手机关闭 Tailscale 时被 Clash/Mihomo 代理 TUN 假接管 TCP SYN-ACK 造成“22 端口开放”误报。
pub async fn probe_ssh_host(host: String, port: u16, timeout_ms: u64) -> (bool, String, Option<u32>) {
    let addr = format_host_port(&host, port);
    let started = std::time::Instant::now();
    let timeout = Duration::from_millis(timeout_ms.clamp(300, 5000));
    let mut stream = match tokio::time::timeout(timeout, TcpStream::connect(&addr)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) => {
            debug!(host = %host, port, error = %error, "SSH probe connection failed");
            return (false, String::new(), None);
        }
        Err(_) => {
            debug!(host = %host, port, "SSH probe connection timed out");
            return (false, String::new(), None);
        }
    };
    let rtt = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
    if let Err(error) = stream.set_nodelay(true) {
        debug!(host = %host, port, error = %error, "SSH probe could not disable Nagle's algorithm");
    }
    let banner = match tokio::time::timeout(
        SSH_BANNER_TIMEOUT,
        exchange_ssh_identification(&mut stream),
    )
    .await
    {
        Ok(Ok(Some(banner))) => banner,
        Ok(Ok(None)) => {
            debug!(host = %host, port, "SSH probe received an invalid identification line");
            String::new()
        }
        Ok(Err(error)) => {
            debug!(host = %host, port, error = %error, "SSH probe identification exchange failed");
            return (false, String::new(), None);
        }
        Err(_) => {
            debug!(host = %host, port, "SSH probe identification exchange timed out");
            String::new()
        }
    };
    // 只有真正收到 `SSH-` 协议横幅才判定为 SSH 开放，过滤透明代理假握手（SYN-ACK 后无横幅/RST）
    if !banner.starts_with("SSH-") {
        return (false, String::new(), None);
    }
    (true, banner, Some(rtt))
}

/// 并发探测一组候选主机（Android 与桌面端均可用），采用足够宽裕的超时以兼容海外/冷启动 Tailscale DERP 握手。
pub async fn probe_ssh_targets(targets: Vec<(String, String, String, u16)>) -> Vec<DiscoveredSshHost> {
    let mut handles = Vec::with_capacity(targets.len());
    for (host, dns_name, os, port) in targets.into_iter().take(128) {
        let p = if port == 0 { 22 } else { port };
        handles.push(tokio::spawn(async move {
            let (open, banner, rtt_ms) = probe_ssh_host(host.clone(), p, 3000).await;
            let ts_ssh = banner.to_ascii_lowercase().contains("tailscale");
            let hostname = if !dns_name.is_empty() {
                dns_name.split('.').next().unwrap_or(&host).to_string()
            } else {
                host.clone()
            };
            DiscoveredSshHost {
                network: classify_network(&host).to_string(),
                host,
                dns_name,
                hostname,
                os,
                port: p,
                ssh_open: open,
                tailscale_ssh: ts_ssh,
                banner,
                rtt_ms,
            }
        }));
    }
    let mut out = Vec::new();
    for h in handles {
        if let Ok(item) = h.await {
            out.push(item);
        }
    }
    out.sort_by(|a, b| {
        b.ssh_open
            .cmp(&a.ssh_open)
            .then_with(|| b.tailscale_ssh.cmp(&a.tailscale_ssh))
            .then_with(|| a.rtt_ms.unwrap_or(9999).cmp(&b.rtt_ms.unwrap_or(9999)))
    });
    out
}

#[cfg(not(target_os = "ios"))]
fn tailscale_cli_candidates() -> Vec<String> {
    if cfg!(windows) {
        vec![
            "tailscale".into(),
            r"C:\Program Files\Tailscale\tailscale.exe".into(),
            r"C:\Program Files (x86)\Tailscale\tailscale.exe".into(),
        ]
    } else if cfg!(target_os = "macos") {
        let mut list = vec![
            "tailscale".into(),
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale".into(),
            "/opt/homebrew/bin/tailscale".into(),
            "/usr/local/bin/tailscale".into(),
        ];
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                list.push(format!(
                    "{trimmed}/Applications/Tailscale.app/Contents/MacOS/Tailscale"
                ));
            }
        }
        list
    } else {
        vec![
            "tailscale".into(),
            "/usr/bin/tailscale".into(),
            "/usr/local/bin/tailscale".into(),
        ]
    }
}

/// 以有界超时执行 `tailscale status --json`，避免 macOS/Windows 守护进程无响应时阻塞同步线程。
#[cfg(not(target_os = "ios"))]
fn run_tailscale_status_sync_with_timeout(bin: &str, timeout: Duration) -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;

    let mut cmd = std::process::Command::new(bin);
    cmd.args(["status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    if status.is_some_and(|s| s.success()) && !bytes.is_empty() {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else {
        None
    }
}

/// 快速列出本机 Tailscale 组网中的在线非手机节点（仅读 `tailscale status --json`，不做 TCP 探测），
/// 供账号云同步共享给 Android / iOS 等无法直接执行 `tailscale` CLI 的设备。
#[cfg(not(target_os = "ios"))]
pub fn list_tailscale_peers_sync() -> Vec<DiscoveredSshHost> {
    for bin in tailscale_cli_candidates() {
        if let Some(raw) = run_tailscale_status_sync_with_timeout(&bin, Duration::from_secs(3)) {
            if let Ok(parsed) = parse_tailscale_status_peers(&raw) {
                return parsed
                    .into_iter()
                    .take(128)
                    .map(|p| DiscoveredSshHost {
                        host: p.ip,
                        dns_name: p.dns_name,
                        hostname: p.hostname,
                        os: p.os,
                        port: 22,
                        network: "tailscale".to_string(),
                        ssh_open: p.has_ssh_keys,
                        tailscale_ssh: p.has_ssh_keys,
                        banner: String::new(),
                        rtt_ms: None,
                    })
                    .collect();
            }
        }
    }
    Vec::new()
}

/// 桌面端扫描本机 Tailscale 组网中所有在线节点并并发探测 22 端口，发现可直接 SSH 的 Linux/macOS/Windows 服务器。
#[cfg(not(target_os = "ios"))]
pub async fn discover_tailscale_ssh() -> Result<Vec<DiscoveredSshHost>> {
    let raw_json = run_tailscale_status_json().await?;
    let parsed = parse_tailscale_status_peers(&raw_json)?;
    if parsed.is_empty() {
        return Ok(Vec::new());
    }
    let mut handles = Vec::with_capacity(parsed.len());
    for peer in parsed.into_iter().take(128) {
        handles.push(tokio::spawn(async move {
            // 海外/DERP 冷启动 WireGuard 握手 + TCP SYN + SSH Banner 常需 1.2~2.5s，给足 3s 避免漏扫
            let (open, banner, rtt_ms) = probe_ssh_host(peer.ip.clone(), 22, 3000).await;
            let ts_ssh = peer.has_ssh_keys || banner.to_ascii_lowercase().contains("tailscale");
            DiscoveredSshHost {
                host: peer.ip,
                dns_name: peer.dns_name,
                hostname: peer.hostname,
                os: peer.os,
                port: 22,
                network: "tailscale".to_string(),
                ssh_open: open,
                tailscale_ssh: ts_ssh,
                banner,
                rtt_ms,
            }
        }));
    }
    let mut out = Vec::new();
    for h in handles {
        if let Ok(item) = h.await {
            out.push(item);
        }
    }
    out.sort_by(|a, b| {
        b.ssh_open
            .cmp(&a.ssh_open)
            .then_with(|| b.tailscale_ssh.cmp(&a.tailscale_ssh))
            .then_with(|| a.rtt_ms.unwrap_or(9999).cmp(&b.rtt_ms.unwrap_or(9999)))
    });
    Ok(out)
}

#[derive(Debug)]
struct TsPeerCandidate {
    ip: String,
    dns_name: String,
    hostname: String,
    os: String,
    has_ssh_keys: bool,
}

#[cfg(not(target_os = "ios"))]
async fn run_tailscale_status_json() -> Result<String> {
    let mut last_err = String::new();
    for bin in tailscale_cli_candidates() {
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args(["status", "--json"]);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match tokio::time::timeout(Duration::from_secs(4), cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => {
                return Ok(String::from_utf8_lossy(&out.stdout).to_string());
            }
            Ok(Ok(out)) => {
                last_err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            }
            Ok(Err(e)) => {
                last_err = e.to_string();
            }
            Err(_) => {
                last_err = "tailscale status timed out".to_string();
            }
        }
    }
    bail!("未检测到运行中的 Tailscale CLI（{last_err}）")
}

fn parse_tailscale_status_peers(raw: &str) -> Result<Vec<TsPeerCandidate>> {
    #[derive(Deserialize)]
    struct TsStatus {
        #[serde(rename = "Peer", default)]
        peer: HashMap<String, TsPeer>,
    }
    #[derive(Deserialize)]
    struct TsPeer {
        #[serde(rename = "HostName", default)]
        host_name: String,
        #[serde(rename = "DNSName", default)]
        dns_name: String,
        #[serde(rename = "OS", default)]
        os: String,
        #[serde(rename = "Online", default)]
        online: bool,
        #[serde(rename = "TailscaleIPs", default)]
        tailscale_ips: Vec<String>,
        #[serde(rename = "sshHostKeys", default)]
        ssh_host_keys: Option<Vec<String>>,
    }

    let status: TsStatus = serde_json::from_str(raw).context("parse tailscale status --json")?;
    let mut out = Vec::new();
    for p in status.peer.into_values() {
        if !p.online {
            continue;
        }
        let os_low = p.os.to_ascii_lowercase();
        // 跳过纯手机客户端（通常不运行 sshd）
        if os_low == "ios" || os_low == "android" {
            continue;
        }
        let Some(ip) = p
            .tailscale_ips
            .iter()
            .find(|ip| !ip.contains(':'))
            .or_else(|| p.tailscale_ips.first())
            .cloned()
        else {
            continue;
        };
        let dns = p.dns_name.trim_end_matches('.').to_string();
        let hostname = if !p.host_name.trim().is_empty() {
            p.host_name.trim().to_string()
        } else {
            dns.split('.').next().unwrap_or(&ip).to_string()
        };
        let has_ssh_keys = p.ssh_host_keys.as_ref().is_some_and(|k| !k.is_empty());
        out.push(TsPeerCandidate {
            ip,
            dns_name: dns,
            hostname,
            os: p.os,
            has_ssh_keys,
        });
    }
    Ok(out)
}

/// 跳板机（JumpHost / ProxyJump）配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshJumpConfig {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub private_key: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
}

/// SSH 连接参数
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConnectConfig {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub private_key: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
    #[serde(default = "default_cols")]
    pub cols: u32,
    #[serde(default = "default_rows")]
    pub rows: u32,
    #[serde(default = "default_term")]
    pub term: String,
    #[serde(default = "default_keepalive")]
    pub keepalive_secs: u64,
    #[serde(default)]
    pub jump: Option<SshJumpConfig>,
    #[serde(default)]
    pub expected_fingerprint: Option<String>,
    #[serde(default = "default_true")]
    pub enable_probe: bool,
}

fn default_port() -> u16 {
    22
}
fn default_cols() -> u32 {
    100
}
fn default_rows() -> u32 {
    30
}
fn default_term() -> String {
    "xterm-256color".to_string()
}
fn default_keepalive() -> u64 {
    15
}
fn default_true() -> bool {
    true
}

/// SSH 实时事件流（发往前端 WebView / Android Kotlin UI）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SshEvent {
    Connected {
        sid: u64,
        fingerprint: String,
        network: String,
        host: String,
        port: u16,
        username: String,
    },
    Output {
        sid: u64,
        data: String, // base64
    },
    Probe {
        sid: u64,
        #[serde(rename = "cpuPct")]
        cpu_pct: f32,
        #[serde(rename = "memUsedMb")]
        mem_used_mb: u64,
        #[serde(rename = "memTotalMb")]
        mem_total_mb: u64,
        load1: f32,
        #[serde(rename = "diskPct")]
        disk_pct: u8,
        uptime: String,
        hostname: String,
    },
    Exited {
        sid: u64,
        code: Option<u32>,
    },
    Error {
        sid: u64,
        message: String,
    },
}

/// SFTP 文件浏览请求（与 Airhand 远端文件管理器对齐）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum SftpReq {
    List {
        #[serde(default)]
        path: String,
    },
    Read {
        path: String,
        #[serde(default)]
        offset: u64,
        #[serde(default = "default_read_len")]
        len: u32,
    },
    Write {
        path: String,
        #[serde(default)]
        offset: u64,
        data: String, // base64
        #[serde(default)]
        truncate: bool,
    },
    Mkdir {
        path: String,
    },
    Rename {
        from: String,
        to: String,
    },
    Delete {
        path: String,
    },
}

fn default_read_len() -> u32 {
    192 * 1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SftpResp {
    Listing {
        cwd: String,
        entries: Vec<SftpEntry>,
    },
    Data {
        data: String,
        total: u64,
        eof: bool,
    },
    Ok,
    Err {
        message: String,
    },
}

/// 识别目标 SSH 地址所属网络类型：tailscale / lan / public
pub fn classify_network(host: &str) -> &'static str {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if trimmed.ends_with(".ts.net") || trimmed.contains(".ts.net.") {
        return "tailscale";
    }
    if trimmed == "localhost"
        || trimmed.ends_with(".local")
        || trimmed.ends_with(".lan")
        || trimmed.ends_with(".home.arpa")
    {
        return "lan";
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                // Tailscale CGNAT: 100.64.0.0/10 (100.64.0.0 ~ 100.127.255.255)
                if o[0] == 100 && (64..=127).contains(&o[1]) {
                    "tailscale"
                } else if v4.is_private() || v4.is_loopback() || v4.is_link_local() {
                    "lan"
                } else {
                    "public"
                }
            }
            IpAddr::V6(v6) => {
                let seg = v6.segments();
                // Tailscale IPv6 ULA: fd7a:115c:a1e0::/48
                if seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0 {
                    "tailscale"
                } else if v6.is_loopback()
                    || (seg[0] & 0xfe00) == 0xfc00
                    || (seg[0] & 0xffc0) == 0xfe80
                {
                    "lan"
                } else {
                    "public"
                }
            }
        };
    }
    "public"
}

enum TermAction {
    Input(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

struct SshClientHandler {
    fingerprint: Arc<Mutex<Option<String>>>,
    expected_fingerprint: Option<String>,
}

impl client::Handler for SshClientHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fp = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                key.fingerprint(HashAlg::Sha256).to_string()
            }
            PublicKeyOrCertificate::Certificate(cert) => {
                cert.public_key().fingerprint(HashAlg::Sha256).to_string()
            }
        };
        if let Ok(mut guard) = self.fingerprint.lock() {
            *guard = Some(fp.clone());
        }
        if let Some(expected) = self.expected_fingerprint.as_deref()
            && !expected.trim().is_empty()
            && expected.trim() != fp
        {
            return Err(anyhow!(
                "SSH host key fingerprint mismatch (expected {expected}, got {fp})"
            ));
        }
        Ok(true)
    }
}

struct SshSession {
    action_tx: mpsc::UnboundedSender<TermAction>,
    handle: Arc<AsyncMutex<Option<client::Handle<SshClientHandler>>>>,
    sftp: Arc<AsyncMutex<Option<Arc<SftpSession>>>>,
    _jump_handle: Arc<AsyncMutex<Option<client::Handle<SshClientHandler>>>>,
}

impl SshSession {
    async fn get_sftp(&self) -> Result<Arc<SftpSession>> {
        let mut sftp_guard = self.sftp.lock().await;
        if let Some(existing) = sftp_guard.as_ref() {
            return Ok(existing.clone());
        }
        let handle_guard = self.handle.lock().await;
        let handle = handle_guard
            .as_ref()
            .ok_or_else(|| anyhow!("SSH session is not connected yet"))?;
        let channel = handle
            .channel_open_session()
            .await
            .context("open SFTP channel")?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .context("request sftp subsystem")?;
        let session = SftpSession::new(channel.into_stream())
            .await
            .context("initialize SFTP session")?;
        let arc = Arc::new(session);
        *sftp_guard = Some(arc.clone());
        Ok(arc)
    }

    async fn exec_output(&self, cmd: &str, timeout: Duration) -> Result<String> {
        let channel = {
            let handle_guard = self.handle.lock().await;
            let handle = handle_guard
                .as_ref()
                .ok_or_else(|| anyhow!("SSH session not connected"))?;
            handle.channel_open_session().await?
        };
        channel.exec(true, cmd).await?;
        let mut ch = channel;
        let mut out = Vec::new();
        let read_fut = async {
            while let Some(msg) = ch.wait().await {
                match msg {
                    ChannelMsg::Data { data } => {
                        if out.len() < 128 * 1024 {
                            out.extend_from_slice(&data);
                        }
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }
        };
        let _ = tokio::time::timeout(timeout, read_fut).await;
        Ok(String::from_utf8_lossy(&out).to_string())
    }
}

/// 并发多会话 SSH 管理器（一台设备可同时维护多条 SSH 终端 + SFTP + 探针会话）
pub struct SshManager {
    next_sid: AtomicU64,
    sessions: RwLock<HashMap<u64, Arc<SshSession>>>,
}

impl Default for SshManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SshManager {
    pub fn new() -> Self {
        Self {
            next_sid: AtomicU64::new(1),
            sessions: RwLock::new(HashMap::new()),
        }
    }

    /// 异步发起新的 SSH 会话，立即返回唯一 `sid`，后续状态和输出通过 `tx` 推送。
    pub async fn connect(
        self: &Arc<Self>,
        cfg: SshConnectConfig,
        tx: mpsc::UnboundedSender<SshEvent>,
    ) -> u64 {
        let sid = self.next_sid.fetch_add(1, Ordering::Relaxed);
        let (action_tx, action_rx) = mpsc::unbounded_channel();
        let session = Arc::new(SshSession {
            action_tx,
            handle: Arc::new(AsyncMutex::new(None)),
            sftp: Arc::new(AsyncMutex::new(None)),
            _jump_handle: Arc::new(AsyncMutex::new(None)),
        });
        self.sessions.write().await.insert(sid, session.clone());

        let mgr = self.clone();
        tokio::spawn(async move {
            if let Err(e) = run_ssh_session(sid, cfg, session, action_rx, tx.clone()).await {
                warn!(sid, error = %e, "SSH session ended with error");
                let _ = tx.send(SshEvent::Error {
                    sid,
                    message: format!("{e:#}"),
                });
            }
            mgr.sessions.write().await.remove(&sid);
        });
        sid
    }

    pub async fn send_input(&self, sid: u64, data: Vec<u8>) -> bool {
        let guard = self.sessions.read().await;
        match guard.get(&sid) {
            Some(s) => s.action_tx.send(TermAction::Input(data)).is_ok(),
            None => false,
        }
    }

    pub async fn resize(&self, sid: u64, cols: u32, rows: u32) -> bool {
        let guard = self.sessions.read().await;
        match guard.get(&sid) {
            Some(s) => s
                .action_tx
                .send(TermAction::Resize {
                    cols: cols.clamp(20, 300),
                    rows: rows.clamp(6, 120),
                })
                .is_ok(),
            None => false,
        }
    }

    pub async fn close(&self, sid: u64) {
        let removed = self.sessions.write().await.remove(&sid);
        if let Some(s) = removed {
            let _ = s.action_tx.send(TermAction::Close);
            if let Some(h) = s.handle.lock().await.take() {
                let _ = h.disconnect(Disconnect::ByApplication, "closed", "en").await;
            }
        }
    }

    pub async fn close_all(&self) {
        let all: Vec<Arc<SshSession>> = self.sessions.write().await.drain().map(|(_, s)| s).collect();
        for s in all {
            let _ = s.action_tx.send(TermAction::Close);
            if let Some(h) = s.handle.lock().await.take() {
                let _ = h.disconnect(Disconnect::ByApplication, "closed", "en").await;
            }
        }
    }

    pub async fn exec_quick(&self, sid: u64, cmd: &str) -> Result<String> {
        let sess = self
            .sessions
            .read()
            .await
            .get(&sid)
            .cloned()
            .ok_or_else(|| anyhow!("unknown SSH session {sid}"))?;
        sess.exec_output(cmd, Duration::from_millis(2500)).await
    }

    /// Use a separate exec channel on the authenticated SSH session. A host may go
    /// away before returning status, so only an explicit zero is an acknowledgement.
    pub async fn power(&self, sid: u64, action: SshPowerAction) -> Result<()> {
        let session = self.sessions.read().await.get(&sid).cloned()
            .ok_or_else(|| anyhow!("SSH session is closed"))?;
        let request = async {
            let mut channel = session.handle.lock().await.as_ref()
                .ok_or_else(|| anyhow!("SSH session is not connected"))?
                .channel_open_session().await.context("open SSH power channel")?;
            channel.exec(true, action.command()).await.context("send SSH power request")?;
            let mut stderr = Vec::new();
            while let Some(message) = channel.wait().await {
                match message {
                    ChannelMsg::ExitStatus { exit_status } => return power_exit_result(Some(exit_status), &stderr),
                    ChannelMsg::ExtendedData { data, ext: 1 } => {
                        let remaining = 1024usize.saturating_sub(stderr.len());
                        stderr.extend_from_slice(&data[..remaining.min(data.len())]);
                    }
                    ChannelMsg::Failure => bail!("SSH server rejected the power command"),
                    ChannelMsg::ExitSignal { .. } | ChannelMsg::Close => break,
                    // SSH EOF is a half-close; exit-status can still arrive afterwards.
                    _ => {}
                }
            }
            power_exit_result(None, &stderr)
        };
        tokio::time::timeout(Duration::from_secs(10), request).await
            .map_err(|_| anyhow!("No SSH exit status received before timeout; the outcome is unknown"))?
    }

    pub async fn sftp_call(&self, sid: u64, req: SftpReq) -> SftpResp {
        let sess = match self.sessions.read().await.get(&sid).cloned() {
            Some(s) => s,
            None => {
                return SftpResp::Err {
                    message: format!("SSH session {sid} not found"),
                };
            }
        };
        match handle_sftp(&sess, req).await {
            Ok(resp) => resp,
            Err(e) => SftpResp::Err {
                message: format!("{e:#}"),
            },
        }
    }
}

async fn connect_tcp_nodelay(host: &str, port: u16) -> Result<TcpStream> {
    let addr = format_host_port(host, port);
    let stream = tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(&addr))
        .await
        .with_context(|| format!("connect to {addr} timed out (15s)"))?
        .with_context(|| format!("failed to connect TCP {addr}"))?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn format_host_port(host: &str, port: u16) -> String {
    let h = host.trim();
    if h.starts_with('[') && h.ends_with(']') {
        format!("{h}:{port}")
    } else if h.contains(':') {
        format!("[{h}]:{port}")
    } else {
        format!("{h}:{port}")
    }
}

fn build_russh_config(keepalive_secs: u64) -> Arc<client::Config> {
    let ka = keepalive_secs.clamp(5, 120);
    Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(ka * 6)),
        keepalive_interval: Some(Duration::from_secs(ka)),
        keepalive_max: 4,
        ..Default::default()
    })
}

async fn authenticate_handle(
    handle: &mut client::Handle<SshClientHandler>,
    username: &str,
    password: Option<&str>,
    private_key: Option<&str>,
    passphrase: Option<&str>,
) -> Result<()> {
    let key_str = private_key.map(str::trim).filter(|s| !s.is_empty());
    let pass_str = password.filter(|s| !s.is_empty());

    // 1. 私钥认证（支持 Ed25519 / ECDSA / RSA / 加密 PEM / PuTTY PPK）
    if let Some(pem) = key_str {
        let kp = decode_secret_key(pem, passphrase.filter(|s| !s.is_empty()))
            .context("failed to parse SSH private key (check format or passphrase)")?;
        let hash_alg = if kp.algorithm().is_rsa() {
            handle
                .best_supported_rsa_hash()
                .await
                .ok()
                .flatten()
                .flatten()
        } else {
            None
        };
        let res = handle
            .authenticate_publickey(username, PrivateKeyWithHashAlg::new(Arc::new(kp), hash_alg))
            .await
            .context("SSH public key authentication error")?;
        if res.success() {
            return Ok(());
        }
        if pass_str.is_none() {
            bail!("SSH public key was rejected by server");
        }
    }

    // 2. 密码认证 + Keyboard-Interactive（兼容仅开启 PAM KbdInteractive 的 Debian/Ubuntu/Alpine 服务器）
    if let Some(pwd) = pass_str {
        let res = handle
            .authenticate_password(username, pwd)
            .await
            .context("SSH password authentication error")?;
        if res.success() {
            return Ok(());
        }
        if let Ok(mut kbd) = handle
            .authenticate_keyboard_interactive_start(username, None)
            .await
        {
            for _ in 0..4 {
                match kbd {
                    KeyboardInteractiveAuthResponse::Success => return Ok(()),
                    KeyboardInteractiveAuthResponse::Failure { .. } => break,
                    KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                        let answers = prompts.into_iter().map(|_| pwd.to_string()).collect();
                        kbd = handle
                            .authenticate_keyboard_interactive_respond(answers)
                            .await
                            .context("SSH keyboard-interactive response failed")?;
                    }
                }
            }
        }
        bail!("SSH authentication failed (check username/password)");
    }

    // 3. 无密码认证（Tailscale SSH 免密登录）
    let res = handle
        .authenticate_none(username)
        .await
        .context("SSH none authentication error")?;
    if res.success() {
        return Ok(());
    }
    bail!("SSH server requires password or private key authentication")
}

async fn run_ssh_session(
    sid: u64,
    cfg: SshConnectConfig,
    session: Arc<SshSession>,
    mut action_rx: mpsc::UnboundedReceiver<TermAction>,
    tx: mpsc::UnboundedSender<SshEvent>,
) -> Result<()> {
    let network = classify_network(&cfg.host).to_string();
    let russh_cfg = build_russh_config(cfg.keepalive_secs);
    let fp_slot = Arc::new(Mutex::new(None));
    let handler = SshClientHandler {
        fingerprint: fp_slot.clone(),
        expected_fingerprint: cfg.expected_fingerprint.clone(),
    };

    let mut handle = if let Some(jump) = cfg.jump.as_ref() {
        info!(sid, jump_host = %jump.host, target_host = %cfg.host, "connecting SSH via JumpHost");
        let jump_stream = connect_tcp_nodelay(&jump.host, jump.port).await?;
        let jump_handler = SshClientHandler {
            fingerprint: Arc::new(Mutex::new(None)),
            expected_fingerprint: None,
        };
        let mut jump_handle =
            client::connect_stream(russh_cfg.clone(), jump_stream, jump_handler)
                .await
                .with_context(|| format!("SSH handshake with JumpHost {}:{} failed", jump.host, jump.port))?;
        authenticate_handle(
            &mut jump_handle,
            &jump.username,
            jump.password.as_deref(),
            jump.private_key.as_deref(),
            jump.passphrase.as_deref(),
        )
        .await
        .context("JumpHost authentication failed")?;
        let tunnel = jump_handle
            .channel_open_direct_tcpip(&cfg.host, cfg.port as u32, "127.0.0.1", 0)
            .await
            .with_context(|| format!("JumpHost failed to forward to {}:{}", cfg.host, cfg.port))?;
        *session._jump_handle.lock().await = Some(jump_handle);
        client::connect_stream(russh_cfg, tunnel.into_stream(), handler)
            .await
            .with_context(|| format!("SSH handshake via JumpHost to {}:{} failed", cfg.host, cfg.port))?
    } else {
        info!(sid, host = %cfg.host, port = cfg.port, network = %network, "connecting SSH direct");
        let tcp = connect_tcp_nodelay(&cfg.host, cfg.port).await?;
        client::connect_stream(russh_cfg, tcp, handler)
            .await
            .with_context(|| format!("SSH handshake with {}:{} failed", cfg.host, cfg.port))?
    };

    authenticate_handle(
        &mut handle,
        &cfg.username,
        cfg.password.as_deref(),
        cfg.private_key.as_deref(),
        cfg.passphrase.as_deref(),
    )
    .await?;

    let mut channel = handle
        .channel_open_session()
        .await
        .context("open SSH session channel")?;
    channel
        .request_pty(
            true,
            if cfg.term.is_empty() {
                "xterm-256color"
            } else {
                &cfg.term
            },
            cfg.cols.clamp(20, 300),
            cfg.rows.clamp(6, 120),
            0,
            0,
            &[],
        )
        .await
        .context("request PTY")?;
    channel
        .request_shell(true)
        .await
        .context("request interactive shell")?;

    let fingerprint = fp_slot.lock().ok().and_then(|g| g.clone()).unwrap_or_default();
    *session.handle.lock().await = Some(handle);

    let _ = tx.send(SshEvent::Connected {
        sid,
        fingerprint,
        network,
        host: cfg.host.clone(),
        port: cfg.port,
        username: cfg.username.clone(),
    });

    // LumeTerm 风格无代理 Linux 系统探针（同一 SSH 连接多路复用独立 exec 通道，每 4 秒采样一次）
    let probe_task = if cfg.enable_probe {
        let probe_sess = session.clone();
        let probe_tx = tx.clone();
        Some(tokio::spawn(async move {
            run_linux_probe_loop(sid, probe_sess, probe_tx).await;
        }))
    } else {
        None
    };

    let mut exit_code: Option<u32> = None;
    loop {
        tokio::select! {
            msg = channel.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => {
                        if !data.is_empty() {
                            let _ = tx.send(SshEvent::Output {
                                sid,
                                data: B64.encode(&data),
                            });
                        }
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        if !data.is_empty() {
                            let _ = tx.send(SshEvent::Output {
                                sid,
                                data: B64.encode(&data),
                            });
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit_code = Some(exit_status);
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                        break;
                    }
                    _ => {}
                }
            }
            act = action_rx.recv() => {
                match act {
                    Some(TermAction::Input(bytes)) => {
                        if !bytes.is_empty() {
                            if let Err(e) = channel.data(&bytes[..]).await {
                                debug!(sid, error = %e, "SSH write failed");
                                break;
                            }
                        }
                    }
                    Some(TermAction::Resize { cols, rows }) => {
                        let _ = channel.window_change(cols, rows, 0, 0).await;
                    }
                    Some(TermAction::Close) | None => {
                        let _ = channel.eof().await;
                        let _ = channel.close().await;
                        break;
                    }
                }
            }
        }
    }

    if let Some(t) = probe_task {
        t.abort();
    }
    let _ = tx.send(SshEvent::Exited {
        sid,
        code: exit_code,
    });
    if let Some(h) = session.handle.lock().await.take() {
        let _ = h.disconnect(Disconnect::ByApplication, "done", "en").await;
    }
    Ok(())
}

const LINUX_PROBE_CMD: &str = "sh -c 'head -n1 /proc/stat 2>/dev/null; echo ---; grep -E \"^(MemTotal|MemAvailable):\" /proc/meminfo 2>/dev/null; echo ---; cat /proc/loadavg 2>/dev/null; echo ---; df -Pk / 2>/dev/null | tail -n1; echo ---; cat /proc/uptime 2>/dev/null; echo ---; hostname 2>/dev/null'";

#[derive(Debug, Default)]
struct PrevCpu {
    total: u64,
    idle: u64,
}

async fn run_linux_probe_loop(
    sid: u64,
    sess: Arc<SshSession>,
    tx: mpsc::UnboundedSender<SshEvent>,
) {
    let mut prev = PrevCpu::default();
    let mut consecutive_fails = 0u8;
    // 稍等 1.2s 让登录横幅先流畅输出，再开始采样
    tokio::time::sleep(Duration::from_millis(1200)).await;
    loop {
        match sess
            .exec_output(LINUX_PROBE_CMD, Duration::from_secs(3))
            .await
        {
            Ok(raw) => {
                if let Some(ev) = parse_linux_probe(sid, &raw, &mut prev) {
                    consecutive_fails = 0;
                    if tx.send(ev).is_err() {
                        break;
                    }
                } else {
                    consecutive_fails += 1;
                    if consecutive_fails >= 3 {
                        break;
                    }
                }
            }
            Err(_) => {
                consecutive_fails += 1;
                if consecutive_fails >= 3 {
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

fn parse_linux_probe(sid: u64, raw: &str, prev: &mut PrevCpu) -> Option<SshEvent> {
    let parts: Vec<&str> = raw.split("---").collect();
    if parts.len() < 6 {
        return None;
    }
    // 1. CPU: cpu  user nice system idle iowait irq softirq steal ...
    let mut cpu_pct = 0.0f32;
    let stat_line = parts[0].trim();
    if stat_line.starts_with("cpu ") {
        let nums: Vec<u64> = stat_line
            .split_whitespace()
            .skip(1)
            .filter_map(|s| s.parse::<u64>().ok())
            .collect();
        if nums.len() >= 4 {
            let total: u64 = nums.iter().sum();
            let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
            if prev.total > 0 && total > prev.total {
                let dt = (total - prev.total) as f32;
                let di = idle.saturating_sub(prev.idle) as f32;
                cpu_pct = ((1.0 - di / dt) * 100.0).clamp(0.0, 100.0);
            }
            prev.total = total;
            prev.idle = idle;
        }
    } else {
        return None; // 非 Linux 主机，优雅退出探针
    }

    // 2. MemTotal / MemAvailable (kB)
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = 0u64;
    for line in parts[1].lines() {
        let mut it = line.split_whitespace();
        match (it.next(), it.next().and_then(|v| v.parse::<u64>().ok())) {
            (Some("MemTotal:"), Some(v)) => mem_total_kb = v,
            (Some("MemAvailable:"), Some(v)) => mem_avail_kb = v,
            _ => {}
        }
    }
    let mem_total_mb = mem_total_kb / 1024;
    let mem_used_mb = mem_total_kb.saturating_sub(mem_avail_kb) / 1024;

    // 3. loadavg
    let load1 = parts[2]
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.0);

    // 4. df -Pk / -> filesystem 1024-blocks used avail capacity% mount
    let disk_pct = parts[3]
        .split_whitespace()
        .find(|tok| tok.ends_with('%'))
        .and_then(|tok| tok.trim_end_matches('%').parse::<u8>().ok())
        .unwrap_or(0);

    // 5. uptime seconds -> readable
    let uptime_secs = parts[4]
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let uptime = format_uptime(uptime_secs);

    // 6. hostname
    let hostname = parts[5].trim().to_string();

    Some(SshEvent::Probe {
        sid,
        cpu_pct: (cpu_pct * 10.0).round() / 10.0,
        mem_used_mb,
        mem_total_mb,
        load1: (load1 * 100.0).round() / 100.0,
        disk_pct,
        uptime,
        hostname,
    })
}

fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

async fn handle_sftp(sess: &SshSession, req: SftpReq) -> Result<SftpResp> {
    let sftp = sess.get_sftp().await?;
    match req {
        SftpReq::List { path } => {
            let target = if path.trim().is_empty() || path.trim() == "~" {
                sftp.canonicalize(".").await.unwrap_or_else(|_| "/".to_string())
            } else {
                sftp.canonicalize(path.trim())
                    .await
                    .unwrap_or_else(|_| path.trim().to_string())
            };
            let rd = sftp
                .read_dir(&target)
                .await
                .with_context(|| format!("sftp read_dir({target})"))?;
            let mut entries = Vec::new();
            for entry in rd {
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }
                let meta = entry.metadata();
                let is_dir = meta.is_dir();
                let size = meta.size.unwrap_or(0);
                let mtime = meta.mtime.map(|m| m as u64);
                let full_path = if target == "/" {
                    format!("/{name}")
                } else {
                    format!("{}/{name}", target.trim_end_matches('/'))
                };
                entries.push(SftpEntry {
                    name,
                    path: full_path,
                    is_dir,
                    size,
                    mtime,
                });
            }
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Ok(SftpResp::Listing {
                cwd: target,
                entries,
            })
        }
        SftpReq::Read { path, offset, len } => {
            let want = (len as usize).clamp(1, 512 * 1024);
            let meta = sftp.metadata(&path).await?;
            let total = meta.size.unwrap_or(0);
            let mut f = sftp.open(&path).await?;
            if offset > 0 {
                f.seek(std::io::SeekFrom::Start(offset)).await?;
            }
            let mut buf = vec![0u8; want];
            let mut filled = 0usize;
            while filled < want {
                let n = f.read(&mut buf[filled..]).await?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            buf.truncate(filled);
            let eof = filled == 0 || offset + (filled as u64) >= total;
            Ok(SftpResp::Data {
                data: B64.encode(&buf),
                total,
                eof,
            })
        }
        SftpReq::Write {
            path,
            offset,
            data,
            truncate,
        } => {
            let bytes = B64.decode(&data).context("invalid base64 data")?;
            let flags = if truncate {
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE
            } else {
                OpenFlags::CREATE | OpenFlags::WRITE
            };
            let mut f = sftp.open_with_flags(&path, flags).await?;
            if offset > 0 && !truncate {
                f.seek(std::io::SeekFrom::Start(offset)).await?;
            }
            f.write_all(&bytes).await?;
            f.flush().await?;
            Ok(SftpResp::Ok)
        }
        SftpReq::Mkdir { path } => {
            sftp.create_dir(&path).await?;
            Ok(SftpResp::Ok)
        }
        SftpReq::Rename { from, to } => {
            sftp.rename(&from, &to).await?;
            Ok(SftpResp::Ok)
        }
        SftpReq::Delete { path } => {
            let is_dir = sftp
                .symlink_metadata(&path)
                .await
                .map(|m| m.is_dir())
                .unwrap_or(false);
            if is_dir {
                sftp.remove_dir(&path).await?;
            } else {
                sftp.remove_file(&path).await?;
            }
            Ok(SftpResp::Ok)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ssh_power_requires_an_acknowledged_exit_status() {
        assert_eq!(SshPowerAction::Restart.command(), "systemctl reboot");
        assert_eq!(SshPowerAction::Shutdown.command(), "systemctl poweroff");
        assert!(power_exit_result(Some(0), b"").is_ok());
        let denied = power_exit_result(Some(1), b"Access denied").unwrap_err().to_string();
        assert!(denied.contains("exit status 1") && denied.contains("Access denied"));
        assert!(power_exit_result(None, b"").unwrap_err().to_string().contains("unknown"));
    }
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn read_client_identification(stream: &mut TcpStream) -> Vec<u8> {
        let mut line = Vec::new();
        loop {
            let byte = stream.read_u8().await.unwrap();
            line.push(byte);
            if byte == b'\n' {
                return line;
            }
            assert!(line.len() <= SSH_CLIENT_IDENTIFICATION.len());
        }
    }

    #[tokio::test]
    async fn probe_accepts_a_fragmented_banner_after_pre_banner_lines() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert_eq!(
                read_client_identification(&mut stream).await,
                SSH_CLIENT_IDENTIFICATION
            );
            stream.write_all(b"notice: maintenance window\r\nSSH-2.").await.unwrap();
            tokio::time::sleep(Duration::from_millis(15)).await;
            stream.write_all(b"0-test-server\r\n").await.unwrap();
        });

        let (open, banner, rtt) = probe_ssh_host(addr.ip().to_string(), addr.port(), 1000).await;
        assert!(open);
        assert_eq!(banner, "SSH-2.0-test-server");
        assert!(rtt.is_some());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_rejects_non_ssh_responses() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert_eq!(
                read_client_identification(&mut stream).await,
                SSH_CLIENT_IDENTIFICATION
            );
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        });

        let (open, banner, rtt) = probe_ssh_host(addr.ip().to_string(), addr.port(), 1000).await;
        assert!(!open);
        assert!(banner.is_empty());
        assert!(rtt.is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_rejects_services_that_never_send_a_banner() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            assert_eq!(
                read_client_identification(&mut stream).await,
                SSH_CLIENT_IDENTIFICATION
            );
            tokio::time::sleep(SSH_BANNER_TIMEOUT + Duration::from_millis(50)).await;
        });

        let started = std::time::Instant::now();
        let (open, banner, rtt) = probe_ssh_host(addr.ip().to_string(), addr.port(), 1000).await;
        assert!(!open);
        assert!(banner.is_empty());
        assert!(rtt.is_none());
        assert!(started.elapsed() < SSH_BANNER_TIMEOUT + Duration::from_secs(1));
        server.await.unwrap();
    }

    #[test]
    fn formats_bare_and_bracketed_ipv6_probe_addresses() {
        assert_eq!(format_host_port("2001:db8::1", 22), "[2001:db8::1]:22");
        assert_eq!(format_host_port("[2001:db8::1]", 2222), "[2001:db8::1]:2222");
    }

    #[test]
    fn classifies_tailscale_lan_and_public_hosts() {
        assert_eq!(classify_network("100.64.0.1"), "tailscale");
        assert_eq!(classify_network("100.100.55.12"), "tailscale");
        assert_eq!(classify_network("my-linux.tail12345.ts.net"), "tailscale");
        assert_eq!(classify_network("fd7a:115c:a1e0::1"), "tailscale");

        assert_eq!(classify_network("192.168.1.25"), "lan");
        assert_eq!(classify_network("10.0.0.8"), "lan");
        assert_eq!(classify_network("172.16.4.2"), "lan");
        assert_eq!(classify_network("127.0.0.1"), "lan");
        assert_eq!(classify_network("devbox.local"), "lan");

        assert_eq!(classify_network("8.8.8.8"), "public");
        assert_eq!(classify_network("example.com"), "public");
        assert_eq!(classify_network("100.128.0.1"), "public");
    }

    #[test]
    fn parses_linux_probe_payload() {
        let sample1 = "cpu  1000 0 500 8500 0 0 0 0\n---\nMemTotal:       16384000 kB\nMemAvailable:    8192000 kB\n---\n0.42 0.35 0.28 1/300 1234\n---\n/dev/sda1 100000 45000 55000 45% /\n---\n90061.5 12345.0\n---\nprod-web-01\n";
        let mut prev = PrevCpu::default();
        let ev1 = parse_linux_probe(7, sample1, &mut prev).expect("sample1");
        match ev1 {
            SshEvent::Probe {
                sid,
                mem_used_mb,
                mem_total_mb,
                load1,
                disk_pct,
                uptime,
                hostname,
                ..
            } => {
                assert_eq!(sid, 7);
                assert_eq!(mem_total_mb, 16000);
                assert_eq!(mem_used_mb, 8000);
                assert!((load1 - 0.42).abs() < 0.01);
                assert_eq!(disk_pct, 45);
                assert_eq!(uptime, "1d 1h");
                assert_eq!(hostname, "prod-web-01");
            }
            _ => panic!("expected Probe"),
        }

        // 第二次采样验证 CPU 差值计算（delta total=1000, delta idle=600 -> 40%）
        let sample2 = "cpu  1300 0 600 9100 0 0 0 0\n---\nMemTotal:       16384000 kB\nMemAvailable:    8192000 kB\n---\n0.50 0.35 0.28 1/300 1234\n---\n/dev/sda1 100000 45000 55000 45% /\n---\n90065.5 12345.0\n---\nprod-web-01\n";
        let ev2 = parse_linux_probe(7, sample2, &mut prev).expect("sample2");
        if let SshEvent::Probe { cpu_pct, .. } = ev2 {
            assert!((cpu_pct - 40.0).abs() < 0.2, "got {cpu_pct}");
        } else {
            panic!("expected Probe");
        }
    }

    #[test]
    fn parses_tailscale_status_peers_and_filters_mobile_offline() {
        let json = r#"{
            "Peer": {
                "k1": {
                    "HostName": "ubuntu-lab",
                    "DNSName": "ubuntu-lab.example.ts.net.",
                    "OS": "linux",
                    "Online": true,
                    "TailscaleIPs": ["100.88.1.10", "fd7a:115c:a1e0::10"],
                    "sshHostKeys": ["ssh-ed25519 AAAA..."]
                },
                "k2": {
                    "HostName": "offline-box",
                    "DNSName": "offline-box.example.ts.net.",
                    "OS": "linux",
                    "Online": false,
                    "TailscaleIPs": ["100.88.1.11"]
                },
                "k3": {
                    "HostName": "my-phone",
                    "DNSName": "my-phone.example.ts.net.",
                    "OS": "android",
                    "Online": true,
                    "TailscaleIPs": ["100.88.1.12"]
                },
                "k4": {
                    "HostName": "mac-mini",
                    "DNSName": "mac-mini.example.ts.net.",
                    "OS": "macOS",
                    "Online": true,
                    "TailscaleIPs": ["100.88.1.13"]
                }
            }
        }"#;
        let peers = parse_tailscale_status_peers(json).expect("parse ok");
        assert_eq!(peers.len(), 2);
        let linux = peers.iter().find(|p| p.hostname == "ubuntu-lab").expect("linux peer");
        assert_eq!(linux.ip, "100.88.1.10");
        assert_eq!(linux.dns_name, "ubuntu-lab.example.ts.net");
        assert!(linux.has_ssh_keys);

        let mac = peers.iter().find(|p| p.hostname == "mac-mini").expect("mac peer");
        assert_eq!(mac.ip, "100.88.1.13");
        assert!(!mac.has_ssh_keys);
    }
}
