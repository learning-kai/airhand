<p align="center">
  <img src="assets/icon.svg" width="108" height="108" alt="AirHand">
</p>

<h1 align="center">AirHand</h1>

<p align="center">
  <b>零配置局域网直连 · 最高 120 fps GPU 硬编硬解 · 端到端加密的下一代远程桌面</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Protocol-QUIC%20%2B%20BBR-FF6B35?style=flat-square" alt="QUIC + BBR">
  <img src="https://img.shields.io/badge/Codec-AV1%20%7C%20HEVC%20%7C%20H.264-FF9C30?style=flat-square" alt="AV1 HEVC H264">
  <img src="https://img.shields.io/badge/LAN-Auto%20Discover%20%26%20Direct-10B981?style=flat-square" alt="LAN Direct">
  <img src="https://img.shields.io/badge/Security-E2EE%20%2B%20TLS%201.3-3B82F6?style=flat-square" alt="E2EE">
  <img src="https://img.shields.io/badge/License-MIT-64748B?style=flat-square" alt="MIT License">
</p>

<p align="center">
  <a href="README.md">English</a> · <b>简体中文</b> · <a href="#10-秒快速开始">快速开始</a> · <a href="#为什么选择-airhand">核心特性</a> · <a href="#完整文档">文档</a>
</p>

---

**AirHand** 是一款专为**极致低延迟**与**小白开箱即用**打造的跨平台远程桌面。同一个程序既是**被控端**也是**控制端**——在同一局域网下，无需搭建服务器、无需配置 Tailscale，打开即自动发现附近设备并 1 跳直连；跨外网时，只需一条 Docker 命令自建轻量中转，自动 P2P 打洞直连，全程端到端加密。

> [!NOTE]
> **当前开发版本 `0.4.1`（协议 v10）**：中转服务器、客户端与网页控制台需使用同一 v10 源码构建，不可混用旧版。[查看协议版本说明](docs/development.zh-CN.md#协议版本)

## 为什么选择 AirHand

### 1. 小白开箱即用，告别折腾
- **局域网零配置自动直连**：打开桌面端自动扫描同 Wi-Fi / 局域网内的 AirHand 主机（450ms 快速发现），点一下卡片即可直连；已保存设备在中转离线时也能直接走局域网直连，不依赖公网服务器或额外组网工具。
- **一键复制邀请 + 万能粘贴直连**：点击「一键复制邀请」即可生成 `控制码 / 配对码` 或局域网直连口令；对方直接把整段聊天内容粘贴进快捷框，自动识别 6 位控制码、配对码、局域网 IP 或 `airhand://` 链接，一步直达。
- **6 位配对码自动提交 & 合理默认值**：输满 6 位配对码立即自动连接；默认开启 **60 fps / 8 Mbps 流畅自适应画质**，默认**退出不锁屏**（公共电脑可随时在设置中开启锁屏）。
- **设置中心全局秒搜 + 一键场景预设**：顶部搜索栏支持中文口语检索（「锁屏」「卡顿」「60fps」「开机」「AWDL」）并支持在搜索结果里**原地开关**；内置「个人局域网极速 / 公司公共高安全 / 笔记本省电」三套一键场景配置与安全恢复默认。

### 2. 为跟手而生的低延迟内核
- **全链路 GPU 硬件编解码**：被控端优先 NVENC / Quick Sync / AMF / VideoToolbox / MediaCodec 低延迟无 B 帧编码（RTX 显卡 4K 屏输出 1080p 硬件 AV1 实测约 7 ms/帧）；控制端优先 WebCodecs / MediaCodec 硬解，极短解码队列防止延迟累积。
- **QUIC + BBR 局域网深度调优**：每帧独占一条 QUIC 流，丢包只影响单帧而不阻塞整条画面；配合局域网 5ms 初始 RTT、1ms ACK 延迟、250Hz 鼠标合并与 4ms 确认节奏，鼠标指针本地绘制，操作跟手无粘滞。
- **不堆积、不卡死**：网络波动时主动跳到最新帧并通过参考帧失效（Windows H.264 / NVIDIA AV1）快速恢复；静止画面近零带宽占用。

### 3. 全能日常与运维工具箱
- **多标签控制台 + 拖拽传文件**：像浏览器一样同时控制多台设备，支持多屏总览；直接将文件拖进远控画面即可高速直传到对方桌面，内置远端文件管理器、远端终端与 `Ctrl+K` 快捷命令面板。
- **系统级特性**：Windows 系统服务模式支持控制锁屏、登录界面与 UAC；支持无显示器 / 关屏虚拟显示器；macOS 一键暂停 AWDL 解决 Wi-Fi 周期性掉帧；Windows / macOS 一键防窥黑屏；支持双向剪贴板（文字/文件）、系统音频同步与麦克风反向转发。

## 10 秒快速开始

### 场景 A：同一局域网使用（无需服务器，0 配置）

1. 在两台电脑上从 [GitHub Releases](https://github.com/learning-kai/airhand/releases) 下载并安装 AirHand。
2. 首次打开点击 **「跳过服务器，直接局域网直连」**。
3. 在首页自动发现的局域网主机卡片上点击 **「局域网直连」**，首次连接输入对方界面上的 6 位配对码（输满自动提交），即刻进入 60 fps 低延迟远控。

### 场景 B：跨外网 / 多设备使用（1 条命令自建中转）

准备一台两端都能访问的服务器（装好 Docker 并放行 **UDP 4433**）：

```bash
git clone https://github.com/learning-kai/airhand.git
cd airhand
docker compose up -d

# 生成一键导入配置码（airhand://server?...）与二维码
docker compose exec airhand airhand-server invite relay.example.com:4433 "我的节点"
```

将生成的 `airhand://server?...` 配置码粘贴到桌面端引导页（或用手机扫码导入）即可接入。服务器证书与控制码数据库保存在 `data/` 目录中，**升级时请保留该目录**。

> [!TIP]
> **不想安装客户端？** 也可以用 Docker 启动网页控制台，在浏览器里直接控屏：
> ```bash
> cd web
> AIRHAND_SERVER=relay.example.com:4433 AIRHAND_SERVER_FP=<证书指纹> docker compose up -d
> ```
> 详见[部署指南 → 网页控制台](docs/deploy.zh-CN.md#网页控制台docker)。

## 平台支持矩阵

| 平台 | 被控端 | 控制端 | 说明 |
| --- | :---: | :---: | --- |
| **Windows 10 / 11** | ✅ | ✅ | 为所有用户安装时以系统服务运行，支持控制锁屏与 UAC |
| **macOS 13+** | ✅ | ✅ | 首次需授予「屏幕与系统录音」及「辅助功能」权限；支持一键暂停 AWDL |
| **Linux** | ✅ | ✅ | 被控端支持 X11 桌面（软件编码）；控制端完整支持 |
| **Android 7+ 手机 / 平板** | ✅ | ✅ | 开启无障碍服务后支持远程操控；支持触控板、外接键鼠与 TV 遥控器观看 |
| **iOS / iPadOS 17+** | 仅观看 | ✅ | 控制端支持触控、键盘、iPad 指针锁定；共享本机走系统屏幕广播 |
| **浏览器（网页控制台）** | — | ✅ | Chrome / Edge、Safari 16.4+、Firefox 130+ |

各平台细节与已知限制见[已知限制](docs/limitations.zh-CN.md)。

## 连接架构

```mermaid
flowchart LR
    ctrl["控制端<br/>Windows / macOS / Linux / Android / iOS / Web"]
    host["被控端<br/>Windows / macOS / Linux / Android / iOS"]
    relay["轻量中转服务器<br/>airhand-server (UDP 4433)"]

    ctrl <==>|"1. 同局域网自动发现 · 1 跳 QUIC 直连 (UDP 4434)"| host
    ctrl <-->|"2. 跨网信令 / 打洞失败回退 (TLS 1.3 + E2EE)"| relay
    relay <-->|"QUIC · 仅转发密文字节"| host
```

- **同局域网**：直接 UDP 广播发现并建立 1 跳 QUIC 加密直连，不经过任何第三方服务器。
- **跨外网**：通过自建 `airhand-server` 完成控制码登记与 NAT 打洞；打洞成功立即切直连，失败则无缝走中转。**中转服务器全程只转发密文字节，无法看到画面、音频或键鼠输入。**

## 安全模型

- **端到端加密（E2EE）**：画面、声音、键鼠输入与剪贴板仅在控制端与被控端之间加解密，中转节点不可窥探、不可篡改。
- **TLS 1.3 + 证书指纹固定**：杜绝中间人劫持，控制码具备防暴力猜解保护。
- **控制码 + 本地配对码双重验证**：首次连接需输入被控端本地显示的 6 位配对码（不经服务器中转，连续输错自动锁定）；被控端随时可见当前连接者，一键踢出或更换配对码。详见[安全架构说明](docs/security.zh-CN.md)。

## 从源码构建

需安装 Rust、Node.js 20+ 与 CMake（完整平台依赖见[构建文档](docs/building.zh-CN.md#依赖)）：

```bash
cd client
npm ci
# 可选：内置默认中转服务器与指纹（不填则打包为通用免编译版，启动后通过配置码导入）
# export AIRHAND_SERVER=relay.example.com:4433
# export AIRHAND_SERVER_FP=<SHA-256 指纹>
npm run tauri build
```

## 完整文档

| 文档 | 内容 |
| --- | --- |
| [使用指南](docs/usage.zh-CN.md) | 被控端、Windows 服务、配置文件、卸载、控制台与画质说明 |
| [部署指南](docs/deploy.zh-CN.md) | 中转服务器、网页控制台 Docker 部署与反向代理 |
| [Android 指南](docs/android.zh-CN.md) | 手机/平板控屏、被控共享、手势与 TV 模式 |
| [iOS 指南](docs/ios.zh-CN.md) | iPhone / iPad 控屏、屏幕广播与 IPA 构建 |
| [构建指南](docs/building.zh-CN.md) | 全平台依赖、安装包打包、签名与 Android APK |
| [工作原理](docs/architecture.zh-CN.md) | 代码目录、音视频管线、音画同步与 Windows 服务机制 |
| [安全说明](docs/security.zh-CN.md) | 加密体系、证书固定、防爆破与重连凭证 |
| [已知限制](docs/limitations.zh-CN.md) | 各平台已知兼容性说明 |
| [开发约定](docs/development.zh-CN.md) | 单元测试、调试工具、协议版本与多语言规范 |

## 仓库结构

| 目录 | 说明 |
| --- | --- |
| `crates/` | 通信协议（`airhand-proto`）、QUIC/直连传输核心（`airhand-link`）、移动端共享核心（`airhand-mobile`） |
| `client/` | 桌面客户端（Tauri Rust 后端 + React/TypeScript 前端，同时复用为网页控制台界面） |
| `server/` | 轻量级 QUIC 中转服务器（`airhand-server`） |
| `auth-server/` | 私有部署受邀账号与扫码/邮箱认证服务 |
| `web/` | 浏览器网页控制台 Docker 服务 |
| `android/` · `ios/` | 原生移动端应用（Kotlin Jetpack Compose / SwiftUI + UIKit） |

## 贡献者与许可证

感谢所有为 AirHand 做出贡献的开发者：

- [@sqlpxc](https://github.com/sqlpxc) — AirHand 上游原作者
- [@learning-kai](https://github.com/learning-kai) — P2P 版维护者
- [@ULing19](https://github.com/ULing19) — Android 平板触控板与外接键鼠适配、AV1 稳定性修复、物理屏原生自适应分辨率、Windows 锁屏远程解锁与安全防爆破加固

完整列表见 [GitHub Contributors](https://github.com/learning-kai/airhand/graphs/contributors)。本项目基于 [MIT](LICENSE) 协议开源。
