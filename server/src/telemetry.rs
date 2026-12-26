//! 多节点 Global Relay Fabric 实时遥测上报、目录/排空双向同步与 NOC 远程强控执行器。
//!
//! * 定期（默认 2s）以 HTTP/HTTPS JSON POST 向 `auth-server`（`/v1/telemetry/report`）上报本节点
//!   完整拓扑快照（在线主机、活跃会话及 Fabric 路由、无状态边缘会话与分通道字节、实时负载与骨干边）；
//! * 自动将本节点实时带宽占用百分比写入 `ProbeMetrics::load_bps_pct_x100`，供 16B→24B UDP 探活秒回使用；
//! * 同步解析服务端返回的 `{ draining, relays, backbone, blocked_ips, commands }`：
//!   - 2 秒内同步管理后台 IP 黑名单、一键「维护排空」与全网多节点目录；
//!   - 执行监控网站下发的远程强控指令（人工切服热迁 `force_migrate`、断开会话 `kill_session`、
//!     踢下线主机 `kick_host`、全网重推目录 `broadcast_directory`、动态调整文件上限 `set_file_limit`）并回执确认。

use std::net::{IpAddr, SocketAddr};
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

#[derive(Debug, Clone)]
pub struct AdminCommand {
    pub id: u64,
    pub action: String,
    pub params: Value,
}

#[derive(Debug, Default)]
pub struct TelemetrySync {
    pub draining: Option<bool>,
    pub relays: Vec<RelayDescriptor>,
    pub backbone: Vec<BackboneEdge>,
    pub blocked_ips: Option<Vec<IpAddr>>,
    pub commands: Vec<AdminCommand>,
}

/// 解析 `auth-server` `/v1/telemetry/report` 返回的排空标志、全局中转目录、骨干矩阵、IP 黑名单与远程控制指令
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

    let blocked_ips = val.get("blocked_ips").and_then(Value::as_array).map(|arr| {
        arr.iter()
            .filter_map(Value::as_str)
            .filter_map(|s| s.trim().parse::<IpAddr>().ok())
            .collect::<Vec<_>>()
    });

    let mut commands = Vec::new();
    if let Some(arr) = val.get("commands").and_then(Value::as_array) {
        for item in arr {
            let Some(id) = item.get("id").and_then(Value::as_u64).filter(|&id| id > 0) else {
                continue;
            };
            let Some(action) = item.get("action").and_then(Value::as_str) else {
                continue;
            };
            let params = item.get("params").cloned().unwrap_or(Value::Null);
            commands.push(AdminCommand {
                id,
                action: action.trim().to_string(),
                params,
            });
        }
    }

    Ok(TelemetrySync {
        draining,
        relays,
        backbone,
        blocked_ips,
        commands,
    })
}

/// 在本节点执行监控后台下发的单条远程控制指令，返回简短执行回执文本
pub fn execute_admin_command(broker: &Broker, cmd: &AdminCommand) -> String {
    match cmd.action.as_str() {
        "force_migrate" => {
            let sid = cmd
                .params
                .get("session_id")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let host_rid = cmd
                .params
                .get("target_relay_id")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .unwrap_or(0);
            let ctrl_rid = cmd
                .params
                .get("target_ctrl_relay_id")
                .and_then(Value::as_u64)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 0);
            if sid == 0 || host_rid == 0 {
                "invalid_params".to_string()
            } else if broker.admin_force_migrate_session(sid, host_rid, ctrl_rid) {
                format!("migrated session {sid} -> relay #{host_rid}")
            } else {
                format!("session {sid} or target relay #{host_rid} unavailable")
            }
        }
        "kill_session" => {
            let sid = cmd
                .params
                .get("session_id")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if sid > 0 && broker.admin_kill_session(sid) {
                format!("killed session {sid}")
            } else {
                format!("session {sid} not active on node #{}", broker.relay_id())
            }
        }
        "kick_host" => {
            let code = cmd
                .params
                .get("code")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            if code > 0 && broker.admin_kick_host(code) {
                format!("kicked host #{code}")
            } else {
                format!("host #{code} not online")
            }
        }
        "broadcast_directory" => {
            let count = broker.admin_broadcast_directory();
            format!("pushed RelayDirectory to {count} clients")
        }
        "set_file_limit" => {
            let raw = cmd.params.get("max_file_bytes");
            let limit = match raw {
                Some(Value::Null) | None => None,
                Some(v) => v.as_u64(),
            };
            broker.admin_set_file_limit(limit);
            match limit {
                None => "file limit set to unlimited".to_string(),
                Some(0) => "relay file transfer disabled".to_string(),
                Some(b) => format!("file limit set to {b} bytes"),
            }
        }
        "set_draining" => {
            let draining = cmd
                .params
                .get("draining")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            broker.set_draining(draining);
            format!("draining={draining}")
        }
        other => format!("unsupported_action:{other}"),
    }
}

fn build_report_payload(
    broker: &Broker,
    relay_addr: &str,
    server_name: Option<&str>,
    region: &str,
    cert_fp: &str,
    bandwidth_cap_mbps: u32,
    ack_commands: &[(u64, String)],
) -> (String, u64) {
    let snap = broker.telemetry_snapshot(relay_addr, server_name);
    let total_relay_bytes = snap
        .total_video_bytes
        .saturating_add(snap.total_file_bytes)
        .saturating_add(snap.total_audio_bytes)
        .saturating_add(snap.total_ctrl_bytes);
    let metrics = broker.probe_metrics();

    let hosts: Vec<Value> = snap
        .hosts
        .iter()
        .map(|h| {
            json!({
                "code": h.code,
                "name": h.name,
                "os": h.os,
                "ip": h.ip,
                "rtt_ms": h.rtt_ms,
                "uptime_sec": h.uptime_sec,
                "active_sessions": h.active_sessions,
                "ready": h.ready,
            })
        })
        .collect();

    let sessions: Vec<Value> = snap
        .sessions
        .iter()
        .map(|s| {
            json!({
                "session_id": s.session_id,
                "host_code": s.host_code,
                "host_name": s.host_name,
                "host_os": s.host_os,
                "host_ip": s.host_ip,
                "ctrl_name": s.ctrl_name,
                "ctrl_os": s.ctrl_os,
                "ctrl_ip": s.ctrl_ip,
                "started": s.started,
                "duration_sec": s.duration_sec,
                "host_rtt_ms": s.host_rtt_ms,
                "ctrl_rtt_ms": s.ctrl_rtt_ms,
                "loss_pct": s.loss_pct,
                "video_bytes": s.video_bytes,
                "file_bytes": s.file_bytes,
                "audio_bytes": s.audio_bytes,
                "ctrl_bytes": s.ctrl_bytes,
                "frame_streams": s.frame_streams,
                "file_streams": s.file_streams,
                "direct_path": s.direct_path,
                "direct_rtt_ms": s.direct_rtt_ms,
                "direct_loss_pct": s.direct_loss_pct,
                "direct_bytes": s.direct_bytes,
                "host_relay_id": s.host_relay_id,
                "ctrl_relay_id": s.ctrl_relay_id,
                "relay_epoch": s.relay_epoch,
                "route_kind": s.route_kind,
            })
        })
        .collect();

    let edge_sessions: Vec<Value> = snap
        .edge_sessions
        .iter()
        .map(|e| {
            json!({
                "session_id": e.session_id,
                "relay_epoch": e.relay_epoch,
                "peer_relay_id": e.peer_relay_id,
                "host_ip": e.host_ip,
                "ctrl_ip": e.ctrl_ip,
                "host_rtt_ms": e.host_rtt_ms,
                "ctrl_rtt_ms": e.ctrl_rtt_ms,
                "duration_sec": e.duration_sec,
                "video_bytes": e.video_bytes,
                "file_bytes": e.file_bytes,
                "audio_bytes": e.audio_bytes,
                "ctrl_bytes": e.ctrl_bytes,
            })
        })
        .collect();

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

    let acks: Vec<Value> = ack_commands
        .iter()
        .map(|(id, result)| json!({ "id": id, "result": result }))
        .collect();

    let body = json!({
        "relay_id": snap.relay_id,
        "mode": snap.mode,
        "region": region,
        "cert_fp": cert_fp,
        "ticket_pubkey_hex": snap.ticket_pubkey_hex,
        "bandwidth_cap_mbps": bandwidth_cap_mbps,
        "relay_addr": snap.relay_addr,
        "server_name": snap.server_name,
        "uptime_sec": snap.uptime_sec,
        "hosts_online": snap.hosts_online,
        "sessions_active": snap.sessions_active,
        "sessions_starting": snap.sessions_starting,
        "fixed_codes": snap.fixed_codes,
        "retired_codes": snap.retired_codes,
        "total_video_bytes": snap.total_video_bytes,
        "total_file_bytes": snap.total_file_bytes,
        "total_audio_bytes": snap.total_audio_bytes,
        "total_ctrl_bytes": snap.total_ctrl_bytes,
        "total_direct_bytes": snap.total_direct_bytes,
        "sessions_started_total": snap.sessions_started_total,
        "sessions_ended_total": snap.sessions_ended_total,
        "file_limit_bytes": snap.file_limit_bytes,
        "blocked_ips_count": snap.blocked_ips_count,
        "load_pct_x100": metrics.load_bps_pct_x100.load(Ordering::Relaxed),
        "cpu_pct_x100": metrics.cpu_pct_x100.load(Ordering::Relaxed),
        "draining": metrics.is_draining(),
        "supports_tcp443": true,
        "supports_backbone": metrics.supports_backbone.load(Ordering::Relaxed),
        "backbone_edges": edges,
        "hosts": hosts,
        "sessions": sessions,
        "edge_sessions": edge_sessions,
        "command_acks": acks,
    })
    .to_string();

    (body, total_relay_bytes)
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

/// 若已配置（或可自动推导）遥测地址，启动后台遥测上报、目录/排空双向同步与 NOC 远程控制任务。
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
        "Relay Fabric telemetry, directory sync & NOC remote control enabled"
    );

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .into();

    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(interval_ms));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut consecutive_failures: u32 = 0;
        let mut prev_bytes: Option<(Instant, u64)> = None;
        let mut pending_acks: Vec<(u64, String)> = Vec::new();
        let mut seen_cmd_ids: std::collections::VecDeque<u64> = std::collections::VecDeque::new();

        loop {
            tick.tick().await;
            let (payload, cur_total_bytes) = build_report_payload(
                &broker,
                &relay_addr,
                server_name.as_deref(),
                &region,
                &cert_fp_clean,
                bandwidth_cap_mbps,
                &pending_acks,
            );
            let now = Instant::now();
            if let Some((last_t, last_b)) = prev_bytes {
                let dt = now.saturating_duration_since(last_t).as_secs_f64().max(0.2);
                let delta = cur_total_bytes.saturating_sub(last_b);
                let mbps = (delta as f64 * 8.0) / (dt * 1_000_000.0);
                let pct_x100 = ((mbps / f64::from(bandwidth_cap_mbps)) * 10_000.0)
                    .round()
                    .clamp(0.0, 10_000.0) as u16;
                broker
                    .probe_metrics()
                    .load_bps_pct_x100
                    .store(pct_x100, Ordering::Relaxed);
            }
            prev_bytes = Some((now, cur_total_bytes));

            let agent_c = agent.clone();
            let url_c = url.clone();
            let token_c = token.clone();
            let res = tokio::task::spawn_blocking(move || {
                post_sync_blocking(&agent_c, &url_c, token_c.as_deref(), &payload)
            })
            .await;

            match res {
                Ok(Ok(resp_body)) => {
                    pending_acks.clear();
                    if consecutive_failures > 0 {
                        info!(url = %url, "Relay Fabric telemetry sync recovered");
                        consecutive_failures = 0;
                    }
                    match parse_telemetry_response(&resp_body) {
                        Ok(sync) => {
                            if let Some(draining) = sync.draining {
                                broker.set_draining(draining);
                            }
                            if let Some(ips) = sync.blocked_ips {
                                broker.admin_sync_ip_blacklist(ips);
                            }
                            if broker.server_mode().is_coordinator() && !sync.relays.is_empty() {
                                broker.update_relay_directory(sync.relays, sync.backbone);
                            }
                            for cmd in sync.commands {
                                if seen_cmd_ids.contains(&cmd.id) {
                                    pending_acks.push((cmd.id, "already_executed".to_string()));
                                    continue;
                                }
                                let outcome = execute_admin_command(&broker, &cmd);
                                info!(
                                    cmd_id = cmd.id,
                                    action = %cmd.action,
                                    outcome = %outcome,
                                    "executed remote NOC admin command"
                                );
                                seen_cmd_ids.push_back(cmd.id);
                                if seen_cmd_ids.len() > 256 {
                                    seen_cmd_ids.pop_front();
                                }
                                pending_acks.push((cmd.id, outcome));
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
    fn parses_relay_directory_commands_and_blocked_ips() {
        let fp1 = "11".repeat(32);
        let fp2 = "22".repeat(32);
        let body = json!({
            "ok": true,
            "relay_id": 1,
            "draining": true,
            "blocked_ips": ["203.0.113.55", "invalid-ip", "2001:db8::1"],
            "commands": [
                {
                    "id": 99,
                    "action": "force_migrate",
                    "params": { "session_id": 1234, "target_relay_id": 20 }
                }
            ],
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
        assert_eq!(sync.blocked_ips.as_ref().unwrap().len(), 2);
        assert_eq!(sync.commands.len(), 1);
        assert_eq!(sync.commands[0].id, 99);
        assert_eq!(sync.commands[0].action, "force_migrate");
    }

    #[test]
    fn executes_noc_admin_commands_and_syncs_ip_blacklist() {
        let cfg = crate::broker::Config {
            max_sessions_per_host: 8,
            db: None,
            max_conns_per_ip: crate::broker::Config::DEFAULT_MAX_CONNS_PER_IP,
            new_codes_per_ip: crate::broker::Config::DEFAULT_NEW_CODES_PER_IP,
            connects_per_minute: crate::broker::Config::DEFAULT_CONNECTS_PER_MINUTE,
            file_limit: Some(crate::broker::Config::DEFAULT_FILE_LIMIT),
        };
        let broker = crate::broker::Broker::new_with_fabric(
            cfg,
            crate::broker::FabricConfig {
                mode: crate::broker::fabric::ServerMode::Relay,
                relay_id: 20,
                probe_metrics: crate::broker::fabric::ProbeMetrics::new(20, true),
                ticket_authority: None,
                ticket_verifier: None,
                backbone: None,
            },
        )
        .unwrap();

        let res = execute_admin_command(
            &broker,
            &AdminCommand {
                id: 1,
                action: "set_file_limit".to_string(),
                params: json!({ "max_file_bytes": 123456 }),
            },
        );
        assert_eq!(res, "file limit set to 123456 bytes");
        assert_eq!(broker.effective_file_limit(), Some(123456));

        let res_unlim = execute_admin_command(
            &broker,
            &AdminCommand {
                id: 2,
                action: "set_file_limit".to_string(),
                params: json!({ "max_file_bytes": null }),
            },
        );
        assert_eq!(res_unlim, "file limit set to unlimited");
        assert_eq!(broker.effective_file_limit(), None);

        let res_drain = execute_admin_command(
            &broker,
            &AdminCommand {
                id: 3,
                action: "set_draining".to_string(),
                params: json!({ "draining": true }),
            },
        );
        assert_eq!(res_drain, "draining=true");
        assert!(broker.probe_metrics().is_draining());

        let ip: std::net::IpAddr = "203.0.113.77".parse().unwrap();
        broker.admin_sync_ip_blacklist(vec![ip]);

        let snap = broker.telemetry_snapshot("127.0.0.1:4433", Some("TestEdge"));
        assert_eq!(snap.relay_id, 20);
        assert_eq!(snap.mode, "relay");
        assert_eq!(snap.blocked_ips_count, 1);
        assert_eq!(snap.file_limit_bytes, None);
        assert_eq!(snap.server_name.as_deref(), Some("TestEdge"));
    }
}
