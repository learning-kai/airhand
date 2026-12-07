//! 零依赖实时遥测上报：将 `Broker::telemetry_snapshot` 以 HTTP/1.1 JSON POST
//! 推送给自托管 `auth-server`（`/v1/telemetry/report`），供管理后台展示 100% 真实拓扑与中继流量。
//!
//! 启用方式：设置环境变量 `AIRHAND_TELEMETRY_URL`（例如 `http://127.0.0.1:8787/v1/telemetry/report`）。
//! 可选：`AIRHAND_TELEMETRY_TOKEN`（与 auth-server 的 `TELEMETRY_TOKEN` 对应）、
//! `AIRHAND_TELEMETRY_INTERVAL_MS`（默认 2000，范围 1000..=30000）。

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tracing::{debug, info, warn};

use crate::broker::{Broker, TelemetrySnapshot};

const DEFAULT_INTERVAL_MS: u64 = 2000;
const MIN_INTERVAL_MS: u64 = 1000;
const MAX_INTERVAL_MS: u64 = 30_000;
const HTTP_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
struct HttpTarget {
    host_header: String,
    connect_addr: String,
    path: String,
}

fn parse_http_url(raw: &str) -> Result<HttpTarget, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with("https://") {
        return Err(
            "AIRHAND_TELEMETRY_URL uses https://, which is not supported by the built-in \
             zero-dependency reporter; point it at the local/private http:// auth-server endpoint \
             (e.g. http://127.0.0.1:8787/v1/telemetry/report)"
                .to_string(),
        );
    }
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("invalid AIRHAND_TELEMETRY_URL (must start with http://): {trimmed:?}"))?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/v1/telemetry/report"),
    };
    if authority.is_empty() {
        return Err(format!("missing host in AIRHAND_TELEMETRY_URL: {trimmed:?}"));
    }
    let connect_addr = if authority.starts_with('[') {
        if authority.contains("]:") {
            authority.to_string()
        } else {
            format!("{authority}:80")
        }
    } else if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    Ok(HttpTarget {
        host_header: authority.to_string(),
        connect_addr,
        path: if path.is_empty() {
            "/v1/telemetry/report".to_string()
        } else {
            path.to_string()
        },
    })
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn encode_snapshot_json(snap: &TelemetrySnapshot) -> String {
    let mut out = String::with_capacity(1024);
    out.push('{');
    out.push_str("\"relay_addr\":");
    push_json_str(&mut out, &snap.relay_addr);
    out.push_str(",\"server_name\":");
    match &snap.server_name {
        Some(n) => push_json_str(&mut out, n),
        None => out.push_str("null"),
    }
    let _ = write!(
        out,
        ",\"uptime_sec\":{},\"hosts_online\":{},\"sessions_active\":{},\"sessions_starting\":{},\
         \"fixed_codes\":{},\"retired_codes\":{},\"total_video_bytes\":{},\"total_file_bytes\":{},\
         \"total_audio_bytes\":{},\"total_ctrl_bytes\":{},\"total_direct_bytes\":{},\
         \"sessions_started_total\":{},\"sessions_ended_total\":{},\"hosts\":[",
        snap.uptime_sec,
        snap.hosts_online,
        snap.sessions_active,
        snap.sessions_starting,
        snap.fixed_codes,
        snap.retired_codes,
        snap.total_video_bytes,
        snap.total_file_bytes,
        snap.total_audio_bytes,
        snap.total_ctrl_bytes,
        snap.total_direct_bytes,
        snap.sessions_started_total,
        snap.sessions_ended_total,
    );
    for (idx, h) in snap.hosts.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "{{\"code\":{},\"name\":", h.code);
        push_json_str(&mut out, &h.name);
        out.push_str(",\"os\":");
        push_json_str(&mut out, &h.os);
        out.push_str(",\"ip\":");
        push_json_str(&mut out, &h.ip);
        let _ = write!(
            out,
            ",\"rtt_ms\":{},\"uptime_sec\":{},\"active_sessions\":{},\"ready\":{}}}",
            h.rtt_ms,
            h.uptime_sec,
            h.active_sessions,
            if h.ready { "true" } else { "false" },
        );
    }
    out.push_str("],\"sessions\":[");
    for (idx, s) in snap.sessions.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"session_id\":{},\"host_code\":{},\"host_name\":",
            s.session_id, s.host_code
        );
        push_json_str(&mut out, &s.host_name);
        out.push_str(",\"host_os\":");
        push_json_str(&mut out, &s.host_os);
        out.push_str(",\"host_ip\":");
        push_json_str(&mut out, &s.host_ip);
        out.push_str(",\"ctrl_name\":");
        push_json_str(&mut out, &s.ctrl_name);
        out.push_str(",\"ctrl_os\":");
        push_json_str(&mut out, &s.ctrl_os);
        out.push_str(",\"ctrl_ip\":");
        push_json_str(&mut out, &s.ctrl_ip);
        let _ = write!(
            out,
            ",\"started\":{},\"duration_sec\":{},\"host_rtt_ms\":{},\"ctrl_rtt_ms\":{},\
             \"loss_pct\":{:.2},\"video_bytes\":{},\"file_bytes\":{},\"audio_bytes\":{},\
             \"ctrl_bytes\":{},\"frame_streams\":{},\"file_streams\":{},\"direct_path\":",
            if s.started { "true" } else { "false" },
            s.duration_sec,
            s.host_rtt_ms,
            s.ctrl_rtt_ms,
            s.loss_pct,
            s.video_bytes,
            s.file_bytes,
            s.audio_bytes,
            s.ctrl_bytes,
            s.frame_streams,
            s.file_streams,
        );
        push_json_str(&mut out, &s.direct_path);
        let _ = write!(
            out,
            ",\"direct_rtt_ms\":{},\"direct_loss_pct\":{:.2},\"direct_bytes\":{}}}",
            s.direct_rtt_ms,
            s.direct_loss_pct,
            s.direct_bytes,
        );
    }
    out.push_str("]}");
    out
}

async fn post_json(target: &HttpTarget, token: Option<&str>, body: &str) -> Result<u16, String> {
    let mut stream = timeout(HTTP_TIMEOUT, TcpStream::connect(&target.connect_addr))
        .await
        .map_err(|_| format!("connect timeout to {}", target.connect_addr))?
        .map_err(|e| format!("connect error to {}: {e}", target.connect_addr))?;

    let mut req = String::with_capacity(256 + body.len());
    let _ = write!(
        req,
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        target.path,
        target.host_header,
        body.len()
    );
    if let Some(tok) = token
        && !tok.is_empty()
    {
        let _ = write!(req, "X-Telemetry-Token: {tok}\r\n");
    }
    req.push_str("\r\n");
    req.push_str(body);

    timeout(HTTP_TIMEOUT, stream.write_all(req.as_bytes()))
        .await
        .map_err(|_| "write timeout".to_string())?
        .map_err(|e| format!("write error: {e}"))?;

    let mut resp_buf = [0u8; 256];
    let n = timeout(HTTP_TIMEOUT, stream.read(&mut resp_buf))
        .await
        .map_err(|_| "read timeout".to_string())?
        .map_err(|e| format!("read error: {e}"))?;
    let first_line = std::str::from_utf8(&resp_buf[..n])
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("");
    let status = first_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if (200..300).contains(&status) {
        Ok(status)
    } else {
        Err(format!("HTTP {status} ({first_line})"))
    }
}

/// 若配置了 `AIRHAND_TELEMETRY_URL`，启动后台遥测推送任务。
pub fn spawn_from_env(broker: Arc<Broker>, listen: SocketAddr) {
    let Some(raw_url) = std::env::var("AIRHAND_TELEMETRY_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let target = match parse_http_url(&raw_url) {
        Ok(t) => t,
        Err(e) => {
            warn!("telemetry reporter disabled: {e}");
            return;
        }
    };
    let token = std::env::var("AIRHAND_TELEMETRY_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let interval_ms = std::env::var("AIRHAND_TELEMETRY_INTERVAL_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_INTERVAL_MS)
        .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    let relay_addr = std::env::var("AIRHAND_PUBLIC_ADDR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| listen.to_string());
    let server_name = std::env::var("AIRHAND_SERVER_NAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    info!(
        url = %raw_url,
        interval_ms,
        relay_addr = %relay_addr,
        "telemetry reporter enabled"
    );

    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(interval_ms));
        let mut consecutive_failures: u32 = 0;
        loop {
            tick.tick().await;
            let snap = broker.telemetry_snapshot(&relay_addr, server_name.as_deref());
            let body = encode_snapshot_json(&snap);
            match post_json(&target, token.as_deref(), &body).await {
                Ok(_) => {
                    if consecutive_failures > 0 {
                        info!("telemetry reporter reconnected to {}", target.connect_addr);
                        consecutive_failures = 0;
                    }
                }
                Err(e) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    if consecutive_failures == 1 || consecutive_failures % 30 == 0 {
                        warn!(
                            failures = consecutive_failures,
                            "telemetry push failed: {e}"
                        );
                    } else {
                        debug!(failures = consecutive_failures, "telemetry push failed: {e}");
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::{TelemetryHost, TelemetrySession};

    #[test]
    fn parse_urls() {
        let t = parse_http_url("http://127.0.0.1:8787/v1/telemetry/report").unwrap();
        assert_eq!(t.connect_addr, "127.0.0.1:8787");
        assert_eq!(t.path, "/v1/telemetry/report");

        let t2 = parse_http_url("http://auth-server:8787").unwrap();
        assert_eq!(t2.connect_addr, "auth-server:8787");
        assert_eq!(t2.path, "/v1/telemetry/report");

        assert!(parse_http_url("https://example.com/v1/telemetry/report").is_err());
    }

    #[test]
    fn json_escapes_strings() {
        let snap = TelemetrySnapshot {
            relay_addr: "relay.example.com:4433".to_string(),
            server_name: Some("Node \"A\"\\1".to_string()),
            uptime_sec: 42,
            hosts_online: 1,
            sessions_active: 1,
            sessions_starting: 0,
            fixed_codes: 2,
            retired_codes: 0,
            total_video_bytes: 1000,
            total_file_bytes: 200,
            total_audio_bytes: 300,
            total_ctrl_bytes: 50,
            total_direct_bytes: 5000,
            sessions_started_total: 3,
            sessions_ended_total: 2,
            hosts: vec![TelemetryHost {
                code: 123456,
                name: "Win\nPC".to_string(),
                os: "windows".to_string(),
                ip: "1.2.3.4".to_string(),
                rtt_ms: 15,
                uptime_sec: 30,
                active_sessions: 1,
                ready: true,
            }],
            sessions: vec![TelemetrySession {
                session_id: 99,
                host_code: 123456,
                host_name: "Win\nPC".to_string(),
                host_os: "windows".to_string(),
                host_ip: "1.2.3.4".to_string(),
                ctrl_name: "Phone".to_string(),
                ctrl_os: "android".to_string(),
                ctrl_ip: "5.6.7.8".to_string(),
                started: true,
                duration_sec: 12,
                host_rtt_ms: 15,
                ctrl_rtt_ms: 21,
                loss_pct: 0.25,
                video_bytes: 1000,
                file_bytes: 200,
                audio_bytes: 300,
                ctrl_bytes: 50,
                frame_streams: 2,
                file_streams: 0,
                direct_path: "p2p".to_string(),
                direct_rtt_ms: 18,
                direct_loss_pct: 0.05,
                direct_bytes: 5000,
            }],
        };
        let s = encode_snapshot_json(&snap);
        assert!(s.contains(r#""server_name":"Node \"A\"\\1""#));
        assert!(s.contains(r#""name":"Win\nPC""#));
        assert!(s.contains(r#""loss_pct":0.25"#));
    }
}
