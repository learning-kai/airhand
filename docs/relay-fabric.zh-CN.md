# Airhand Global Relay Fabric 架构设计与多服务器部署运维指南

> 本文档对应已落地的 **Airhand Global Relay Fabric（M1–M4）** 全套代码实现，涵盖零握手物理层探测网、控制面/数据面解耦、Ed25519 无状态中转票据、双端联合最优求解器（含两跳骨干 Argo 模式）、Make-Before-Break 热迁移与零中断优雅排空。

---

## 1. 架构总览

```text
                    ┌──────────────────────────────────────────┐
                    │       auth-server (控制目录 & 遥测汇聚)     │
                    │  GET /v1/relays · /v1/me · /v1/admin/*   │
                    └────────────────────┬─────────────────────┘
                                         │ 2s 遥测/排空状态同步
             ┌───────────────────────────┴───────────────────────────┐
             ▼                                                       ▼
┌────────────────────────────┐                          ┌────────────────────────────┐
│  Coordinator #1 (--mode=   │  Active-Active           │  Coordinator #2 (--mode=   │
│  signal 或 hybrid)         │◄── 共享 Ed25519 种子 ───►│  signal 或 hybrid)         │
│  · 控制码目录 / 账号鉴权     │                          │  · 控制码目录 / 账号鉴权     │
│  · 汇聚双端 ProbeVector     │                          │  · 汇聚双端 ProbeVector     │
│  · RouteSolver 联合求解     │                          │  · RouteSolver 联合求解     │
│  · 签发 60s Ed25519 票据    │                          │  · 签发 60s Ed25519 票据    │
└─────────────┬──────────────┘                          └─────────────┬──────────────┘
              │ 信令：RelayDirectory / RelaySwitch                     │
    ┌─────────┴───────────────────────────────────────────────────────┴─────────┐
    ▼                                                                           ▼
┌─────────────────────┐      16B→24B 无状态物理层 UDP 探活      ┌─────────────────────┐
│    Host (被控端)     │──────────────────────────────────────►│  Controller (控制端) │
│  RelayProber +      │                                       │  RelayProber +      │
│  RelayPool +        │                                       │  RelayPool +        │
│  Paths (双槽热迁移)  │                                       │  Paths (双槽热迁移)  │
└──────────┬──────────┘                                       └──────────┬──────────┘
           │ airhand-edge/1 (Ed25519 票据验签 ~40µs，零 SQLite)           │
           ▼                                                             ▼
┌───────────────────────────┐    BBR QUIC Backbone (Argo)     ┌───────────────────────────┐
│ Edge Relay #10 (如 上海)   │◄═══ airhand-backbone/1 ═══════►│ Edge Relay #20 (如 东京)   │
│ --mode=relay              │   13B 流头 + 4B 数据报头零拷贝   │ --mode=relay              │
└───────────────────────────┘                                 └───────────────────────────┘
```

### 核心模块与代码位置

| 里程碑 | 能力 | 核心文件 |
| --- | --- | --- |
| **M1** | 16B/24B 无状态物理层探活协议、全局联合求解器 | `crates/airhand-proto/src/relay_fabric.rs`、`crates/airhand-proto/src/signal.rs` |
| **M1** | 物理网卡旁路并发探测、熔断器（60s→180s→300s）、ε-greedy 调度器 | `crates/airhand-link/src/relay_probe.rs`、`crates/airhand-link/src/direct/socket.rs` |
| **M1** | 服务端 UDP `poll_recv` 零堆分配微秒级探活秒回 | `server/src/main.rs`（`ServerUdpSocket::poll_recv`）、`server/src/broker/fabric.rs`（`ProbeMetrics`） |
| **M1** | 多节点目录表、多节点遥测与管理后台一键排空 | `auth-server/server.py`、`auth-server/admin.html` |
| **M2** | Ed25519 无状态票据签发（`TicketAuthority`）与边缘本地验签（`TicketVerifier`） | `server/src/ticket.rs` |
| **M2** | `hybrid` / `signal` / `relay` 三模式运行 + 边缘连接池（严格指纹固定） | `server/src/broker/fabric.rs`、`server/src/broker/mod.rs`、`crates/airhand-link/src/relay_pool.rs` |
| **M3** | Make-Before-Break 双槽热迁移（300ms 重叠双发、单调 `relay_epoch`、静默回滚） | `crates/airhand-link/src/paths.rs`、`crates/airhand-link/src/host/write.rs` |
| **M3** | 迟滞迁移控制器 + `SIGUSR1` / 后台一键优雅排空（Graceful Drain） | `crates/airhand-link/src/paths.rs`（`RelayMigrationController`）、`server/src/main.rs` |
| **M4** | 边缘间持久 BBR QUIC 骨干网（`airhand-backbone/1`）、Argo 两跳自动选路与转发 | `server/src/backbone.rs`、`server/src/broker/relay.rs`、`server/src/broker/fabric.rs` |
| **M4** | 多协调器 Active-Active Happy Eyeballs 故障转移（不影响在线媒体会话） | `crates/airhand-link/src/relay_pool.rs`（`CoordinatorPool`） |

---

## 2. 线协议与选路数学模型

### 2.1 16B / 24B 无状态物理层 UDP 探活包

与 QUIC（Short Header bit6=1 / Long Header bit7=1）、STUN、Disco 及旧版 4B 打洞包完全正交（首字节 `0x00`）：

* **请求（16B）**：`[0x00, 'a', 'h', 'r'] | nonce (8B) | flags (1B) | reserved (3B)`
* **响应（24B）**：`[0x00, 'a', 'h', 'R'] | nonce (8B) | load_bps_pct_x100 (u16 LE) | cpu_pct_x100 (u16 LE) | active_sessions (u16 LE) | flags (1B) | relay_id (u16 LE) | reserved (3B)`
  * `flags` 位：`bit0 = HEALTHY`、`bit1 = DRAINING`、`bit2 = SUPPORTS_BACKBONE`。
* 服务端在 `ServerUdpSocket::poll_recv` 中原地解包并无锁读取原子指标回包，**不分配堆内存、不进入 QUIC 栈、不消耗连接额度**。

### 2.2 全局联合代价函数（`RouteSolver`）

求解器同时评估所有单跳候选 $R_i$ 与两跳骨干候选 $(R_a, R_b)$：

* **单跳总代价**：
  $$C_{\text{1-hop}}(R_i) = (\text{RTT}_H + \text{RTT}_C) + 2.0 \cdot (\text{Jitter}_H + \text{Jitter}_C) + 400 \cdot \max(\text{Loss}_H, \text{Loss}_C) + P_{\text{load}}(R_i) + P_{\text{proto}}(H) + P_{\text{proto}}(C)$$
* **两跳骨干总代价（Argo 模式）**：
  $$C_{\text{2-hop}}(R_a, R_b) = \text{Leg}(H \to R_a) + \text{Backbone}(R_a \to R_b) + \text{Leg}(R_b \to C) + P_{\text{load}}(R_a) + P_{\text{load}}(R_b) + 4.0\text{ ms}$$
* **凸负载惩罚 $P_{\text{load}}$**：
  * 排空态（`draining = true`）或负载 $\ge 92\%$：直接剔除；
  * $0\%\text{–}60\%$：平滑线性 $0\text{–}10\text{ ms}$；
  * $60\%\text{–}85\%$：二次陡增 $+0\text{–}60\text{ ms}$；
  * $85\%\text{–}92\%$：急剧抬升 $+60\text{–}300\text{ ms}$，自动把新流量导向低负载节点。
* **Power-of-Two-Choices（P2C）均衡**：当 Top-2 候选分差 $< 8\text{ ms}$ 时，按剩余可用带宽余量（`headroom_mbps`）加权随机择一，避免惊群效应。
* **Make-Before-Break 迟滞门控**：
  * 常规优化切换：需**连续 3 个探测周期**满足新路径得分 $< 0.78 \times$ 当前得分且绝对收益 $\ge 15\text{ ms}$，并遵守 20s 最小冷却期；
  * 紧急切换（节点排空 `Draining`、丢包 $\ge 4\%$ `Degraded` 或链路中断 `PathLost`）：立即绕过冷却期触发热迁移。

---

## 3. 多服务器部署指南

### 场景 A：单机兼容模式（默认 `hybrid`，零破坏性）

完全兼容既有部署，无需改动任何旧环境变量：

```bash
AIRHAND_LISTEN=0.0.0.0:4433 \
AIRHAND_AUTH_URL=https://auth.example.com \
./airhand-server
```

### 场景 B：多服务器全球边缘加速（1 台协调器 + N 台无状态边缘节点）

#### 1. 生成多协调器共享的 Ed25519 票据种子（32 字节 64 位十六进制）

```bash
openssl rand -hex 32
# 将输出保存为 AIRHAND_TICKET_SEED_HEX（仅配置在协调器上，绝不放到边缘节点）
```

#### 2. 启动协调器（`--mode=signal` 或 `--mode=hybrid`）

```bash
AIRHAND_SERVER_MODE=signal \
AIRHAND_RELAY_ID=1 \
AIRHAND_LISTEN=0.0.0.0:4433 \
AIRHAND_AUTH_URL=https://auth.example.com \
AIRHAND_TICKET_SEED_HEX=<64位私钥种子> \
AIRHAND_TELEMETRY_URL=http://127.0.0.1:8787/v1/telemetry/report \
AIRHAND_TELEMETRY_TOKEN=<与 auth-server TELEMETRY_TOKEN 一致> \
./airhand-server
```

启动日志会打印 `Relay Fabric Ed25519 ticket pubkey: <64位公钥>` 与证书 SHA-256 指纹。

#### 3. 在全球任意 VPS 一键拉起无状态边缘节点（`--mode=relay`）

> 边缘节点**不需要 SQLite 数据库，不需要配置 `AIRHAND_AUTH_URL`，不需要接触账号凭据**，仅需协调器的 64 位 Ed25519 公钥即可本地 40µs 验签接流！

例如东京边缘节点（ID `20`）；若配置了 `AIRHAND_TELEMETRY_URL`（同时支持 `http://` 与 `https://`）和 `AIRHAND_PUBLIC_ADDR`，启动后 2 秒内会**自动注册进 `auth-server` 节点池并实时同步排空状态**，连后台手动录入都可以省掉：

```bash
AIRHAND_SERVER_MODE=relay \
AIRHAND_RELAY_ID=20 \
AIRHAND_LISTEN=0.0.0.0:4433 \
AIRHAND_PUBLIC_ADDR=198.51.100.20:4433 \
AIRHAND_SERVER_NAME=Tokyo-Edge \
AIRHAND_REGION=jp-tok \
AIRHAND_BANDWIDTH_CAP_MBPS=1000 \
AIRHAND_TICKET_PUBKEY_HEX=<协调器打印的64位Ed25519公钥> \
AIRHAND_TELEMETRY_URL=https://auth.example.com/v1/telemetry/report \
AIRHAND_TELEMETRY_TOKEN=<与 auth-server TELEMETRY_TOKEN 一致> \
AIRHAND_BACKBONE_PEERS="10@203.0.113.10:4433#<上海节点64位证书指纹>" \
./airhand-server
```

#### 4. （可选）在 `auth-server` 管理后台手动登记或编辑多节点池

若边缘节点未配置 `AIRHAND_TELEMETRY_URL`，也可在 `auth-server` 管理后台 → **网络与中继 → Global Relay Fabric 多节点集群调度与优雅排空** 面板手动添加，或调用 `POST /v1/admin/relays/upsert`：

```bash
curl -X POST https://auth.example.com/v1/admin/relays/upsert \
  -H "Authorization: Bearer <ADMIN_TOKEN>" \
  -H "Content-Type: application/json" \
  -d '{
    "id": 20,
    "name": "Tokyo-Edge",
    "region": "jp-tok",
    "addrs": ["198.51.100.20:4433"],
    "cert_fp": "<东京节点64位证书指纹>",
    "bandwidth_cap_mbps": 1000,
    "mode": "relay",
    "supports_tcp443": true,
    "supports_backbone": true
  }'
```

保存后 2 秒内，协调器自动同步最新目录并通过 `ServerMsg::RelayDirectory` 推送给所有在线 `v1.2.1+` 客户端；两端并发完成 16B/24B UDP 探活并自动收敛至全局最优路径。

---

## 4. 零中断运维：优雅排空（Graceful Drain）手册

在升级某台边缘节点或重启机房维护前，无需踢掉在线用户：

1. **方式一（管理后台一键排空）**：在 `auth-server` 后台点击目标节点的 **「维护排空」**（或调用 `POST /v1/admin/relays/drain` 传 `{"id": 20, "draining": true}`），2 秒内节点同步到排空态；
2. **方式二（宿主机本机信号）**：向该节点进程发送 `kill -USR1 <pid>`，即时切换 `draining` 标志；
3. **自动无感热迁**：
   * 节点在 24B 探活回包中立即置位 `PROBE_RESP_FLAG_DRAINING`，新会话自动避开；
   * 控制面为该节点上全部存量会话重新求解次优健康节点并下发新 `relay_epoch` 的 `RelaySwitch`；
   * 两端在 300ms Make-Before-Break 重叠期内双发镜像后原子切换，旧节点会话数归零后即可安全停机升级。
