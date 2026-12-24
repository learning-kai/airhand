// 远端终端智能命令 / 子命令 / 选项参数 / 管道链 / 历史 / 远端真实文件目录补全引擎
// 参照 Fish / zsh-autosuggestions（行内幽灵预测）+ Fig / Inshellisense（结构化命令与选项规格 + 模糊子序列匹配）。

export type TermSuggestKind = "history" | "dir" | "file" | "subcmd" | "flag" | "cmd";

export interface TermSuggestion {
  label: string;
  insertText: string;
  cursorPos?: number;
  kind: TermSuggestKind;
  hint: string;
}

export interface RemotePathQuery {
  dirPath: string;
  prefix: string;
  commandHead: string;
  sep: string;
  dirsOnly: boolean;
  rawDirPrefix: string;
}

export interface RemoteDirEntry {
  name: string;
  isDir: boolean;
}

interface CmdSpec {
  cmd: string;
  hint: string;
  cursorOffsetFromEnd?: number;
  winOnly?: boolean;
  unixOnly?: boolean;
}

const COMMON_COMMANDS: CmdSpec[] = [
  // Git
  { cmd: "git status", hint: "查看变更" },
  { cmd: "git pull", hint: "拉取代码" },
  { cmd: "git push", hint: "推送分支" },
  { cmd: "git diff", hint: "查看差异" },
  { cmd: "git add -A", hint: "暂存全部" },
  { cmd: 'git commit -m ""', hint: "提交代码", cursorOffsetFromEnd: 1 },
  { cmd: "git log --oneline -n 15", hint: "最近提交" },
  { cmd: "git branch -a", hint: "全部分支" },
  { cmd: "git checkout ", hint: "切换分支" },
  { cmd: "git stash", hint: "暂存工作区" },
  { cmd: "git stash pop", hint: "恢复暂存" },
  { cmd: "git fetch --all", hint: "抓取远端" },
  // 目录与文件
  { cmd: "cd ", hint: "切换目录" },
  { cmd: "cd ..", hint: "上级目录" },
  { cmd: "ls -la", hint: "详细列表", unixOnly: true },
  { cmd: "dir", hint: "列出目录", winOnly: true },
  { cmd: "ls", hint: "列出文件" },
  { cmd: "pwd", hint: "当前路径" },
  { cmd: "mkdir ", hint: "新建目录" },
  { cmd: "cat ", hint: "查看文件" },
  { cmd: "type ", hint: "查看文件", winOnly: true },
  { cmd: "rm -rf ", hint: "递归删除", unixOnly: true },
  { cmd: "cp -r ", hint: "复制文件", unixOnly: true },
  { cmd: "mv ", hint: "移动/重命名", unixOnly: true },
  { cmd: "Get-ChildItem ", hint: "列举目录", winOnly: true },
  { cmd: "Get-Content ", hint: "读取文件", winOnly: true },
  { cmd: "Select-String ", hint: "正则搜索", winOnly: true },
  { cmd: "rg ", hint: "快速搜索" },
  { cmd: "grep -rn ", hint: "内容搜索", unixOnly: true },
  { cmd: "explorer .", hint: "打开资源管理器", winOnly: true },
  { cmd: "cls", hint: "清屏", winOnly: true },
  { cmd: "clear", hint: "清屏", unixOnly: true },
  // Node / Frontend
  { cmd: "npm run dev", hint: "开发服务" },
  { cmd: "npm run build", hint: "构建项目" },
  { cmd: "npm test", hint: "运行测试" },
  { cmd: "npm install ", hint: "安装依赖" },
  { cmd: "pnpm dev", hint: "开发服务" },
  { cmd: "pnpm build", hint: "构建项目" },
  { cmd: "pnpm install ", hint: "安装依赖" },
  { cmd: "node -v", hint: "Node 版本" },
  // Python
  { cmd: "python ", hint: "运行脚本" },
  { cmd: "python -m venv .venv", hint: "创建虚拟环境" },
  { cmd: "pip install ", hint: "安装包" },
  { cmd: "pip list", hint: "已安装包" },
  { cmd: "pytest", hint: "Python 测试" },
  { cmd: "uv run ", hint: "uv 运行" },
  // Rust / Go / Java
  { cmd: "cargo check", hint: "快速检查" },
  { cmd: "cargo test", hint: "运行测试" },
  { cmd: "cargo build --release", hint: "发布构建" },
  { cmd: "cargo run", hint: "编译运行" },
  { cmd: "cargo clippy", hint: "代码检查" },
  { cmd: "go test ./...", hint: "Go 测试" },
  { cmd: "go build", hint: "Go 构建" },
  { cmd: "java -version", hint: "Java 版本" },
  // Docker / DevOps
  { cmd: "docker ps -a", hint: "全部容器" },
  { cmd: "docker images", hint: "镜像列表" },
  { cmd: "docker logs -f ", hint: "实时日志" },
  { cmd: "docker compose up -d", hint: "后台启动" },
  { cmd: "docker compose down", hint: "停止编排" },
  { cmd: "docker exec -it ", hint: "进入容器" },
  { cmd: "kubectl get pods", hint: "查看 Pod" },
  { cmd: "ssh ", hint: "SSH 连接" },
  // 系统与网络
  { cmd: "ipconfig /all", hint: "网络配置", winOnly: true },
  { cmd: "netstat -ano", hint: "端口占用", winOnly: true },
  { cmd: "tasklist", hint: "进程列表", winOnly: true },
  { cmd: "taskkill /F /PID ", hint: "结束进程", winOnly: true },
  { cmd: "Get-Process", hint: "进程列表", winOnly: true },
  { cmd: "Stop-Process -Id ", hint: "结束进程", winOnly: true },
  { cmd: "Test-NetConnection ", hint: "测试端口", winOnly: true },
  { cmd: "ip a", hint: "网卡地址", unixOnly: true },
  { cmd: "ss -tulpn", hint: "监听端口", unixOnly: true },
  { cmd: "ps aux | grep ", hint: "查找进程", unixOnly: true },
  { cmd: "df -h", hint: "磁盘空间", unixOnly: true },
  { cmd: "free -h", hint: "内存占用", unixOnly: true },
  { cmd: "systemctl status ", hint: "服务状态", unixOnly: true },
  { cmd: "systemctl restart ", hint: "重启服务", unixOnly: true },
  { cmd: "journalctl -u  -f", hint: "实时服务日志", cursorOffsetFromEnd: 3, unixOnly: true },
  { cmd: "journalctl -xe --no-pager", hint: "最近系统错误", unixOnly: true },
  { cmd: "tmux ls", hint: "Tmux 会话", unixOnly: true },
  { cmd: "tmux attach -t ", hint: "恢复 Tmux", unixOnly: true },
  { cmd: "tmux new -s ", hint: "新建 Tmux", unixOnly: true },
  { cmd: "tailscale status", hint: "Tailscale 节点" },
  { cmd: "tailscale ip -4", hint: "Tailscale IP" },
  { cmd: "nginx -t", hint: "校验 Nginx 配置", unixOnly: true },
  { cmd: "nginx -s reload", hint: "重载 Nginx", unixOnly: true },
  { cmd: "apt update && apt upgrade -y", hint: "更新软件包", unixOnly: true },
  { cmd: "ufw status verbose", hint: "防火墙状态", unixOnly: true },
  { cmd: "tar -xzvf ", hint: "解压 tar.gz", unixOnly: true },
  { cmd: "tar -czvf ", hint: "打包 tar.gz", unixOnly: true },
  { cmd: "rsync -avz --progress ", hint: "增量同步", unixOnly: true },
  { cmd: "du -sh * | sort -hr | head -n 20", hint: "目录体积排行", unixOnly: true },
  { cmd: "htop", hint: "实时资源监控", unixOnly: true },
  { cmd: "btop", hint: "高级资源监控", unixOnly: true },
  { cmd: "tail -f ", hint: "追踪日志", unixOnly: true },
  { cmd: "ping ", hint: "网络连通" },
  { cmd: "curl -I ", hint: "请求头测试" },
  { cmd: "nvidia-smi", hint: "GPU 状态" },
  { cmd: "whoami", hint: "当前用户" },
  { cmd: "hostname", hint: "主机名" },
  // GitHub / AI CLI
  { cmd: "gh run list", hint: "CI 构筑列表" },
  { cmd: "gh pr list", hint: "PR 列表" },
  { cmd: "gh status", hint: "GitHub 状态" },
  { cmd: "claude", hint: "Claude CLI" },
  { cmd: "codex", hint: "Codex CLI" },
  { cmd: "exit", hint: "退出终端" },
];

const SUBCOMMANDS: Record<string, CmdSpec[]> = {
  git: [
    { cmd: "status", hint: "工作区状态" },
    { cmd: "pull", hint: "拉取更新" },
    { cmd: "push", hint: "推送提交" },
    { cmd: "diff", hint: "查看改动" },
    { cmd: "add -A", hint: "全部暂存" },
    { cmd: 'commit -m ""', hint: "提交说明", cursorOffsetFromEnd: 1 },
    { cmd: "log --oneline -n 15", hint: "精简日志" },
    { cmd: "branch -a", hint: "查看分支" },
    { cmd: "checkout ", hint: "切换分支" },
    { cmd: "switch ", hint: "切换分支" },
    { cmd: "stash", hint: "暂存修改" },
    { cmd: "stash pop", hint: "弹出暂存" },
    { cmd: "fetch --all", hint: "拉取远端" },
    { cmd: "reset --hard HEAD", hint: "重置修改" },
  ],
  docker: [
    { cmd: "ps -a", hint: "全部容器" },
    { cmd: "ps", hint: "运行中容器" },
    { cmd: "logs -f ", hint: "跟踪日志" },
    { cmd: "compose up -d", hint: "后台启动" },
    { cmd: "compose down", hint: "停止移除" },
    { cmd: "compose logs -f", hint: "编排日志" },
    { cmd: "images", hint: "镜像列表" },
    { cmd: "exec -it ", hint: "交互进入" },
    { cmd: "restart ", hint: "重启容器" },
    { cmd: "stats", hint: "资源监控" },
  ],
  npm: [
    { cmd: "run dev", hint: "开发启动" },
    { cmd: "run build", hint: "生产构建" },
    { cmd: "test", hint: "运行测试" },
    { cmd: "install ", hint: "安装依赖" },
    { cmd: "ci", hint: "纯净安装" },
    { cmd: "run lint", hint: "代码校验" },
  ],
  pnpm: [
    { cmd: "dev", hint: "开发启动" },
    { cmd: "build", hint: "生产构建" },
    { cmd: "test", hint: "运行测试" },
    { cmd: "install ", hint: "安装依赖" },
    { cmd: "add ", hint: "添加包" },
  ],
  cargo: [
    { cmd: "check", hint: "语法检查" },
    { cmd: "test", hint: "单元测试" },
    { cmd: "build --release", hint: "发布编译" },
    { cmd: "run", hint: "编译运行" },
    { cmd: "clippy", hint: "Lint 检查" },
    { cmd: "fmt", hint: "格式化" },
  ],
  python: [
    { cmd: "-m venv .venv", hint: "虚拟环境" },
    { cmd: "-m pip install ", hint: "安装包" },
    { cmd: "-m http.server 8000", hint: "静态服务" },
    { cmd: "--version", hint: "查看版本" },
  ],
  pip: [
    { cmd: "install ", hint: "安装包" },
    { cmd: "install -r requirements.txt", hint: "按清单安装" },
    { cmd: "list", hint: "已装列表" },
    { cmd: "freeze", hint: "导出依赖" },
    { cmd: "uninstall ", hint: "卸载包" },
  ],
  gh: [
    { cmd: "run list", hint: "Action 列表" },
    { cmd: "run watch", hint: "监听构筑" },
    { cmd: "pr list", hint: "PR 列表" },
    { cmd: "pr create", hint: "新建 PR" },
    { cmd: "release list", hint: "发布列表" },
    { cmd: "status", hint: "个人状态" },
  ],
  go: [
    { cmd: "test ./...", hint: "全部测试" },
    { cmd: "build", hint: "编译" },
    { cmd: "run .", hint: "运行当前包" },
    { cmd: "mod tidy", hint: "整理依赖" },
  ],
  netstat: [
    { cmd: "-ano", hint: "含 PID", winOnly: true },
    { cmd: "-anob", hint: "含程序名", winOnly: true },
  ],
  taskkill: [
    { cmd: "/F /PID ", hint: "按 PID 强杀", winOnly: true },
    { cmd: "/F /IM ", hint: "按进程名强杀", winOnly: true },
  ],
  curl: [
    { cmd: "-I ", hint: "仅响应头" },
    { cmd: "-sSL ", hint: "静默跟随" },
    { cmd: "-X POST ", hint: "POST 请求" },
  ],
  ping: [
    { cmd: "-t ", hint: "持续 Ping", winOnly: true },
    { cmd: "-n 4 ", hint: "发送 4 次", winOnly: true },
    { cmd: "-c 4 ", hint: "发送 4 次", unixOnly: true },
  ],
  systemctl: [
    { cmd: "status ", hint: "服务状态", unixOnly: true },
    { cmd: "restart ", hint: "重启服务", unixOnly: true },
    { cmd: "start ", hint: "启动服务", unixOnly: true },
    { cmd: "stop ", hint: "停止服务", unixOnly: true },
    { cmd: "reload ", hint: "热重载配置", unixOnly: true },
    { cmd: "enable --now ", hint: "开机自启并启动", unixOnly: true },
    { cmd: "disable --now ", hint: "取消自启并停止", unixOnly: true },
    { cmd: "daemon-reload", hint: "重载 unit 定义", unixOnly: true },
    { cmd: "list-units --type=service --state=running", hint: "运行中服务", unixOnly: true },
    { cmd: "list-units --failed", hint: "失败服务", unixOnly: true },
  ],
  journalctl: [
    { cmd: "-f", hint: "实时滚动日志", unixOnly: true },
    { cmd: "-u ", hint: "按服务过滤", unixOnly: true },
    { cmd: "-xe --no-pager", hint: "查看最近报错", unixOnly: true },
    { cmd: "-n 100 --no-pager", hint: "最近 100 行", unixOnly: true },
    { cmd: '--since "1 hour ago"', hint: "近 1 小时日志", unixOnly: true },
  ],
  tmux: [
    { cmd: "ls", hint: "列出会话", unixOnly: true },
    { cmd: "new -s ", hint: "新建命名会话", unixOnly: true },
    { cmd: "attach -t ", hint: "接入已有会话", unixOnly: true },
    { cmd: "kill-session -t ", hint: "销毁会话", unixOnly: true },
  ],
  tailscale: [
    { cmd: "status", hint: "查看组网节点" },
    { cmd: "ip -4", hint: "本机 Tailscale IP" },
    { cmd: "ping ", hint: "测试 P2P/DERP 路径" },
    { cmd: "up --ssh", hint: "开启 Tailscale SSH" },
    { cmd: "netcheck", hint: "NAT 与 DERP 探测" },
  ],
  kubectl: [
    { cmd: "get pods -A", hint: "所有命名空间 Pod" },
    { cmd: "get nodes -o wide", hint: "节点详情" },
    { cmd: "get svc", hint: "服务列表" },
    { cmd: "logs -f ", hint: "实时容器日志" },
    { cmd: "describe pod ", hint: "Pod 诊断" },
    { cmd: "exec -it ", hint: "进入 Pod 容器" },
    { cmd: "apply -f ", hint: "应用 YAML" },
  ],
  apt: [
    { cmd: "update", hint: "刷新软件源", unixOnly: true },
    { cmd: "upgrade -y", hint: "升级已安装包", unixOnly: true },
    { cmd: "install -y ", hint: "安装软件", unixOnly: true },
    { cmd: "remove ", hint: "卸载软件", unixOnly: true },
    { cmd: "search ", hint: "搜索包", unixOnly: true },
    { cmd: "autoremove -y", hint: "清理无用依赖", unixOnly: true },
  ],
  nginx: [
    { cmd: "-t", hint: "测试配置语法", unixOnly: true },
    { cmd: "-s reload", hint: "平滑重载", unixOnly: true },
    { cmd: "-T", hint: "输出完整配置", unixOnly: true },
  ],
  ufw: [
    { cmd: "status verbose", hint: "防火墙规则", unixOnly: true },
    { cmd: "allow 22/tcp", hint: "放行 SSH", unixOnly: true },
    { cmd: "allow ", hint: "放行端口", unixOnly: true },
    { cmd: "delete allow ", hint: "删除规则", unixOnly: true },
  ],
  tar: [
    { cmd: "-xzvf ", hint: "解压 .tar.gz", unixOnly: true },
    { cmd: "-czvf ", hint: "压缩 .tar.gz", unixOnly: true },
    { cmd: "-xvf ", hint: "解压 .tar", unixOnly: true },
    { cmd: "-tf ", hint: "预览归档内容", unixOnly: true },
  ],
  rsync: [
    { cmd: "-avz --progress ", hint: "压缩增量同步", unixOnly: true },
    { cmd: "-avz --delete ", hint: "镜像同步（含删除）", unixOnly: true },
  ],
  ssh: [
    { cmd: "-p 22 ", hint: "指定端口" },
    { cmd: "-i ~/.ssh/id_ed25519 ", hint: "指定私钥" },
    { cmd: "-L 8080:127.0.0.1:80 ", hint: "本地端口转发" },
    { cmd: "-J ", hint: "经跳板机连接" },
  ],
  pm2: [
    { cmd: "ls", hint: "进程列表" },
    { cmd: "logs --lines 100", hint: "查看日志" },
    { cmd: "restart all", hint: "全部重启" },
    { cmd: "monit", hint: "实时监控" },
  ],
};

/** Fig 风格命令选项规格：输入 `-` / `--` 时自动推荐尚未输入过的参数及中文说明 */
const COMMAND_FLAGS: Record<string, CmdSpec[]> = {
  git: [
    { cmd: "--oneline", hint: "单行摘要" },
    { cmd: "--all", hint: "全部分支/标签" },
    { cmd: "--force-with-lease", hint: "安全强推" },
    { cmd: "--amend", hint: "修正上次提交" },
    { cmd: "--no-ff", hint: "保留合并提交" },
    { cmd: "--cached", hint: "仅看暂存区" },
    { cmd: "--stat", hint: "显示变更统计" },
  ],
  docker: [
    { cmd: "-a", hint: "包含已停止" },
    { cmd: "-f", hint: "持续跟踪" },
    { cmd: "-d", hint: "后台运行" },
    { cmd: "-it", hint: "交互式终端" },
    { cmd: "--tail 100", hint: "最近 100 行" },
    { cmd: "--rm", hint: "退出自动清理" },
    { cmd: "--no-cache", hint: "跳过构建缓存" },
  ],
  journalctl: [
    { cmd: "-f", hint: "实时跟踪" },
    { cmd: "-u ", hint: "指定服务" },
    { cmd: "-n 100", hint: "最近 100 行" },
    { cmd: "-xe", hint: "详细错误尾部" },
    { cmd: "--no-pager", hint: "直接输出不分页" },
    { cmd: '--since "30 min ago"', hint: "时间范围" },
  ],
  curl: [
    { cmd: "-sSL", hint: "静默并跟随跳转" },
    { cmd: "-I", hint: "仅响应头" },
    { cmd: "-v", hint: "详细调试输出" },
    { cmd: "-X POST", hint: "指定请求方法" },
    { cmd: '-H "Content-Type: application/json"', hint: "添加请求头" },
    { cmd: "-k", hint: "忽略 TLS 校验" },
    { cmd: "-o ", hint: "保存到文件" },
  ],
  grep: [
    { cmd: "-rn", hint: "递归并显行号" },
    { cmd: "-i", hint: "忽略大小写" },
    { cmd: "-E", hint: "扩展正则" },
    { cmd: "-C 3", hint: "前后 3 行上下文" },
    { cmd: "--color=auto", hint: "高亮匹配" },
  ],
  rg: [
    { cmd: "-i", hint: "忽略大小写" },
    { cmd: "-n", hint: "显示行号" },
    { cmd: "-g ", hint: "文件名通配过滤" },
    { cmd: "-C 3", hint: "上下文行数" },
    { cmd: "--hidden", hint: "含隐藏文件" },
  ],
  ls: [
    { cmd: "-la", hint: "全部文件详情" },
    { cmd: "-lh", hint: "易读大小" },
    { cmd: "-lt", hint: "按时间倒序" },
    { cmd: "-lS", hint: "按大小倒序" },
  ],
  ss: [
    { cmd: "-tulpn", hint: "TCP/UDP 监听与进程" },
    { cmd: "-s", hint: "Socket 汇总统计" },
  ],
  cargo: [
    { cmd: "--release", hint: "发布优化构建" },
    { cmd: "--offline", hint: "离线模式" },
    { cmd: "--nocapture", hint: "显示测试打印" },
    { cmd: "-p ", hint: "指定子包" },
  ],
};

/** 模糊子序列匹配打分（参考 fzf/Fig：前缀最高，词首/连续次之，非子序列返回 -1） */
function fuzzyScore(query: string, target: string): number {
  const q = query.toLowerCase();
  const t = target.toLowerCase();
  if (!q) return 10;
  if (t.startsWith(q)) return 1000 - (t.length - q.length);
  const subIdx = t.indexOf(q);
  if (subIdx >= 0) return 600 - subIdx * 4 - (t.length - q.length);
  let qi = 0;
  let score = 200;
  let prev = -2;
  for (let ti = 0; ti < t.length && qi < q.length; ti++) {
    if (t[ti] === q[qi]) {
      if (ti === prev + 1) score += 18;
      if (ti === 0 || t[ti - 1] === " " || t[ti - 1] === "-" || t[ti - 1] === "/") score += 24;
      prev = ti;
      qi++;
    }
  }
  return qi === q.length ? score - (t.length - q.length) : -1;
}

/** 切分管道/串联命令（`|`, `&&`, `||`, `;`），只对当前正在输入的那一段做补全 */
function splitActiveSegment(input: string): { chainPrefix: string; active: string } {
  const m = /^(.*(?:\|\||&&|[|;])\s*)(.*)$/.exec(input);
  if (!m) return { chainPrefix: "", active: input };
  return { chainPrefix: m[1], active: m[2] };
}

/**
 * Fish / zsh-autosuggestions 风格行内幽灵补全文本：
 * 返回紧跟在当前输入末尾的预测后缀（仅当首条最佳建议严格以当前输入为前缀时返回）。
 */
export function computeInlineGhost(input: string, suggestions: TermSuggestion[]): string {
  if (!input || suggestions.length === 0) return "";
  const low = input.toLowerCase();
  for (const s of suggestions) {
    if (s.insertText.length > input.length && s.insertText.toLowerCase().startsWith(low)) {
      return s.insertText.slice(input.length);
    }
  }
  return "";
}

const PATH_TAKING_COMMANDS = new Set([
  "cd", "ls", "dir", "cat", "type", "more", "less", "head", "tail", "rm", "del", "rmdir",
  "cp", "copy", "mv", "move", "mkdir", "md", "touch", "code", "notepad", "explorer",
  "python", "python3", "py", "node", "bash", "sh", "pwsh", "powershell", "start",
  "get-childitem", "get-content", "set-location", "remove-item", "copy-item", "chmod", "vim", "nano",
]);

function isAbsolutePath(path: string, isWindows: boolean): boolean {
  if (path.startsWith("/")) return true;
  if (isWindows && /^[a-zA-Z]:/.test(path)) return true;
  if (isWindows && path.startsWith("\\\\")) return true;
  return false;
}

function buildPathQuery(
  commandHead: string,
  rawArg: string,
  cwd: string,
  sep: string,
  isWindows: boolean,
  dirsOnly: boolean,
): RemotePathQuery | null {
  const unquoted = rawArg.startsWith('"') ? rawArg.slice(1) : rawArg;
  const lastSlash = Math.max(unquoted.lastIndexOf("/"), unquoted.lastIndexOf("\\"));
  const rawDirPrefix = lastSlash >= 0 ? unquoted.slice(0, lastSlash + 1) : "";
  const prefix = lastSlash >= 0 ? unquoted.slice(lastSlash + 1) : unquoted;

  let dirPath: string;
  if (!rawDirPrefix) {
    dirPath = cwd;
  } else if (isAbsolutePath(rawDirPrefix, isWindows)) {
    dirPath = rawDirPrefix;
  } else if (rawDirPrefix === "./" || rawDirPrefix === ".\\") {
    dirPath = cwd;
  } else if (!cwd) {
    dirPath = rawDirPrefix;
  } else {
    const cleanCwd = cwd.replace(/[\\/]+$/, "");
    const cleanRel = rawDirPrefix.replace(/^\.[\\/]/, "");
    dirPath = `${cleanCwd}${sep}${cleanRel}`;
  }
  if (!dirPath) return null;
  return { dirPath, prefix, commandHead, sep, dirsOnly, rawDirPrefix };
}

export function extractRemotePathQuery(input: string, cwd: string, isWindows: boolean): RemotePathQuery | null {
  const sep = isWindows ? "\\" : "/";
  const trimmedStart = input.trimStart();
  if (!trimmedStart) return null;

  const lastSpace = input.lastIndexOf(" ");
  if (lastSpace < 0) {
    if (!input.includes("/") && !input.includes("\\")) return null;
    return buildPathQuery("", input, cwd, sep, isWindows, false);
  }
  const head = input.slice(0, lastSpace + 1);
  const cmdToken = trimmedStart.split(/\s+/)[0].toLowerCase();
  const arg = input.slice(lastSpace + 1);
  const looksLikePath = arg.includes("/") || arg.includes("\\") || arg.startsWith(".");
  if (!PATH_TAKING_COMMANDS.has(cmdToken) && !looksLikePath) return null;
  if (arg.startsWith("-") && !arg.includes("/") && !arg.includes("\\")) return null;

  const dirsOnly = cmdToken === "cd" || cmdToken === "set-location";
  return buildPathQuery(head, arg, cwd, sep, isWindows, dirsOnly);
}

export function computeTerminalSuggestions(
  input: string,
  isWindows: boolean,
  history: string[],
  pathQuery: RemotePathQuery | null,
  remoteEntries: RemoteDirEntry[],
  limit = 10,
): TermSuggestion[] {
  const out: TermSuggestion[] = [];
  const seen = new Set<string>();
  const addUnique = (s: TermSuggestion) => {
    if (out.length >= limit) return;
    const key = s.insertText.trimEnd().toLowerCase();
    if (!seen.has(key)) {
      seen.add(key);
      out.push(s);
    }
  };

  const { chainPrefix, active } = splitActiveSegment(input);
  const trimmed = active.trimStart();
  const low = trimmed.toLowerCase();

  if (!trimmed) {
    if (chainPrefix) {
      const pipeStarters = isWindows
        ? ["Select-String ", "findstr ", "more"]
        : ["grep -i ", "rg ", "head -n 20", "tail -n 20", "less", "wc -l", "sort -hr"];
      for (const cmd of pipeStarters) {
        addUnique({ label: cmd.trimEnd(), insertText: `${chainPrefix}${cmd}`, kind: "cmd", hint: "管道命令" });
      }
      return out;
    }
    for (const h of history.slice(0, 4)) {
      addUnique({ label: h, insertText: h, kind: "history", hint: "历史" });
    }
    const starters = isWindows
      ? ["git status", "dir", "ipconfig /all", "netstat -ano", "nvidia-smi", "npm run dev", "cargo test", "cls"]
      : ["git status", "ls -la", "ip a", "ss -tulpn", "tailscale status", "docker ps -a", "df -h", "htop"];
    for (const cmd of starters) {
      const spec = COMMON_COMMANDS.find((c) => c.cmd === cmd);
      addUnique({ label: cmd, insertText: cmd, kind: "cmd", hint: spec?.hint ?? "" });
    }
    return out;
  }

  // 1. 历史命令（支持前缀 + 模糊匹配，最近且匹配度最高优先）
  if (!chainPrefix) {
    const scoredHistory = history
      .filter((h) => h.toLowerCase() !== low)
      .map((h, idx) => ({ h, score: fuzzyScore(trimmed, h) - idx * 2 }))
      .filter((x) => x.score > 100)
      .sort((a, b) => b.score - a.score)
      .slice(0, 3);
    for (const { h } of scoredHistory) {
      addUnique({ label: h, insertText: h, kind: "history", hint: "历史" });
    }
  }

  // 2. 远端真实文件 / 目录（模糊匹配支持）
  if (pathQuery && remoteEntries.length > 0) {
    const pfx = pathQuery.prefix;
    const matched = remoteEntries
      .filter((e) => !pathQuery.dirsOnly || e.isDir)
      .map((e) => ({ e, score: pfx ? fuzzyScore(pfx, e.name) : 500 }))
      .filter((x) => x.score >= 0)
      .sort((a, b) => b.score - a.score || Number(b.e.isDir) - Number(a.e.isDir) || a.e.name.localeCompare(b.e.name))
      .slice(0, 8);
    for (const { e } of matched) {
      const suffix = e.isDir ? pathQuery.sep : "";
      const combined = `${pathQuery.rawDirPrefix}${e.name}${suffix}`;
      const quoted = combined.includes(" ") ? `"${combined}"` : combined;
      const full = `${pathQuery.commandHead}${quoted}`;
      addUnique({
        label: e.isDir ? `${e.name}${pathQuery.sep}` : e.name,
        insertText: full,
        kind: e.isDir ? "dir" : "file",
        hint: e.isDir ? "目录" : "文件",
      });
    }
  }

  // 3. Fig 风格子命令与 `-` / `--` 选项补全
  const firstSpace = trimmed.indexOf(" ");
  if (firstSpace > 0) {
    const baseCmd = trimmed.slice(0, firstSpace).toLowerCase();
    const rest = trimmed.slice(firstSpace + 1);
    const leadingSpaces = active.length - trimmed.length;
    const prefixHead = `${chainPrefix}${active.slice(0, leadingSpaces + firstSpace + 1)}`;

    // 当前最后一个词正在输入 `-` / `--` 选项时，优先推荐该命令的 Flag 规格
    const lastSpaceInActive = active.lastIndexOf(" ");
    const curToken = lastSpaceInActive >= 0 ? active.slice(lastSpaceInActive + 1) : "";
    const flags = COMMAND_FLAGS[baseCmd];
    if (flags && curToken.startsWith("-")) {
      const beforeToken = `${chainPrefix}${active.slice(0, lastSpaceInActive + 1)}`;
      const usedTokens = new Set(trimmed.split(/\s+/));
      const matchedFlags = flags
        .filter((f) => (!f.winOnly || isWindows) && (!f.unixOnly || !isWindows))
        .filter((f) => !usedTokens.has(f.cmd.trim()))
        .map((f) => ({ f, score: fuzzyScore(curToken, f.cmd) }))
        .filter((x) => x.score >= 0)
        .sort((a, b) => b.score - a.score);
      for (const { f } of matchedFlags) {
        const full = `${beforeToken}${f.cmd}`;
        const cursorPos = f.cursorOffsetFromEnd ? full.length - f.cursorOffsetFromEnd : undefined;
        addUnique({
          label: f.cmd.trimEnd(),
          insertText: full,
          cursorPos,
          kind: "flag",
          hint: f.hint,
        });
      }
    }

    const subs = SUBCOMMANDS[baseCmd];
    if (subs) {
      const filteredSubs = subs
        .filter((it) => (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows))
        .map((it) => ({ it, score: rest ? fuzzyScore(rest, it.cmd) : 500 }))
        .filter((x) => x.score >= 0)
        .sort((a, b) => b.score - a.score);
      for (const { it: spec } of filteredSubs) {
        const full = `${prefixHead}${spec.cmd}`;
        const cursorPos = spec.cursorOffsetFromEnd ? full.length - spec.cursorOffsetFromEnd : undefined;
        addUnique({
          label: spec.cmd.trimEnd(),
          insertText: full,
          cursorPos,
          kind: "subcmd",
          hint: spec.hint,
        });
      }
    }
  }

  // 4. 全局命令模糊匹配（支持 `dk ps` -> `docker ps -a` / `sys re` -> `systemctl restart`）
  const filteredCmds = COMMON_COMMANDS.filter((it) => (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows))
    .filter((it) => it.cmd.toLowerCase() !== low)
    .map((it) => ({ it, score: fuzzyScore(trimmed, it.cmd) }))
    .filter((x) => x.score >= (trimmed.length >= 2 ? 120 : 500))
    .sort((a, b) => b.score - a.score);

  for (const { it: spec } of filteredCmds) {
    const full = `${chainPrefix}${spec.cmd}`;
    const cursorPos = spec.cursorOffsetFromEnd ? full.length - spec.cursorOffsetFromEnd : undefined;
    addUnique({
      label: spec.cmd.trimEnd(),
      insertText: full,
      cursorPos,
      kind: "cmd",
      hint: spec.hint,
    });
  }

  return out;
}

export function predictCwdAfterCommand(currentCwd: string, command: string, isWindows: boolean): string {
  const trimmed = command.trim();
  const low = trimmed.toLowerCase();
  const sep = isWindows ? "\\" : "/";
  let arg = "";
  if (low.startsWith("cd ")) {
    arg = trimmed.slice(3).trim();
  } else if (low.startsWith("set-location ")) {
    arg = trimmed.slice(13).trim();
  } else if (isWindows && /^[a-zA-Z]:$/.test(trimmed)) {
    arg = `${trimmed}\\`;
  } else {
    return currentCwd;
  }
  arg = arg.replace(/^["']|["']$/g, "");
  if (!arg || arg === "~") return currentCwd;
  if (isAbsolutePath(arg, isWindows)) {
    const clean = arg.replace(/[\\/]+$/, "");
    return clean || sep;
  }
  if (!currentCwd) return currentCwd;

  const hasLeadingSlash = currentCwd.startsWith("/");
  const parts = currentCwd.replace(/\\/g, "/").split("/").filter(Boolean);
  for (const seg of arg.replace(/\\/g, "/").split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (parts.length > 1 || (!isWindows && parts.length > 0)) parts.pop();
    } else {
      parts.push(seg);
    }
  }
  if (isWindows) {
    return parts.length === 1 && parts[0].endsWith(":") ? `${parts[0]}\\` : parts.join("\\");
  }
  return (hasLeadingSlash ? "/" : "") + parts.join("/");
}
