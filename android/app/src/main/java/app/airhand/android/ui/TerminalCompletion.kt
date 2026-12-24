package app.airhand.android.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight

/**
 * 终端补全候选项类型：
 * - HISTORY: 当前会话发送过的历史命令
 * - DIR / FILE: 远端主机真实目录或文件（经同会话 fs.list 实时查询）
 * - SUBCMD: 子命令或参数补全（如 git status / docker compose up -d）
 * - CMD: 常见开发与系统命令补全
 */
enum class TermSuggestKind {
    HISTORY,
    DIR,
    FILE,
    SUBCMD,
    FLAG,
    CMD,
}

data class TermSuggestion(
    /** 候选条上显示的短标签 */
    val label: String,
    /** 点击后填入输入框的完整文本 */
    val insertText: String,
    /** 填入后的光标偏移（null 表示放在末尾；例如 git commit -m "" 放进引号中间） */
    val cursorPos: Int? = null,
    val kind: TermSuggestKind,
    val hint: String = "",
)

data class RemotePathQuery(
    /** 待列举的远端目录路径 */
    val dirPath: String,
    /** 当前正在输入的文件/目录名前缀 */
    val prefix: String,
    /** 路径之前的前缀命令（含空格），用于拼回完整命令 */
    val commandHead: String,
    /** 路径分隔符 */
    val sep: String,
    /** 仅补全目录（如 cd） */
    val dirsOnly: Boolean,
    /** 原始输入的目录前缀文本（如 ./ 或 C:\Users\） */
    val rawDirPrefix: String,
)

data class RemoteDirEntry(
    val name: String,
    val isDir: Boolean,
)

private data class CmdSpec(
    val cmd: String,
    val hint: String,
    val cursorOffsetFromEnd: Int = 0,
    val winOnly: Boolean = false,
    val unixOnly: Boolean = false,
)

private val COMMON_COMMANDS = listOf(
    // Git
    CmdSpec("git status", "查看变更"),
    CmdSpec("git pull", "拉取代码"),
    CmdSpec("git push", "推送分支"),
    CmdSpec("git diff", "查看差异"),
    CmdSpec("git add -A", "暂存全部"),
    CmdSpec("git commit -m \"\"", "提交代码", cursorOffsetFromEnd = 1),
    CmdSpec("git log --oneline -n 15", "最近提交"),
    CmdSpec("git branch -a", "全部分支"),
    CmdSpec("git checkout ", "切换分支"),
    CmdSpec("git stash", "暂存工作区"),
    CmdSpec("git stash pop", "恢复暂存"),
    CmdSpec("git fetch --all", "抓取远端"),
    // 目录与文件
    CmdSpec("cd ", "切换目录"),
    CmdSpec("cd ..", "上级目录"),
    CmdSpec("ls -la", "详细列表", unixOnly = true),
    CmdSpec("dir", "列出目录", winOnly = true),
    CmdSpec("ls", "列出文件"),
    CmdSpec("pwd", "当前路径"),
    CmdSpec("mkdir ", "新建目录"),
    CmdSpec("cat ", "查看文件"),
    CmdSpec("type ", "查看文件", winOnly = true),
    CmdSpec("rm -rf ", "递归删除", unixOnly = true),
    CmdSpec("cp -r ", "复制文件", unixOnly = true),
    CmdSpec("mv ", "移动/重命名", unixOnly = true),
    CmdSpec("Get-ChildItem ", "列举目录", winOnly = true),
    CmdSpec("Get-Content ", "读取文件", winOnly = true),
    CmdSpec("Select-String ", "正则搜索", winOnly = true),
    CmdSpec("rg ", "快速搜索"),
    CmdSpec("grep -rn ", "内容搜索", unixOnly = true),
    CmdSpec("explorer .", "打开资源管理器", winOnly = true),
    CmdSpec("cls", "清屏", winOnly = true),
    CmdSpec("clear", "清屏", unixOnly = true),
    // Node / Frontend
    CmdSpec("npm run dev", "开发服务"),
    CmdSpec("npm run build", "构建项目"),
    CmdSpec("npm test", "运行测试"),
    CmdSpec("npm install ", "安装依赖"),
    CmdSpec("pnpm dev", "开发服务"),
    CmdSpec("pnpm build", "构建项目"),
    CmdSpec("pnpm install ", "安装依赖"),
    CmdSpec("node -v", "Node 版本"),
    // Python
    CmdSpec("python ", "运行脚本"),
    CmdSpec("python -m venv .venv", "创建虚拟环境"),
    CmdSpec("pip install ", "安装包"),
    CmdSpec("pip list", "已安装包"),
    CmdSpec("pytest", "Python 测试"),
    CmdSpec("uv run ", "uv 运行"),
    // Rust / Go / Java
    CmdSpec("cargo check", "快速检查"),
    CmdSpec("cargo test", "运行测试"),
    CmdSpec("cargo build --release", "发布构建"),
    CmdSpec("cargo run", "编译运行"),
    CmdSpec("cargo clippy", "代码检查"),
    CmdSpec("go test ./...", "Go 测试"),
    CmdSpec("go build", "Go 构建"),
    CmdSpec("java -version", "Java 版本"),
    // Docker / DevOps
    CmdSpec("docker ps -a", "全部容器"),
    CmdSpec("docker images", "镜像列表"),
    CmdSpec("docker logs -f ", "实时日志"),
    CmdSpec("docker compose up -d", "后台启动"),
    CmdSpec("docker compose down", "停止编排"),
    CmdSpec("docker exec -it ", "进入容器"),
    CmdSpec("kubectl get pods", "查看 Pod"),
    CmdSpec("ssh ", "SSH 连接"),
    // 系统与网络
    CmdSpec("ipconfig /all", "网络配置", winOnly = true),
    CmdSpec("netstat -ano", "端口占用", winOnly = true),
    CmdSpec("tasklist", "进程列表", winOnly = true),
    CmdSpec("taskkill /F /PID ", "结束进程", winOnly = true),
    CmdSpec("Get-Process", "进程列表", winOnly = true),
    CmdSpec("Stop-Process -Id ", "结束进程", winOnly = true),
    CmdSpec("Test-NetConnection ", "测试端口", winOnly = true),
    CmdSpec("ip a", "网卡地址", unixOnly = true),
    CmdSpec("ss -tulpn", "监听端口", unixOnly = true),
    CmdSpec("ps aux | grep ", "查找进程", unixOnly = true),
    CmdSpec("df -h", "磁盘空间", unixOnly = true),
    CmdSpec("free -h", "内存占用", unixOnly = true),
    CmdSpec("systemctl status ", "服务状态", unixOnly = true),
    CmdSpec("systemctl restart ", "重启服务", unixOnly = true),
    CmdSpec("journalctl -u  -f", "实时服务日志", cursorOffsetFromEnd = 3, unixOnly = true),
    CmdSpec("journalctl -xe --no-pager", "最近系统错误", unixOnly = true),
    CmdSpec("tmux ls", "Tmux 会话", unixOnly = true),
    CmdSpec("tmux attach -t ", "恢复 Tmux", unixOnly = true),
    CmdSpec("tmux new -s ", "新建 Tmux", unixOnly = true),
    CmdSpec("tailscale status", "Tailscale 节点"),
    CmdSpec("tailscale ip -4", "Tailscale IP"),
    CmdSpec("nginx -t", "校验 Nginx", unixOnly = true),
    CmdSpec("nginx -s reload", "重载 Nginx", unixOnly = true),
    CmdSpec("apt update && apt upgrade -y", "更新软件包", unixOnly = true),
    CmdSpec("ufw status verbose", "防火墙状态", unixOnly = true),
    CmdSpec("tar -xzvf ", "解压 tar.gz", unixOnly = true),
    CmdSpec("tar -czvf ", "打包 tar.gz", unixOnly = true),
    CmdSpec("rsync -avz --progress ", "增量同步", unixOnly = true),
    CmdSpec("du -sh * | sort -hr | head -n 20", "目录体积排行", unixOnly = true),
    CmdSpec("htop", "实时资源监控", unixOnly = true),
    CmdSpec("btop", "高级资源监控", unixOnly = true),
    CmdSpec("tail -f ", "追踪日志", unixOnly = true),
    CmdSpec("ping ", "网络连通"),
    CmdSpec("curl -I ", "请求头测试"),
    CmdSpec("nvidia-smi", "GPU 状态"),
    CmdSpec("whoami", "当前用户"),
    CmdSpec("hostname", "主机名"),
    // GitHub / AI CLI
    CmdSpec("gh run list", "CI 构筑列表"),
    CmdSpec("gh pr list", "PR 列表"),
    CmdSpec("gh status", "GitHub 状态"),
    CmdSpec("claude", "Claude CLI"),
    CmdSpec("codex", "Codex CLI"),
    CmdSpec("exit", "退出终端"),
)

private val SUBCOMMANDS: Map<String, List<CmdSpec>> = mapOf(
    "git" to listOf(
        CmdSpec("status", "工作区状态"),
        CmdSpec("pull", "拉取更新"),
        CmdSpec("push", "推送提交"),
        CmdSpec("diff", "查看改动"),
        CmdSpec("add -A", "全部暂存"),
        CmdSpec("commit -m \"\"", "提交说明", cursorOffsetFromEnd = 1),
        CmdSpec("log --oneline -n 15", "精简日志"),
        CmdSpec("branch -a", "查看分支"),
        CmdSpec("checkout ", "切换分支"),
        CmdSpec("switch ", "切换分支"),
        CmdSpec("stash", "暂存修改"),
        CmdSpec("stash pop", "弹出暂存"),
        CmdSpec("fetch --all", "拉取远端"),
        CmdSpec("reset --hard HEAD", "重置修改"),
    ),
    "docker" to listOf(
        CmdSpec("ps -a", "全部容器"),
        CmdSpec("ps", "运行中容器"),
        CmdSpec("logs -f ", "跟踪日志"),
        CmdSpec("compose up -d", "后台启动"),
        CmdSpec("compose down", "停止移除"),
        CmdSpec("compose logs -f", "编排日志"),
        CmdSpec("images", "镜像列表"),
        CmdSpec("exec -it ", "交互进入"),
        CmdSpec("restart ", "重启容器"),
        CmdSpec("stats", "资源监控"),
    ),
    "npm" to listOf(
        CmdSpec("run dev", "开发启动"),
        CmdSpec("run build", "生产构建"),
        CmdSpec("test", "运行测试"),
        CmdSpec("install ", "安装依赖"),
        CmdSpec("ci", "纯净安装"),
        CmdSpec("run lint", "代码校验"),
    ),
    "pnpm" to listOf(
        CmdSpec("dev", "开发启动"),
        CmdSpec("build", "生产构建"),
        CmdSpec("test", "运行测试"),
        CmdSpec("install ", "安装依赖"),
        CmdSpec("add ", "添加包"),
    ),
    "cargo" to listOf(
        CmdSpec("check", "语法检查"),
        CmdSpec("test", "单元测试"),
        CmdSpec("build --release", "发布编译"),
        CmdSpec("run", "编译运行"),
        CmdSpec("clippy", "Lint 检查"),
        CmdSpec("fmt", "格式化"),
    ),
    "python" to listOf(
        CmdSpec("-m venv .venv", "虚拟环境"),
        CmdSpec("-m pip install ", "安装包"),
        CmdSpec("-m http.server 8000", "静态服务"),
        CmdSpec("--version", "查看版本"),
    ),
    "pip" to listOf(
        CmdSpec("install ", "安装包"),
        CmdSpec("install -r requirements.txt", "按清单安装"),
        CmdSpec("list", "已装列表"),
        CmdSpec("freeze", "导出依赖"),
        CmdSpec("uninstall ", "卸载包"),
    ),
    "gh" to listOf(
        CmdSpec("run list", "Action 列表"),
        CmdSpec("run watch", "监听构筑"),
        CmdSpec("pr list", "PR 列表"),
        CmdSpec("pr create", "新建 PR"),
        CmdSpec("release list", "发布列表"),
        CmdSpec("status", "个人状态"),
    ),
    "go" to listOf(
        CmdSpec("test ./...", "全部测试"),
        CmdSpec("build", "编译"),
        CmdSpec("run .", "运行当前包"),
        CmdSpec("mod tidy", "整理依赖"),
    ),
    "netstat" to listOf(
        CmdSpec("-ano", "含 PID", winOnly = true),
        CmdSpec("-anob", "含程序名", winOnly = true),
    ),
    "taskkill" to listOf(
        CmdSpec("/F /PID ", "按 PID 强杀", winOnly = true),
        CmdSpec("/F /IM ", "按进程名强杀", winOnly = true),
    ),
    "curl" to listOf(
        CmdSpec("-I ", "仅响应头"),
        CmdSpec("-sSL ", "静默跟随"),
        CmdSpec("-X POST ", "POST 请求"),
    ),
    "ping" to listOf(
        CmdSpec("-t ", "持续 Ping", winOnly = true),
        CmdSpec("-n 4 ", "发送 4 次", winOnly = true),
        CmdSpec("-c 4 ", "发送 4 次", unixOnly = true),
    ),
    "systemctl" to listOf(
        CmdSpec("status ", "服务状态", unixOnly = true),
        CmdSpec("restart ", "重启服务", unixOnly = true),
        CmdSpec("start ", "启动服务", unixOnly = true),
        CmdSpec("stop ", "停止服务", unixOnly = true),
        CmdSpec("reload ", "热重载配置", unixOnly = true),
        CmdSpec("enable --now ", "开机自启并启动", unixOnly = true),
        CmdSpec("disable --now ", "取消自启并停止", unixOnly = true),
        CmdSpec("daemon-reload", "重载 unit 定义", unixOnly = true),
        CmdSpec("list-units --failed", "失败服务", unixOnly = true),
    ),
    "journalctl" to listOf(
        CmdSpec("-f", "实时滚动日志", unixOnly = true),
        CmdSpec("-u ", "按服务过滤", unixOnly = true),
        CmdSpec("-xe --no-pager", "最近报错", unixOnly = true),
        CmdSpec("-n 100 --no-pager", "最近 100 行", unixOnly = true),
        CmdSpec("--since \"1 hour ago\"", "近 1 小时日志", unixOnly = true),
    ),
    "tmux" to listOf(
        CmdSpec("ls", "列出会话", unixOnly = true),
        CmdSpec("new -s ", "新建命名会话", unixOnly = true),
        CmdSpec("attach -t ", "接入会话", unixOnly = true),
        CmdSpec("kill-session -t ", "销毁会话", unixOnly = true),
    ),
    "tailscale" to listOf(
        CmdSpec("status", "组网节点"),
        CmdSpec("ip -4", "本机 Tailscale IP"),
        CmdSpec("ping ", "测路径延迟"),
        CmdSpec("up --ssh", "开启 Tailscale SSH"),
        CmdSpec("netcheck", "NAT/DERP 探测"),
    ),
    "kubectl" to listOf(
        CmdSpec("get pods -A", "所有 Pod"),
        CmdSpec("get nodes -o wide", "节点详情"),
        CmdSpec("logs -f ", "实时日志"),
        CmdSpec("describe pod ", "Pod 诊断"),
        CmdSpec("exec -it ", "进入容器"),
        CmdSpec("apply -f ", "应用 YAML"),
    ),
    "apt" to listOf(
        CmdSpec("update", "刷新软件源", unixOnly = true),
        CmdSpec("upgrade -y", "升级软件包", unixOnly = true),
        CmdSpec("install -y ", "安装软件", unixOnly = true),
        CmdSpec("remove ", "卸载软件", unixOnly = true),
        CmdSpec("search ", "搜索包", unixOnly = true),
    ),
    "nginx" to listOf(
        CmdSpec("-t", "测试配置", unixOnly = true),
        CmdSpec("-s reload", "平滑重载", unixOnly = true),
        CmdSpec("-T", "导出完整配置", unixOnly = true),
    ),
    "tar" to listOf(
        CmdSpec("-xzvf ", "解压 .tar.gz", unixOnly = true),
        CmdSpec("-czvf ", "压缩 .tar.gz", unixOnly = true),
        CmdSpec("-tf ", "预览归档", unixOnly = true),
    ),
    "ssh" to listOf(
        CmdSpec("-p 22 ", "指定端口"),
        CmdSpec("-i ~/.ssh/id_ed25519 ", "指定私钥"),
        CmdSpec("-J ", "经跳板机连接"),
    ),
)

private val COMMAND_FLAGS: Map<String, List<CmdSpec>> = mapOf(
    "git" to listOf(
        CmdSpec("--oneline", "单行摘要"),
        CmdSpec("--all", "全部分支"),
        CmdSpec("--force-with-lease", "安全强推"),
        CmdSpec("--amend", "修正提交"),
        CmdSpec("--cached", "暂存区"),
        CmdSpec("--stat", "变更统计"),
    ),
    "docker" to listOf(
        CmdSpec("-a", "含已停止"),
        CmdSpec("-f", "实时跟踪"),
        CmdSpec("-d", "后台运行"),
        CmdSpec("-it", "交互终端"),
        CmdSpec("--tail 100", "最近 100 行"),
        CmdSpec("--rm", "退出清理"),
    ),
    "journalctl" to listOf(
        CmdSpec("-f", "实时跟踪"),
        CmdSpec("-u ", "指定服务"),
        CmdSpec("-n 100", "最近 100 行"),
        CmdSpec("-xe", "详细错误"),
        CmdSpec("--no-pager", "不分页"),
    ),
    "curl" to listOf(
        CmdSpec("-sSL", "静默跟随"),
        CmdSpec("-I", "仅响应头"),
        CmdSpec("-v", "详细日志"),
        CmdSpec("-X POST", "请求方法"),
        CmdSpec("-k", "忽略证书"),
    ),
    "grep" to listOf(
        CmdSpec("-rn", "递归行号"),
        CmdSpec("-i", "忽略大小写"),
        CmdSpec("-E", "扩展正则"),
        CmdSpec("-C 3", "前后 3 行"),
    ),
    "rg" to listOf(
        CmdSpec("-i", "忽略大小写"),
        CmdSpec("-n", "显示行号"),
        CmdSpec("-C 3", "上下文行"),
        CmdSpec("--hidden", "含隐藏文件"),
    ),
    "ls" to listOf(
        CmdSpec("-la", "全部详情"),
        CmdSpec("-lh", "易读大小"),
        CmdSpec("-lt", "按时间倒序"),
        CmdSpec("-lS", "按大小倒序"),
    ),
    "cargo" to listOf(
        CmdSpec("--release", "发布优化"),
        CmdSpec("--offline", "离线模式"),
        CmdSpec("--nocapture", "显示打印"),
    ),
)

private fun fuzzyScore(query: String, target: String): Int {
    val q = query.lowercase()
    val t = target.lowercase()
    if (q.isEmpty()) return 10
    if (t.startsWith(q)) return 1000 - (t.length - q.length)
    val subIdx = t.indexOf(q)
    if (subIdx >= 0) return 600 - subIdx * 4 - (t.length - q.length)
    var qi = 0
    var score = 200
    var prev = -2
    for (ti in t.indices) {
        if (qi < q.length && t[ti] == q[qi]) {
            if (ti == prev + 1) score += 18
            if (ti == 0 || t[ti - 1] == ' ' || t[ti - 1] == '-' || t[ti - 1] == '/') score += 24
            prev = ti
            qi++
        }
    }
    return if (qi == q.length) score - (t.length - q.length) else -1
}

private val CHAIN_REGEX = Regex("""^(.*(?:\|\||&&|[|;])\s*)(.*)$""")

private fun splitActiveSegment(input: String): Pair<String, String> {
    val m = CHAIN_REGEX.matchEntire(input) ?: return "" to input
    return m.groupValues[1] to m.groupValues[2]
}

/** Fish / zsh-autosuggestions 风格行内幽灵预测文本 */
fun computeInlineGhost(input: String, suggestions: List<TermSuggestion>): String {
    if (input.isEmpty() || suggestions.isEmpty()) return ""
    for (s in suggestions) {
        if (s.insertText.length > input.length && s.insertText.startsWith(input, ignoreCase = true)) {
            return s.insertText.substring(input.length)
        }
    }
    return ""
}

private val PATH_TAKING_COMMANDS = setOf(
    "cd", "ls", "dir", "cat", "type", "more", "less", "head", "tail", "rm", "del", "rmdir",
    "cp", "copy", "mv", "move", "mkdir", "md", "touch", "code", "notepad", "explorer",
    "python", "python3", "py", "node", "bash", "sh", "pwsh", "powershell", "start",
    "get-childitem", "get-content", "set-location", "remove-item", "copy-item", "chmod", "vim", "nano",
)

/**
 * 判断当前输入是否正在补全远端目录/文件路径；若是，返回需要列举的远端目录和过滤前缀。
 */
fun extractRemotePathQuery(input: String, cwd: String, isWindows: Boolean): RemotePathQuery? {
    val sep = if (isWindows) "\\" else "/"
    val trimmedStart = input.trimStart()
    if (trimmedStart.isEmpty()) return null

    // 查找最后一个空格（简单处理，保留前面命令）
    val lastSpace = input.lastIndexOf(' ')
    if (lastSpace < 0) {
        // 单个词且包含路径分隔符（例如 .\script 或 /etc/）
        if (!input.contains('/') && !input.contains('\\')) return null
        return buildPathQuery("", input, cwd, sep, isWindows, dirsOnly = false)
    }
    val head = input.substring(0, lastSpace + 1)
    val cmdToken = trimmedStart.substringBefore(' ').lowercase()
    val arg = input.substring(lastSpace + 1)
    val looksLikePath = arg.contains('/') || arg.contains('\\') || arg.startsWith(".")
    if (cmdToken !in PATH_TAKING_COMMANDS && !looksLikePath) return null
    if (arg.startsWith("-") && !arg.contains('/') && !arg.contains('\\')) return null

    val dirsOnly = cmdToken == "cd" || cmdToken == "set-location"
    return buildPathQuery(head, arg, cwd, sep, isWindows, dirsOnly = dirsOnly)
}

private fun buildPathQuery(
    commandHead: String,
    rawArg: String,
    cwd: String,
    sep: String,
    isWindows: Boolean,
    dirsOnly: Boolean,
): RemotePathQuery? {
    val unquoted = rawArg.removePrefix("\"")
    val lastSlash = maxOf(unquoted.lastIndexOf('/'), unquoted.lastIndexOf('\\'))
    val rawDirPrefix = if (lastSlash >= 0) unquoted.substring(0, lastSlash + 1) else ""
    val prefix = if (lastSlash >= 0) unquoted.substring(lastSlash + 1) else unquoted

    val dirPath = when {
        rawDirPrefix.isEmpty() -> cwd
        isAbsolutePath(rawDirPrefix, isWindows) -> rawDirPrefix
        rawDirPrefix == "./" || rawDirPrefix == ".\\" -> cwd
        cwd.isBlank() -> rawDirPrefix
        else -> {
            val cleanCwd = cwd.trimEnd('/', '\\')
            val cleanRel = rawDirPrefix.removePrefix("./").removePrefix(".\\")
            "$cleanCwd$sep$cleanRel"
        }
    }
    if (dirPath.isBlank()) return null
    return RemotePathQuery(
        dirPath = dirPath,
        prefix = prefix,
        commandHead = commandHead,
        sep = sep,
        dirsOnly = dirsOnly,
        rawDirPrefix = rawDirPrefix,
    )
}

private fun isAbsolutePath(path: String, isWindows: Boolean): Boolean {
    if (path.startsWith("/")) return true
    if (isWindows && path.length >= 2 && path[0].isLetter() && path[1] == ':') return true
    if (isWindows && path.startsWith("\\\\")) return true
    return false
}

/**
 * 综合历史命令、远端目录文件、子命令和常用开发命令，生成最多 12 条实时补全建议。
 */
fun computeTerminalSuggestions(
    input: String,
    isWindows: Boolean,
    history: List<String>,
    pathQuery: RemotePathQuery?,
    remoteEntries: List<RemoteDirEntry>,
    limit: Int = 12,
): List<TermSuggestion> {
    val out = ArrayList<TermSuggestion>(limit)
    val seen = HashSet<String>()

    fun addUnique(s: TermSuggestion) {
        if (out.size >= limit) return
        val key = s.insertText.trimEnd()
        if (seen.add(key.lowercase())) out.add(s)
    }

    val (chainPrefix, active) = splitActiveSegment(input)
    val trimmed = active.trimStart()

    // 1. 输入为空时：展示最近历史 + 高频快捷命令（或管道后置命令）
    if (trimmed.isEmpty()) {
        if (chainPrefix.isNotEmpty()) {
            val pipeStarters = if (isWindows) {
                listOf("Select-String ", "findstr ", "more")
            } else {
                listOf("grep -i ", "rg ", "head -n 20", "tail -n 20", "less", "wc -l", "sort -hr")
            }
            pipeStarters.forEach { cmd ->
                addUnique(TermSuggestion(label = cmd.trimEnd(), insertText = "$chainPrefix$cmd", kind = TermSuggestKind.CMD, hint = "管道"))
            }
            return out
        }
        history.take(4).forEach { h ->
            addUnique(TermSuggestion(label = h, insertText = h, kind = TermSuggestKind.HISTORY, hint = "历史"))
        }
        val starters = if (isWindows) {
            listOf("git status", "dir", "ipconfig /all", "netstat -ano", "nvidia-smi", "npm run dev", "cargo test", "cls")
        } else {
            listOf("git status", "ls -la", "ip a", "ss -tulpn", "tailscale status", "docker ps -a", "df -h", "htop")
        }
        starters.forEach { cmd ->
            val spec = COMMON_COMMANDS.firstOrNull { it.cmd == cmd }
            addUnique(
                TermSuggestion(
                    label = cmd,
                    insertText = cmd,
                    kind = TermSuggestKind.CMD,
                    hint = spec?.hint.orEmpty(),
                ),
            )
        }
        return out
    }

    // 2. 匹配历史命令（前缀 + 模糊子序列，最近优先）
    if (chainPrefix.isEmpty()) {
        history.asSequence()
            .filter { !it.equals(trimmed, ignoreCase = true) }
            .mapIndexed { idx, h -> h to (fuzzyScore(trimmed, h) - idx * 2) }
            .filter { it.second > 100 }
            .sortedByDescending { it.second }
            .take(3)
            .forEach { (h, _) ->
                addUnique(TermSuggestion(label = h, insertText = h, kind = TermSuggestKind.HISTORY, hint = "历史"))
            }
    }

    // 3. 远端真实文件 / 文件夹补全（支持模糊匹配）
    if (pathQuery != null && remoteEntries.isNotEmpty()) {
        val pfx = pathQuery.prefix
        val matched = remoteEntries.asSequence()
            .filter { !pathQuery.dirsOnly || it.isDir }
            .map { e -> e to (if (pfx.isEmpty()) 500 else fuzzyScore(pfx, e.name)) }
            .filter { it.second >= 0 }
            .sortedWith(compareByDescending<Pair<RemoteDirEntry, Int>> { it.second }.thenByDescending { it.first.isDir }.thenBy { it.first.name.lowercase() })
            .take(8)
            .toList()
        for ((e, _) in matched) {
            val suffix = if (e.isDir) pathQuery.sep else ""
            val combined = "${pathQuery.rawDirPrefix}${e.name}$suffix"
            val quoted = if (combined.contains(' ')) "\"$combined\"" else combined
            val full = "${pathQuery.commandHead}$quoted"
            addUnique(
                TermSuggestion(
                    label = if (e.isDir) "${e.name}${pathQuery.sep}" else e.name,
                    insertText = full,
                    kind = if (e.isDir) TermSuggestKind.DIR else TermSuggestKind.FILE,
                    hint = if (e.isDir) "目录" else "文件",
                ),
            )
        }
    }

    // 4. Fig 风格子命令与 `-`/`--` 选项补全
    val firstSpace = trimmed.indexOf(' ')
    if (firstSpace > 0) {
        val baseCmd = trimmed.substring(0, firstSpace).lowercase()
        val rest = trimmed.substring(firstSpace + 1)
        val leadingSpaces = active.length - trimmed.length
        val prefixHead = "$chainPrefix${active.substring(0, leadingSpaces + firstSpace + 1)}"

        val lastSpaceInActive = active.lastIndexOf(' ')
        val curToken = if (lastSpaceInActive >= 0) active.substring(lastSpaceInActive + 1) else ""
        val flags = COMMAND_FLAGS[baseCmd].orEmpty()
        if (flags.isNotEmpty() && curToken.startsWith("-")) {
            val beforeToken = "$chainPrefix${active.substring(0, lastSpaceInActive + 1)}"
            val used = trimmed.split(Regex("\\s+")).toSet()
            flags.asSequence()
                .filter { (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows) }
                .filter { it.cmd.trim() !in used }
                .map { it to fuzzyScore(curToken, it.cmd) }
                .filter { it.second >= 0 }
                .sortedByDescending { it.second }
                .forEach { (f, _) ->
                    val full = "$beforeToken${f.cmd}"
                    val cursor = if (f.cursorOffsetFromEnd > 0) full.length - f.cursorOffsetFromEnd else null
                    addUnique(
                        TermSuggestion(
                            label = f.cmd.trimEnd(),
                            insertText = full,
                            cursorPos = cursor,
                            kind = TermSuggestKind.FLAG,
                            hint = f.hint,
                        ),
                    )
                }
        }

        val subs = SUBCOMMANDS[baseCmd].orEmpty()
        if (subs.isNotEmpty()) {
            subs.asSequence()
                .filter { (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows) }
                .map { it to (if (rest.isEmpty()) 500 else fuzzyScore(rest, it.cmd)) }
                .filter { it.second >= 0 }
                .sortedByDescending { it.second }
                .forEach { (spec, _) ->
                    val full = "$prefixHead${spec.cmd}"
                    val cursor = if (spec.cursorOffsetFromEnd > 0) full.length - spec.cursorOffsetFromEnd else null
                    addUnique(
                        TermSuggestion(
                            label = spec.cmd.trimEnd(),
                            insertText = full,
                            cursorPos = cursor,
                            kind = TermSuggestKind.SUBCMD,
                            hint = spec.hint,
                        ),
                    )
                }
        }
    }

    // 5. 常用命令全局模糊子序列匹配
    val minScore = if (trimmed.length >= 2) 120 else 500
    val filtered = COMMON_COMMANDS.asSequence()
        .filter { (!it.winOnly || isWindows) && (!it.unixOnly || !isWindows) }
        .filter { !it.cmd.equals(trimmed, ignoreCase = true) }
        .map { it to fuzzyScore(trimmed, it.cmd) }
        .filter { it.second >= minScore }
        .sortedByDescending { it.second }

    for ((spec, _) in filtered) {
        val full = "$chainPrefix${spec.cmd}"
        val cursor = if (spec.cursorOffsetFromEnd > 0) full.length - spec.cursorOffsetFromEnd else null
        addUnique(
            TermSuggestion(
                label = spec.cmd.trimEnd(),
                insertText = full,
                cursorPos = cursor,
                kind = TermSuggestKind.CMD,
                hint = spec.hint,
            ),
        )
    }

    return out
}

/**
 * 根据 cd 命令启发式更新当前工作目录，让后续的远端路径补全立刻跟上目录切换。
 */
fun predictCwdAfterCommand(currentCwd: String, command: String, isWindows: Boolean): String {
    val trimmed = command.trim()
    val low = trimmed.lowercase()
    val sep = if (isWindows) "\\" else "/"
    val arg = when {
        low.startsWith("cd ") -> trimmed.substring(3).trim()
        low.startsWith("set-location ") -> trimmed.substring(13).trim()
        isWindows && trimmed.length == 2 && trimmed[0].isLetter() && trimmed[1] == ':' -> "$trimmed\\"
        else -> return currentCwd
    }.removeSurrounding("\"").removeSurrounding("'")

    if (arg.isEmpty() || arg == "~") return currentCwd
    if (isAbsolutePath(arg, isWindows)) return arg.trimEnd('/', '\\').ifEmpty { sep }
    if (currentCwd.isBlank()) return currentCwd

    val parts = currentCwd.replace('\\', '/').split('/').filter { it.isNotEmpty() }.toMutableList()
    val hasLeadingSlash = currentCwd.startsWith("/")
    for (seg in arg.replace('\\', '/').split('/')) {
        when (seg) {
            "", "." -> Unit
            ".." -> {
                if (parts.size > 1 || (!isWindows && parts.isNotEmpty())) {
                    parts.removeAt(parts.lastIndex)
                }
            }
            else -> parts.add(seg)
        }
    }
    return if (isWindows) {
        if (parts.size == 1 && parts[0].endsWith(":")) "${parts[0]}\\" else parts.joinToString("\\")
    } else {
        (if (hasLeadingSlash) "/" else "") + parts.joinToString("/")
    }
}

private val ANSI_COLOR_MAP: Map<Int, Color> = mapOf(
    30 to Color(0xFF6B7280),
    31 to Color(0xFFF87171),
    32 to Color(0xFF4ADE80),
    33 to Color(0xFFFACC15),
    34 to Color(0xFF60A5FA),
    35 to Color(0xFFC084FC),
    36 to Color(0xFF22D3EE),
    37 to Color(0xFFE5E7EB),
    90 to Color(0xFF9CA3AF),
    91 to Color(0xFFFCA5A5),
    92 to Color(0xFF86EFAC),
    93 to Color(0xFFFDE047),
    94 to Color(0xFF93C5FD),
    95 to Color(0xFFD8B4FE),
    96 to Color(0xFF67E8F9),
    97 to Color(0xFFFFFFFF),
)

private val OSC_REGEX = Regex("\u001B\\][^\u0007\u001B]*(?:\u0007|\u001B\\\\)")
private val NON_SGR_CSI_REGEX = Regex("\u001B\\[[0-9;?]*[A-LN-Za-ln-z@`]")
private val SINGLE_ESC_REGEX = Regex("\u001B[=>()M78]")
private val SGR_REGEX = Regex("\u001B\\[([0-9;]*)m")

/** 清理 ConPTY / VT100 控制序列，保留 SGR 颜色码。 */
fun normalizeTerminalChunk(raw: String): Pair<String, Boolean> {
    var cleared = false
    var s = OSC_REGEX.replace(raw, "")
    if (s.contains("\u001B[2J")) {
        cleared = true
        s = s.replace("\u001B[2J", "")
    }
    s = NON_SGR_CSI_REGEX.replace(s) { m -> if (m.value.endsWith("C")) " " else "" }
    s = SINGLE_ESC_REGEX.replace(s, "")
    s = s.replace("\r\n", "\n").replace("\r", "\n")
    return s to cleared
}

/** 将含 SGR 颜色码的终端文本解析为 Compose AnnotatedString。 */
fun parseAnsiToAnnotatedString(input: String): AnnotatedString = buildAnnotatedString {
    var last = 0
    var curColor: Color? = null
    var bold = false
    for (m in SGR_REGEX.findAll(input)) {
        if (m.range.first > last) {
            val chunk = input.substring(last, m.range.first)
            val start = length
            append(chunk)
            if (curColor != null || bold) {
                addStyle(
                    SpanStyle(
                        color = curColor ?: Color.Unspecified,
                        fontWeight = if (bold) FontWeight.SemiBold else null,
                    ),
                    start,
                    length,
                )
            }
        }
        val params = m.groupValues[1].ifEmpty { "0" }.split(';')
        for (p in params) {
            when (val code = p.toIntOrNull() ?: 0) {
                0 -> {
                    curColor = null
                    bold = false
                }
                1 -> bold = true
                22 -> bold = false
                39 -> curColor = null
                else -> ANSI_COLOR_MAP[code]?.let { curColor = it }
            }
        }
        last = m.range.last + 1
    }
    if (last < input.length) {
        val chunk = input.substring(last)
        val start = length
        append(chunk)
        if (curColor != null || bold) {
            addStyle(
                SpanStyle(
                    color = curColor ?: Color.Unspecified,
                    fontWeight = if (bold) FontWeight.SemiBold else null,
                ),
                start,
                length,
            )
        }
    }
}
