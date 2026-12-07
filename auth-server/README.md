# AirHand 自建邮箱账密认证与云同步服务（零依赖）

单文件 Python 3 标准库实现（SQLite + scrypt 密码哈希 + 邮箱 6 位验证码 + 跨端扫码登录 + 多设备踢人 + 每用户独立单文件 WebDAV 云同步），无需短信接口、无需滑块验证码、无需外部数据库。

## 快速启动

### 方式一：直接运行（推荐，Linux / macOS / Windows 通用）

```bash
cp .env.example .env
# 编辑 .env 填入 SMTP 或 RESEND_API_KEY（不填时验证码打印在终端日志方便本地联调）
export $(grep -v '^#' .env | xargs)
python3 server.py
```

### 方式二：Docker 运行

```bash
docker build -t airhand-auth ./auth-server
docker run -d --name airhand-auth \
  -p 8787:8787 \
  -v airhand_auth_data:/data \
  --env-file ./auth-server/.env \
  --restart unless-stopped \
  airhand-auth
```

建议前面挂 Caddy / Nginx 反代成 HTTPS（例如 `https://auth.yourdomain.com`），然后在构建客户端时注入环境变量 `AIRHAND_AUTH_URL=https://auth.yourdomain.com`（不注入时客户端默认完全跳过登录）。

## 网页管理后台（`/admin`）

在 `.env` 中设置 `ADMIN_TOKEN=你的管理密钥` 并重启服务，浏览器打开 `http://你的服务器:8787/admin` 即可在线查看注册用户、一键禁用/踢下线/删除账号、切换「开放注册 / 仅白名单」以及批量增删白名单邮箱（零前端构建、离线可用）。

## 接入 `airhand-server` 实时遥测（拓扑与流量监控）

管理控制台 `/admin` 的「网络拓扑与流量」「UDP 中继计费与流量统计」「审计与中继日志」默认展示 **100% 真实遥测数据**。在 `airhand-server` 环境变量中配置以下两项即可启用 2 秒级实时推送：

```bash
# airhand-server 环境变量
AIRHAND_TELEMETRY_URL=http://127.0.0.1:8787/v1/telemetry/report
AIRHAND_TELEMETRY_TOKEN=<与 auth-server 的 TELEMETRY_TOKEN 一致，同机回环可留空>
```
