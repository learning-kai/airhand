// 远端终端智能命令 / 子命令 / 历史 / 远端真实文件目录补全引擎。

export type TermSuggestKind = "history" | "dir" | "file" | "subcmd" | "cmd";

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
  ],
};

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

  const trimmed = input.trimStart();
  const low = trimmed.toLowerCase();

  if (!trimmed) {
    for (const h of history.slice(0, 4)) {
      addUnique({ label: h, insertText: h, kind: "history", hint: "历史" });
    }
    const starters = isWindows
      ? ["git status", "dir", "ipconfig /all", "netstat -ano", "nvidia-smi", "npm run dev", "cargo test", "cls"]
      : ["git status", "ls -la", "ip a", "ss -tulpn", "nvidia-smi", "docker ps -a", "df -h", "clear"];
    for (const cmd of starters) {
      const spec = COMMON_COMMANDS.find((c) => c.cmd === cmd);
      addUnique({ label: cmd, insertText: cmd, kind: "cmd", hint: spec?.hint ?? "" });
    }
    return out;
  }

  for (const h of history) {
    if (h.toLowerCase().startsWith(low) && h.toLowerCase() !== low) {
      addUnique({ label: h, insertText: h, kind: "history", hint: "历史" });
      if (out.length >= 3) break;
    }
  }

  if (pathQuery && remoteEntries.length > 0) {
    const pfx = pathQuery.prefix.toLowerCase();
    const matched = remoteEntries
      .filter((e) => !pathQuery.dirsOnly || e.isDir)
      .filter((e) => !pfx || e.name.toLowerCase().startsWith(pfx))
      .sort((a, b) => Number(b.isDir) - Number(a.isDir) || a.name.toLowerCase().localeCompare(b.name.toLowerCase()))
      .slice(0, 8);
    for (const e of matched) {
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

  const firstSpace = trimmed.indexOf(" ");
  if (firstSpace > 0) {
    const baseCmd = trimmed.slice(0, firstSpace).toLowerCase();
    const rest = trimmed.slice(firstSpace + 1);
    const restLow = rest.toLowerCase();
    const subs = SUBCOMMANDS[baseCmd];
    if (subs) {
      const leadingSpaces = input.length - trimmed.length;
      const prefixHead = input.slice(0, leadingSpaces + firstSpace + 1);
      const filteredSubs = subs
        .filter((it) => (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows))
        .filter((it) => !rest || it.cmd.toLowerCase().startsWith(restLow) || it.cmd.toLowerCase().includes(restLow))
        .sort((a, b) => Number(b.cmd.toLowerCase().startsWith(restLow)) - Number(a.cmd.toLowerCase().startsWith(restLow)));
      for (const spec of filteredSubs) {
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

  const filteredCmds = COMMON_COMMANDS.filter((it) => (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows))
    .filter((it) => it.cmd.toLowerCase().startsWith(low) || (trimmed.length >= 2 && it.cmd.toLowerCase().includes(low)))
    .sort((a, b) => Number(b.cmd.toLowerCase().startsWith(low)) - Number(a.cmd.toLowerCase().startsWith(low)));

  for (const spec of filteredCmds) {
    if (spec.cmd.toLowerCase() === low) continue;
    const cursorPos = spec.cursorOffsetFromEnd ? spec.cmd.length - spec.cursorOffsetFromEnd : undefined;
    addUnique({
      label: spec.cmd.trimEnd(),
      insertText: spec.cmd,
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
