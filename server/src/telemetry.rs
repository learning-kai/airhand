//! 多节点 Global Relay Fabric 实时遥测上报与目录/排空双向同步。
//!
//! * 定期（默认 2s）以 HTTP/HTTPS JSON POST 向 `auth-server`（`/v1/telemetry/report`）上报本节点
//!   状态、证书指纹、活跃会话数与两跳骨干实测边；
//! * 支持自动发现上报地址：显式 `AIRHAND_TELEMETRY_URL` 优先；未配置时若存在 `AIRHAND_AUTH_LOCAL_PORT`
//!   自动指向本机回环 `http://127.0.0.1:<port>/v1/telemetry/report`，或当同时配置 `AIRHAND_AUTH_URL`
//!   与 `AIRHAND_TELEMETRY_TOKEN` 时自动推导 `<AIRHAND_AUTH_URL>/v1/telemetry/report`；
//! * 同步解析服务端返回的 `{ draining, relays, backbone }`：
//!   - 2 秒内响应管理后台一键「维护排空」并触发存量会话热迁；
//!   - 协调器自动将最新节点池与骨干矩阵灌入 [`Broker::update_relay_directory`] 并推送给全部在线客户端。

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use airhand_proto::relay_fabric::{BackboneEdge, RelayDescriptor};
use serde_json::{Value, json};
use tracing::{debug, info, warn};

use crate::broker::Broker;

const DEFAULT_INTERVAL_MS: u64 = 2000;
const MIN_INTERVAL_MS: u64 = 1000;
const MAX_INTERVAL_MS: u64 = 30_000;
const HTTP_TIMEOUT: Duration = Duration::from_secs(4);

fn opt_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 标准化遥测 URL（支持 `http://` 与 `https://`；若仅填域名根路径则自动补 `/v1/telemetry/report`）
pub fn normalize_telemetry_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let scheme_len = if trimmed.starts_with("http://") {
        "http://".len()
    } else if trimmed.starts_with("https://") {
        "https://".len()
    } else {
        return Err(format!(
            "invalid AIRHAND_TELEMETRY_URL (must start with http:// or https://): {trimmed:?}"
        ));
    };
    let rest = &trimmed[scheme_len..];
    let host_part = rest.split('/').next().unwrap_or("");
    if host_part.is_empty() {
        return Err(format!("missing host in AIRHAND_TELEMETRY_URL: {trimmed:?}"));
    }
    if !rest.contains('/') || rest.ends_with('/') && rest.matches('/').count() == 1 {
        Ok(format!("{}/v1/telemetry/report", trimmed.trim_end_matches('/')))
    } else {
        Ok(trimmed.to_string())
    }
}

/// 根据环境变量解析遥测上报地址（显式配置优先，其次自动推导）
fn resolve_telemetry_url(token_present: bool) -> Option<Result<String, String>> {
    if let Some(raw) = opt_env("AIRHAND_TELEMETRY_URL") {
        return Some(normalize_telemetry_url(&raw));
    }
    if let Some(port) = opt_env("AIRHAND_AUTH_LOCAL_PORT")
        && port.parse::<u16>().is_ok_and(|p| p > 0)
    {
        return Some(Ok(format!("http://127.0.0.1:{port}/v1/telemetry/report")));
    }
    if token_present
        && let Some(auth_url) = opt_env("AIRHAND_AUTH_URL")
    {
        return Some(normalize_telemetry_url(&auth_url));
    }
    None
}

fn decode_hex_fp(raw: &str) -> Option<[u8; 32]> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .collect();
    if cleaned.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (idx, chunk) in cleaned.as_bytes().chunks_exact(2).enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[idx] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

#[derive(Debug, Default)]
pub struct TelemetrySync {
    pub draining: Option<bool>,
    pub relays: Vec<RelayDescriptor>,
    pub backbone: Vec<BackboneEdge>,
}

/// 解析 `auth-server` `/v1/telemetry/report` 返回的排空标志、全局中转目录与骨干边矩阵
pub fn parse_telemetry_response(body: &str) -> Result<TelemetrySync, String> {
    let val: Value = serde_json::from_str(body).map_err(|e| format!("invalid JSON: {e}"))?;
    let draining = val.get("draining").and_then(Value::as_bool);

    let mut relays = Vec::new();
    if let Some(arr) = val.get("relays").and_then(Value::as_array) {
        for item in arr {
            let mode = item
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("hybrid")
                .trim()
                .to_ascii_lowercase();
            // 纯协调器（signal）不承载媒体中转，不加入数据面候选池
            if mode == "signal" {
                continue;
            }
            let Some(id) = item
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&id| id > 0)
            else {
                continue;
            };
            let addrs: Vec<String> = item
                .get("addrs")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if addrs.is_empty() {
                continue;
            }
            let Some(cert_fp) = item
                .get("cert_fp")
                .and_then(Value::as_str)
                .and_then(decode_hex_fp)
            else {
                continue;
            };
            relays.push(RelayDescriptor {
                id,
                name: item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Relay")
                    .to_string(),
                region: item
                    .get("region")
                    .and_then(Value::as_str)
                    .unwrap_or("default")
                    .to_string(),
                addrs,
                cert_fp,
                bandwidth_cap_mbps: item
                    .get("bandwidth_cap_mbps")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .unwrap_or(1000),
                load_pct_x100: item
                    .get("load_pct_x100")
                    .and_then(Value::as_u64)
                    .and_then(|n| u16::try_from(n.min(10_000)).ok())
                    .unwrap_or(0),
                draining: item
                    .get("draining")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                supports_tcp443: item
                    .get("supports_tcp443")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                supports_backbone: item
                    .get("supports_backbone")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
    }

    let mut backbone = Vec::new();
    if let Some(arr) = val.get("backbone").and_then(Value::as_array) {
        for item in arr {
            let Some(from_relay) = item
                .get("from_relay")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 0)
            else {
                continue;
            };
            let Some(to_relay) = item
                .get("to_relay")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 0 && n != from_relay)
            else {
                continue;
            };
            backbone.push(BackboneEdge {
                from_relay,
                to_relay,
                rtt_ms_x10: item
                    .get("rtt_ms_x10")
                    .and_then(Value::as_u64)
                    .and_then(|n| u16::try_from(n.min(u16::MAX as u64)).ok())
                    .unwrap_or(0),
                jitter_ms_x10: item
                    .get("jitter_ms_x10")
                    .and_then(Value::as_u64)
                    .and_then(|n| u16::try_from(n.min(u16::MAX as u64)).ok())
                    .unwrap_or(0),
                loss_pct_x100: item
                    .get("loss_pct_x100")
                    .and_then(Value::as_u64)
                    .and_then(|n| u16::try_from(n.min(10_000)).ok())
                    .unwrap_or(0),
                load_pct_x100: item
                    .get("load_pct_x100")
                    .and_then(Value::as_u64)
                    .and_then(|n| u16::try_from(n.min(10_000)).ok())
                    .unwrap_or(0),
            });
        }
    }

    Ok(TelemetrySync {
        draining,
        relays,
        backbone,
    })
}

fn build_report_payload(
    broker: &Broker,
    started_at: Instant,
    relay_addr: &str,
    server_name: Option<&str>,
    region: &str,
    cert_fp: &str,
    bandwidth_cap_mbps: u32,
) -> String {
    let st = broker.stats();
    let edge_sessions = broker.edge_session_count();
    let metrics = broker.probe_metrics();
    let edges: Vec<Value> = broker
        .backbone_edges()
        .into_iter()
        .map(|e| {
            json!({
                "from_relay": e.from_relay,
                "to_relay": e.to_relay,
                "rtt_ms_x10": e.rtt_ms_x10,
                "jitter_ms_x10": e.jitter_ms_x10,
                "loss_pct_x100": e.loss_pct_x100,
                "load_pct_x100": e.load_pct_x100,
            })
        })
        .collect();

    json!({
        "relay_id": broker.relay_id(),
        "mode": broker.server_mode().as_str(),
        "region": region,
        "cert_fp": cert_fp,
        "bandwidth_cap_mbps": bandwidth_cap_mbps,
        "relay_addr": relay_addr,
        "server_name": server_name,
        "uptime_sec": started_at.elapsed().as_secs(),
        "hosts_online": st.hosts,
        "sessions_active": st.sessions.saturating_add(edge_sessions),
        "sessions_starting": st.starting,
        "fixed_codes": st.fixed,
        "retired_codes": st.retired,
        "total_video_bytes": 0,
        "total_file_bytes": broker.relayed_file_bytes(),
        "total_audio_bytes": 0,
        "total_ctrl_bytes": 0,
        "total_direct_bytes": 0,
        "load_pct_x100": metrics.load_bps_pct_x100.load(Ordering::Relaxed),
        "cpu_pct_x100": metrics.cpu_pct_x100.load(Ordering::Relaxed),
        "draining": metrics.is_draining(),
        "supports_tcp443": true,
        "supports_backbone": metrics.supports_backbone.load(Ordering::Relaxed),
        "backbone_edges": edges,
        "hosts": [],
        "sessions": [],
    })
    .to_string()
}

fn post_sync_blocking(
    agent: &ureq::Agent,
    url: &str,
    token: Option<&str>,
    body: &str,
) -> Result<String, String> {
    let mut req = agent
        .post(url)
        .header("Content-Type", "application/json");
    if let Some(tok) = token
        && !tok.is_empty()
    {
        req = req.header("X-Telemetry-Token", tok);
    }
    let mut resp = req
        .send(body.as_bytes())
        .map_err(|e| format!("POST failed: {e}"))?;
    resp.body_mut()
        .read_to_string()
        .map_err(|e| format!("read response failed: {e}"))
}

/// 若已配置（或可自动推导）遥测地址，启动后台遥测上报与目录/排空双向同步任务。
pub fn spawn_from_env(broker: Arc<Broker>, listen: SocketAddr, cert_fp: String) {
    let token = opt_env("AIRHAND_TELEMETRY_TOKEN");
    let Some(url_res) = resolve_telemetry_url(token.is_some()) else {
        return;
    };
    let url = match url_res {
        Ok(u) => u,
        Err(e) => {
            warn!("telemetry sync disabled: {e}");
            return;
        }
    };
    let interval_ms = opt_env("AIRHAND_TELEMETRY_INTERVAL_MS")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(DEFAULT_INTERVAL_MS)
        .clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    let relay_addr = opt_env("AIRHAND_PUBLIC_ADDR").unwrap_or_else(|| listen.to_string());
    let server_name = opt_env("AIRHAND_SERVER_NAME");
    let region = opt_env("AIRHAND_REGION").unwrap_or_else(|| "default".to_string());
    let bandwidth_cap_mbps = opt_env("AIRHAND_BANDWIDTH_CAP_MBPS")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1000)
        .max(10);
    let cert_fp_clean = cert_fp.trim().to_ascii_lowercase().replace(':', "");

    info!(
        url = %url,
        interval_ms,
        relay_id = broker.relay_id(),
        relay_addr = %relay_addr,
        region = %region,
        "Relay Fabric telemetry & directory sync enabled"
    );

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .into();
    let started_at = Instant::now();

    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(interval_ms));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut consecutive_failures: u32 = 0;

        loop {
            tick.tick().await;
            let payload = build_report_payload(
                &broker,
                started_at,
                &relay_addr,
                server_name.as_deref(),
                &region,
                &cert_fp_clean,
                bandwidth_cap_mbps,
            );
            let agent_c = agent.clone();
            let url_c = url.clone();
            let token_c = token.clone();
            let res = tokio::task::spawn_blocking(move || {
                post_sync_blocking(&agent_c, &url_c, token_c.as_deref(), &payload)
            })
            .await;

            match res {
                Ok(Ok(resp_body)) => {
                    if consecutive_failures > 0 {
                        info!(url = %url, "Relay Fabric telemetry sync recovered");
                        consecutive_failures = 0;
                    }
                    match parse_telemetry_response(&resp_body) {
                        Ok(sync) => {
                            if let Some(draining) = sync.draining {
                                broker.set_draining(draining);
                            }
                            if broker.server_mode().is_coordinator() && !sync.relays.is_empty() {
                                broker.update_relay_directory(sync.relays, sync.backbone);
                            }
                        }
                        Err(e) => {
                            debug!("failed to parse telemetry sync response: {e}");
                        }
                    }
                }
                Ok(Err(e)) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    if consecutive_failures == 1 || consecutive_failures.is_multiple_of(30) {
                        warn!(url = %url, failures = consecutive_failures, "telemetry sync failed: {e}");
                    } else {
                        debug!(url = %url, "telemetry sync failed: {e}");
                    }
                }
                Err(e) => {
                    debug!("telemetry sync task join error: {e}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_supports_http_and_https() {
        assert_eq!(
            normalize_telemetry_url("http://127.0.0.1:8787").unwrap(),
            "http://127.0.0.1:8787/v1/telemetry/report"
        );
        assert_eq!(
            normalize_telemetry_url("https://auth.example.com/").unwrap(),
            "https://auth.example.com/v1/telemetry/report"
        );
        assert_eq!(
            normalize_telemetry_url("https://auth.example.com/v1/telemetry/report").unwrap(),
            "https://auth.example.com/v1/telemetry/report"
        );
        assert!(normalize_telemetry_url("ftp://example.com").is_err());
    }

    #[test]
    fn parses_relay_directory_and_filters_signal_only_nodes() {
        let fp1 = "11".repeat(32);
        let fp2 = "22".repeat(32);
        let body = json!({
            "ok": true,
            "relay_id": 1,
            "draining": true,
            "relays": [
                {
                    "id": 1,
                    "name": "Coord",
                    "region": "us-west",
                    "addrs": ["1.1.1.1:4433"],
                    "cert_fp": fp1,
                    "mode": "signal",
                    "bandwidth_cap_mbps": 1000,
                    "draining": false
                },
                {
                    "id": 20,
                    "name": "Tokyo-Edge",
                    "region": "jp-tok",
                    "addrs": ["2.2.2.2:4433"],
                    "cert_fp": fp2,
                    "mode": "relay",
                    "bandwidth_cap_mbps": 2000,
                    "load_pct_x100": 1500,
                    "draining": false,
                    "supports_tcp443": true,
                    "supports_backbone": true
                }
            ],
            "backbone": [
                {
                    "from_relay": 10,
                    "to_relay": 20,
                    "rtt_ms_x10": 320,
                    "jitter_ms_x10": 8,
                    "loss_pct_x100": 0,
                    "load_pct_x100": 500
                }
            ]
        })
        .to_string();

        let sync = parse_telemetry_response(&body).unwrap();
        assert_eq!(sync.draining, Some(true));
        assert_eq!(sync.relays.len(), 1);
        assert_eq!(sync.relays[0].id, 20);
        assert_eq!(sync.relays[0].cert_fp, [0x22u8; 32]);
        assert_eq!(sync.relays[0].bandwidth_cap_mbps, 2000);
        assert_eq!(sync.backbone.len(), 1);
        assert_eq!(sync.backbone[0].from_relay, 10);
        assert_eq!(sync.backbone[0].to_relay, 20);
        assert_eq!(sync.backbone[0].rtt_ms_x10, 320);
    }
}
