<p align="center">
  <img src="assets/icon.svg" width="108" height="108" alt="AirHand">
</p>

<h1 align="center">AirHand</h1>

<p align="center">
  <b>Zero-config LAN direct · Up to 120 fps GPU remote desktop · End-to-end encrypted over QUIC</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Protocol-QUIC%20%2B%20BBR-FF6B35?style=flat-square" alt="QUIC + BBR">
  <img src="https://img.shields.io/badge/Codec-AV1%20%7C%20HEVC%20%7C%20H.264-FF9C30?style=flat-square" alt="AV1 HEVC H264">
  <img src="https://img.shields.io/badge/LAN-Auto%20Discover%20%26%20Direct-10B981?style=flat-square" alt="LAN Direct">
  <img src="https://img.shields.io/badge/Security-E2EE%20%2B%20TLS%201.3-3B82F6?style=flat-square" alt="E2EE">
  <img src="https://img.shields.io/badge/License-MIT-64748B?style=flat-square" alt="MIT License">
</p>

<p align="center">
  <b>English</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="#quick-start">Quick Start</a> · <a href="#why-airhand">Highlights</a> · <a href="#documentation">Docs</a>
</p>

---

**AirHand** is a cross-platform remote desktop engineered for **ultra-low latency** and **effortless everyday use**. One lightweight app acts as both **host** and **controller**: on the same LAN, computers discover each other automatically and connect in 1 hop with **no relay server or Tailscale required**; across the internet, a single Docker command spins up your own end-to-end encrypted QUIC relay with automatic P2P hole-punching.

> [!NOTE]
> **Active development (`0.4.1`, protocol v10)**: Build the relay server, clients, and web console from the same v10 revision; older builds cannot be mixed. [Protocol versions](docs/development.md#protocol-versions)

## Why AirHand

### 1. Out-of-the-Box Simplicity
- **Zero-config LAN direct**: Desktop clients automatically discover nearby AirHand hosts on the same Wi-Fi/LAN in ~450 ms. Even when the relay server is offline, saved devices reachable on LAN stay unlocked for 1-click direct control—no relay setup or VPN mesh needed.
- **1-click invite & smart paste**: Click **Copy invite** to share a combined `ID / Pairing Code` (or LAN endpoint). Paste any invite message, 6-digit ID, `ID + pairing code`, LAN IP, or `airhand://` link directly into the quick-connect box—AirHand parses it automatically and connects in one step.
- **Sane defaults & auto-submit pairing**: Ships with **Smooth 60 fps / 8 Mbps adaptive** quality and **no screen lock on exit** by default (toggleable anytime for shared PCs). Typing or pasting the 6th digit of a pairing code submits immediately.
- **Instant settings search & 1-click presets**: Search across every settings tab with live inline toggles, or switch between **Personal / Fast LAN**, **Office / High Security**, and **Laptop / Battery Saver** presets in a single click—plus safe **Restore recommended defaults** without losing saved devices.

### 2. Engineered for Low Latency
- **End-to-end GPU pipeline**: Hardware encoding on the host (NVENC / Quick Sync / AMF / VideoToolbox / MediaCodec, zero B-frames; ~7 ms/frame measured for 4K→1080p hardware AV1 on RTX) paired with hardware-preferred WebCodecs / MediaCodec decoding and a tight decode queue.
- **QUIC + BBR tuned for LAN & Wi-Fi**: One QUIC stream per video frame prevents head-of-line blocking; LAN-tuned QUIC (5 ms initial RTT, 1 ms ACK delay), 250 Hz pointer coalescing, 4 ms ACKs, and local cursor rendering eliminate stickiness.
- **Zero lag build-up**: Stale frames are dropped in favor of the latest frame with reference-frame invalidation (Windows H.264 / NVIDIA AV1) instead of massive keyframe stalls; idle desktops consume virtually zero bandwidth.

### 3. Complete Remote Toolkit
- **Tabbed console & drag-and-drop transfer**: Control multiple machines side by side or in multi-screen overview; drag files directly onto the remote canvas to upload straight to the remote Desktop, alongside a built-in Remote File Explorer, Remote Terminal, and `Ctrl+K` Command Palette.
- **Deep OS integration**: Windows system service controls lock screens, sign-in screens, and UAC prompts; automatic virtual display when physical monitors are off; macOS 1-click AWDL pause to eliminate periodic AirDrop Wi-Fi stutter; privacy black-screen mode; two-way clipboard sync, system audio, and microphone forwarding.

## Quick Start

### Option A: Same LAN (Zero Config, 10 Seconds)

1. Download and install AirHand from [GitHub Releases](https://github.com/learning-kai/airhand/releases) on both computers.
2. On first launch, choose **Use LAN Direct (No Server Required)**.
3. Click **LAN Direct** on any automatically discovered host card, enter its 6-digit pairing code once (auto-submits on the 6th digit), and you're live at 60 fps.

### Option B: Across Networks (1-Command Self-Hosted Relay)

On any reachable host with Docker and **UDP 4433** open:

```bash
git clone https://github.com/learning-kai/airhand.git
cd airhand
docker compose up -d

# Generate a 1-click invite code (airhand://server?...) and QR code
docker compose exec airhand airhand-server invite relay.example.com:4433 "My Relay"
```

Paste the `airhand://server?...` invite into the desktop onboarding screen (or scan the QR code on mobile). Keep the `data/` directory across upgrades—it stores your server certificate and fixed control-code database.

> [!TIP]
> **No-install browser access**: Deploy the web console with Docker and control your machines from any modern browser:
> ```bash
> cd web
> AIRHAND_SERVER=relay.example.com:4433 AIRHAND_SERVER_FP=<fingerprint> docker compose up -d
> ```
> See [Deployment → Web console](docs/deploy.md#web-console-docker).

## Platforms

| Platform | Host | Controller | Notes |
| --- | :---: | :---: | --- |
| **Windows 10 / 11** | ✅ | ✅ | Runs as a system service when installed for all users (lock screen & UAC supported) |
| **macOS 13+** | ✅ | ✅ | Requires Screen & System Audio Recording + Accessibility permissions; built-in AWDL pause |
| **Linux** | ✅ | ✅ | X11 host (software encoding); full desktop controller |
| **Android 7+ Phone / Tablet** | ✅ | ✅ | Accessibility service enables remote input; trackpad, hardware keyboard/mouse & TV support |
| **iOS / iPadOS 17+** | View only | ✅ | Touch, keyboard, iPad pointer lock; host sharing uses system screen broadcast |
| **Browser (Web Console)** | — | ✅ | Chrome / Edge, Safari 16.4+, Firefox 130+ |

See [Known limitations](docs/limitations.md) for platform caveats.

## Architecture

```mermaid
flowchart LR
    ctrl["Controller<br/>Windows / macOS / Linux / Android / iOS / Web"]
    host["Host<br/>Windows / macOS / Linux / Android / iOS"]
    relay["Lightweight Relay<br/>airhand-server (UDP 4433)"]

    ctrl <==>|"1. Same-LAN auto-discovery · 1-hop QUIC direct (UDP 4434)"| host
    ctrl <-->|"2. Cross-network signaling / fallback (TLS 1.3 + E2EE)"| relay
    relay <-->|"QUIC · Encrypted bytes only"| host
```

- **Same LAN**: Automatic UDP discovery establishes a 1-hop encrypted QUIC connection directly between devices—zero relay hop.
- **Cross-network**: Self-hosted `airhand-server` handles fixed 6-digit codes and NAT traversal; switches to direct P2P whenever possible and falls back seamlessly if blocked. **The relay only forwards encrypted bytes and can never see your screen or input.**

## Security Model

- **End-to-end encryption (E2EE)**: Video, audio, keyboard/mouse input, and clipboard payloads are encrypted directly between host and controller.
- **TLS 1.3 + certificate pinning**: Prevents MITM interception; control codes are protected against brute-force guessing.
- **Control code + local pairing code**: First-time connections require the host's local 6-digit pairing code (never sent through the relay; locks after repeated failures). Hosts always see active controllers and can disconnect or rotate codes in one click. See [Security](docs/security.md).

## Building from Source

Requires Rust, Node.js 20+, and CMake (per-platform prerequisites in [Building](docs/building.md#requirements)):

```bash
cd client
npm ci
# Optional: bake in a default relay server & certificate fingerprint
# export AIRHAND_SERVER=relay.example.com:4433
# export AIRHAND_SERVER_FP=<SHA-256 fingerprint>
npm run tauri build
```

## Documentation

| Document | Contents |
| --- | --- |
| [Usage](docs/usage.md) | Host modes, Windows service, `config.toml`, uninstalling, console & quality |
| [Deployment](docs/deploy.md) | Relay server configuration, web console Docker setup & reverse proxies |
| [Android](docs/android.md) | Phone/tablet control, host sharing, gestures & Android TV |
| [iOS](docs/ios.md) | iPhone / iPad control, screen broadcast & building IPA |
| [Building](docs/building.md) | Per-platform dependencies, installers, signing & Android APK |
| [How it works](docs/architecture.md) | Code layout, video/audio pipelines, A/V sync & Windows service |
| [Security](docs/security.md) | Encryption, certificate pinning, brute-force protection & resume tokens |
| [Known limitations](docs/limitations.md) | Per-platform caveats |
| [Development](docs/development.md) | Tests, debugging tools, protocol versions & i18n conventions |

## Repository Layout

| Directory | Contents |
| --- | --- |
| `crates/` | Wire protocol (`airhand-proto`), QUIC & direct transport (`airhand-link`), shared mobile core (`airhand-mobile`) |
| `client/` | Desktop client (Tauri Rust backend + React/TypeScript UI shared with the web console) |
| `server/` | Lightweight QUIC relay server (`airhand-server`) |
| `auth-server/` | Invite-only account, email OTP & QR authentication service |
| `web/` | Dockerized browser web console |
| `android/` · `ios/` | Native mobile apps (Kotlin Jetpack Compose / SwiftUI + UIKit) |

## Contributors & License

Thanks to everyone contributing to AirHand:

- [@sqlpxc](https://github.com/sqlpxc) — Upstream AirHand author
- [@learning-kai](https://github.com/learning-kai) — P2P edition maintainer
- [@ULing19](https://github.com/ULing19) — Android tablet touchpad & hardware keyboard routing, AV1 stability, native adaptive resolution, Windows lock-screen unlock & security hardening

See the full [Contributors](https://github.com/learning-kai/airhand/graphs/contributors) list on GitHub. Licensed under the [MIT License](LICENSE).
