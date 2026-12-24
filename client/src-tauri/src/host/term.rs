//! 远端交互式终端管理（支持直接从设备列表经轻连接访问远端设备命令行）。
//!
//! - Windows 优先使用系统原生 **ConPTY**（通过 `kernel32.dll` 动态加载 `CreatePseudoConsole` /
//!   `ResizePseudoConsole` / `ClosePseudoConsole`，完整支持 ANSI 彩色、PowerShell/CMD、Tab 补全、
//!   `Ctrl+C` 与窗口大小调整）；若运行在不支持 ConPTY 的极少数环境则自动回退到管道模式。
//! - macOS / Linux 启动 `$SHELL`（默认 `/bin/sh`）交互进程。
//! - 会话结束或 `Drop` 时自动终止所有子终端进程，绝不留僵尸进程。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use airhand_link::host::Outbox;
use airhand_proto::remote::{TermCtrl, TermHost};
use airhand_proto::session::HostMsg;
use tracing::{info, warn};

const MAX_TERMS_PER_SESSION: usize = 4;

trait TermInstance: Send {
    fn write_input(&mut self, data: &[u8]) -> Result<(), String>;
    fn resize(&mut self, cols: u16, rows: u16);
    fn kill(&mut self);
    fn process_key(&self) -> Option<usize> { None }
    fn registered(&mut self) {}
}

#[derive(Default)]
pub(crate) struct TermManager {
    terms: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
    generations: Arc<Mutex<HashMap<u32, u64>>>,
    next_gen: std::sync::atomic::AtomicU64,
}

impl TermManager {
    pub fn handle(&self, ctrl: TermCtrl, out: &Outbox) {
        match ctrl {
            TermCtrl::Open {
                term_id,
                cols,
                rows,
                cwd,
                shell,
                elevated,
            } => {
                self.open(
                    term_id,
                    cols,
                    rows,
                    cwd,
                    shell,
                    elevated.unwrap_or(false),
                    out.clone(),
                );
            }
            TermCtrl::Input { term_id, data } => {
                let mut map = self.terms.lock().unwrap();
                if let Some(inst) = map.get_mut(&term_id) {
                    if let Err(e) = inst.write_input(&data) {
                        warn!(term_id, err = %e, "remote terminal write failed");
                    }
                }
            }
            TermCtrl::Resize {
                term_id,
                cols,
                rows,
            } => {
                let mut map = self.terms.lock().unwrap();
                if let Some(inst) = map.get_mut(&term_id) {
                    inst.resize(cols.clamp(20, 400), rows.clamp(5, 200));
                }
            }
            TermCtrl::Close { term_id } => {
                // 先递增代际使任何在途异步 open 作废，再关闭已打开实例
                let removed = {
                    let mut generations = self.generations.lock().unwrap();
                    generations.remove(&term_id);
                    self.terms.lock().unwrap().remove(&term_id)
                };
                if let Some(mut inst) = removed {
                    inst.kill();
                }
            }
        }
    }

    fn open(
        &self,
        term_id: u32,
        cols: u16,
        rows: u16,
        cwd: Option<String>,
        shell: Option<String>,
        elevated: bool,
        out: Outbox,
    ) {
        let open_gen = self
            .next_gen
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        // 清理已存在的同 ID 终端，限制单会话最大并发终端数
        let old = {
            let mut generations = self.generations.lock().unwrap();
            let mut map = self.terms.lock().unwrap();
            let old = map.remove(&term_id);
            if !generations.contains_key(&term_id) && map.len() + generations.len() >= MAX_TERMS_PER_SESSION {
                drop(map);
                drop(generations);
                if let Some(mut old) = old { old.kill(); }
                let _ = out.send(&HostMsg::Term(TermHost::Error {
                    term_id,
                    message: "too many open terminals".into(),
                }));
                return;
            }
            generations.insert(term_id, open_gen);
            old
        };
        if let Some(mut old) = old { old.kill(); }

        let terms = self.terms.clone();
        let generations = self.generations.clone();
        let out_bg = out.clone();
        let cols = cols.clamp(20, 400);
        let rows = rows.clamp(5, 200);

        // 放到后台线程异步创建 PTY / 握手，绝不阻塞会话主事件循环
        let spawn_res = std::thread::Builder::new()
            .name(format!("airhand-term-open-{term_id}"))
            .spawn(move || {
                let work_dir = cwd
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .filter(|p| p.is_dir())
                    .or_else(super::fs::active_user_home_dir)
                    .unwrap_or_else(|| {
                        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
                    });
                let cwd_str = work_dir.to_string_lossy().to_string();

                match spawn_terminal(
                    term_id,
                    cols,
                    rows,
                    &work_dir,
                    shell.as_deref(),
                    elevated,
                    out_bg.clone(),
                    terms.clone(),
                ) {
                    Ok((mut inst, shell_label)) => {
                        let mut current = generations.lock().unwrap();
                        if current.get(&term_id).copied() != Some(open_gen) {
                            drop(current);
                            inst.kill();
                            return;
                        }
                        let mut registry = terms.lock().unwrap();
                        current.remove(&term_id);
                        let instance = registry.entry(term_id).or_insert(inst);
                        info!(term_id, shell = %shell_label, cwd = %cwd_str, "remote terminal opened");
                        let _ = out_bg.send(&HostMsg::Term(TermHost::Opened {
                            term_id,
                            shell: shell_label,
                            cwd: cwd_str,
                        }));
                        instance.registered();
                        drop(registry);
                        drop(current);
                    }
                    Err(message) => {
                        let still_current = {
                            let mut current = generations.lock().unwrap();
                            if current.get(&term_id).copied() == Some(open_gen) {
                                current.remove(&term_id);
                                true
                            } else {
                                false
                            }
                        };
                        if still_current {
                            warn!(term_id, %message, "failed to open remote terminal");
                            let _ = out_bg.send(&HostMsg::Term(TermHost::Error {
                                term_id,
                                message,
                            }));
                        }
                    }
                }
            });
        if let Err(e) = spawn_res {
            let mut generations = self.generations.lock().unwrap();
            if generations.get(&term_id).copied() == Some(open_gen) {
                generations.remove(&term_id);
            }
            drop(generations);
            let _ = out.send(&HostMsg::Term(TermHost::Error {
                term_id,
                message: format!("spawn term-open thread: {e}"),
            }));
        }
    }
}

impl Drop for TermManager {
    fn drop(&mut self) {
        self.generations.lock().unwrap().clear();
        let mut map = self.terms.lock().unwrap();
        for (_, mut inst) in map.drain() {
            inst.kill();
        }
    }
}

fn send_output(out: &Outbox, term_id: u32, data: Vec<u8>) {
    if data.is_empty() {
        return;
    }
    let _ = out.send(&HostMsg::Term(TermHost::Output { term_id, data }));
}

#[cfg(windows)]
fn spawn_terminal(
    term_id: u32,
    cols: u16,
    rows: u16,
    cwd: &PathBuf,
    shell: Option<&str>,
    elevated: bool,
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    match win_conpty::spawn_conpty(
        term_id,
        cols,
        rows,
        cwd,
        shell,
        elevated,
        out.clone(),
        registry.clone(),
    ) {
        Ok(res) => Ok(res),
        Err(err) => {
            warn!(term_id, %err, "ConPTY unavailable, falling back to piped shell");
            spawn_piped_shell(term_id, cwd, shell, out, registry)
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn spawn_terminal(
    term_id: u32,
    cols: u16,
    rows: u16,
    cwd: &PathBuf,
    shell: Option<&str>,
    _elevated: bool,
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    spawn_unix_pty(term_id, cols, rows, cwd, shell, out, registry)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
struct UnixPtyTerm {
    writer: Arc<Mutex<Option<std::fs::File>>>,
    child: Arc<Mutex<Option<std::process::Child>>>,
    process_key: usize,
    registered: Option<std::sync::mpsc::Sender<()>>,
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl TermInstance for UnixPtyTerm {
    fn process_key(&self) -> Option<usize> { Some(self.process_key) }
    fn registered(&mut self) {
        if let Some(ready) = self.registered.take() {
            let _ = ready.send(());
        }
    }

    fn write_input(&mut self, data: &[u8]) -> Result<(), String> {
        let mut writer = self.writer.lock().unwrap();
        let Some(writer) = writer.as_mut() else {
            return Err("terminal closed".into());
        };
        writer
            .write_all(data)
            .and_then(|_| writer.flush())
            .map_err(|error| format!("write to terminal: {error}"))
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        let writer = self.writer.lock().unwrap();
        if let Some(writer) = writer.as_ref() {
            set_unix_pty_size(writer, cols, rows);
        }
    }

    fn kill(&mut self) {
        self.writer.lock().unwrap().take();
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Drop for UnixPtyTerm {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn set_unix_pty_size(master: &std::fs::File, cols: u16, rows: u16) {
    use std::os::fd::AsRawFd;

    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    unsafe {
        let _ = libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size);
    }
}

/// Open a real Unix pseudo-terminal. `login_tty` on macOS and `setsid` plus
/// `TIOCSCTTY` on Linux give the shell a controlling terminal, which preserves
/// job control, interactive prompts, Ctrl+C and terminal resize events.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_unix_pty(cols: u16, rows: u16) -> std::io::Result<(std::fs::File, std::fs::File)> {
    use std::os::fd::FromRawFd;

    let mut master_fd = -1;
    let mut slave_fd = -1;
    let mut size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let result = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }

    let master = unsafe { std::fs::File::from_raw_fd(master_fd) };
    let slave = unsafe { std::fs::File::from_raw_fd(slave_fd) };
    for fd in [master_fd, slave_fd] {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } == -1
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok((master, slave))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn set_unix_controlling_tty(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;

    unsafe {
        command.pre_exec(|| {
            #[cfg(target_os = "macos")]
            let result = libc::login_tty(0);
            #[cfg(target_os = "linux")]
            let result = {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::ioctl(0, libc::TIOCSCTTY as _, 0)
            };
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            let result = libc::setsid();

            if result == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn installed_unix_shell(name: &str) -> Option<PathBuf> {
    use std::path::Path;

    let path = Path::new(name.trim());
    let shell = path.file_name()?.to_str()?;
    if !matches!(shell, "sh" | "bash" | "zsh" | "fish" | "dash" | "ash" | "ksh") {
        return None;
    }
    ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"]
        .iter()
        .map(|dir| Path::new(dir).join(shell))
        .find(|candidate| (path == Path::new(shell) || path == candidate) && candidate.is_file())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn spawn_unix_pty(
    term_id: u32,
    cols: u16,
    rows: u16,
    cwd: &PathBuf,
    shell: Option<&str>,
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    use std::process::{Command, Stdio};

    let program = shell.and_then(installed_unix_shell)
        .or_else(|| std::env::var("SHELL").ok().and_then(|s| installed_unix_shell(&s)))
        .unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            {
                PathBuf::from("/bin/zsh")
            }
            #[cfg(not(target_os = "macos"))]
            {
                PathBuf::from("/bin/sh")
            }
        });
    let label = program.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.display().to_string());
    let (master, slave) =
        open_unix_pty(cols, rows).map_err(|error| format!("open PTY: {error}"))?;
    let stdin = slave
        .try_clone()
        .map_err(|error| format!("duplicate PTY stdin: {error}"))?;
    let stdout = slave
        .try_clone()
        .map_err(|error| format!("duplicate PTY stdout: {error}"))?;
    let mut command = Command::new(&program);
    #[cfg(target_os = "macos")]
    command.args(["-l", "-i"]);
    #[cfg(not(target_os = "macos"))]
    command.args(["-i"]);
    command
        .current_dir(cwd)
        .stdin(Stdio::from(stdin))
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(slave))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor");
    #[cfg(target_os = "macos")]
    {
        if std::env::var_os("LANG").is_none() {
            command.env("LANG", "en_US.UTF-8");
        }
        if std::env::var_os("LC_CTYPE").is_none() {
            command.env("LC_CTYPE", "en_US.UTF-8");
        }
    }

    set_unix_controlling_tty(&mut command);

    let reader = master
        .try_clone()
        .map_err(|error| format!("duplicate PTY reader: {error}"))?;
    let child = command
        .spawn()
        .map_err(|error| format!("spawn terminal {}: {error}", program.display()))?;
    let writer = Arc::new(Mutex::new(Some(master)));
    let child = Arc::new(Mutex::new(Some(child)));

    std::thread::Builder::new()
        .name(format!("airhand-term-pty-{term_id}"))
        .spawn({
            let writer = writer.clone();
            let out = out.clone();
            move || {
                use std::io::ErrorKind;

                let mut reader = reader;
                let mut query_responder = VtQueryResponder::new();
                let mut buffer = [0u8; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(count) => {
                            let replies = query_responder.feed(&buffer[..count]);
                            if !replies.is_empty()
                                && let Ok(mut writer) = writer.lock()
                                && let Some(writer) = writer.as_mut()
                            {
                                let _ = writer.write_all(&replies);
                                let _ = writer.flush();
                            }
                            send_output(&out, term_id, buffer[..count].to_vec());
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                        // Unix PTY masters report EIO when the last slave closes.
                        Err(error) if error.raw_os_error() == Some(libc::EIO) => break,
                        Err(error) => {
                            warn!(term_id, %error, "PTY output reader failed");
                            break;
                        }
                    }
                }
            }
        })
        .map_err(|error| {
            if let Some(mut process) = child.lock().unwrap().take() {
                let _ = process.kill();
                let _ = process.wait();
            }
            format!("start PTY output reader: {error}")
        })?;

    let wait_child = child.clone();
    let process_key = Arc::as_ptr(&child) as usize;
    let (registered, ready) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name(format!("airhand-term-wait-{term_id}"))
        .spawn(move || {
            // Even a shell which exits during startup must be registered before it is removed.
            if ready.recv().is_err() { return; }
            loop {
                let code = {
                    let mut slot = wait_child.lock().unwrap();
                    match slot.as_mut() {
                        Some(process) => match process.try_wait() {
                            Ok(Some(status)) => {
                                slot.take();
                                Some(status.code())
                            }
                            Ok(None) => None,
                            Err(_) => {
                                slot.take();
                                Some(None)
                            }
                        },
                        None => return,
                    }
                };
                if let Some(code) = code {
                    let mut registry = registry.lock().unwrap();
                    let is_current = registry.get(&term_id).and_then(|term| term.process_key())
                        == Some(process_key);
                    if is_current {
                        registry.remove(&term_id);
                    }
                    drop(registry);
                    if is_current {
                        let _ = out.send(&HostMsg::Term(TermHost::Exited { term_id, code }));
                    }
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        })
        .map_err(|error| {
            if let Some(mut process) = child.lock().unwrap().take() {
                let _ = process.kill();
                let _ = process.wait();
            }
            format!("start PTY process monitor: {error}")
        })?;

    Ok((Box::new(UnixPtyTerm { writer, child, process_key, registered: Some(registered) }), label))
}

// ───────────────────────────── Windows 管道回退终端 ─────────────────────────────

#[cfg(windows)]
struct PipedTerm {
    stdin: Option<std::process::ChildStdin>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

#[cfg(windows)]
impl TermInstance for PipedTerm {
    fn write_input(&mut self, data: &[u8]) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("terminal stdin closed".into());
        };
        // 管道模式下将 `\r` 转为 `\n` 便于 cmd/powershell/sh 立即执行
        let normalized: Vec<u8> = data
            .iter()
            .copied()
            .map(|b| if b == b'\r' { b'\n' } else { b })
            .collect();
        stdin
            .write_all(&normalized)
            .and_then(|_| stdin.flush())
            .map_err(|e| e.to_string())
    }

    fn resize(&mut self, _cols: u16, _rows: u16) {}

    fn kill(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(windows)]
fn spawn_piped_shell(
    term_id: u32,
    cwd: &PathBuf,
    shell: Option<&str>,
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    use std::process::{Command, Stdio};

    #[cfg(windows)]
    let (program, args, label): (String, Vec<&str>, String) = match shell
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("cmd") => (
            "cmd.exe".into(),
            vec!["/K", "chcp 65001 >nul"],
            "cmd.exe".into(),
        ),
        _ => (
            "powershell.exe".into(),
            vec![
                "-NoLogo",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-NoExit",
                "-Command",
                "[Console]::InputEncoding=[Text.UTF8Encoding]::new($false);[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)",
            ],
            "PowerShell".into(),
        ),
    };

    #[cfg(not(windows))]
    let (program, args, label): (String, Vec<&str>, String) = {
        let sh = shell
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| std::env::var("SHELL").ok())
            .unwrap_or_else(|| "/bin/sh".to_string());
        let name = std::path::Path::new(&sh)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| sh.clone());
        (sh, vec!["-i"], name)
    };

    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Some(home) = super::fs::active_user_home_dir() {
            cmd.env("USERPROFILE", &home).env("HOME", &home);
        }
    }

    let mut child = cmd.spawn().map_err(|e| format!("spawn {program}: {e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let child_arc = Arc::new(Mutex::new(Some(child)));

    if let Some(mut r) = stdout {
        let out_c = out.clone();
        let _ = std::thread::Builder::new()
            .name(format!("airhand-term-out-{term_id}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    send_output(&out_c, term_id, buf[..n].to_vec());
                }
            });
    }
    if let Some(mut r) = stderr {
        let out_c = out.clone();
        let _ = std::thread::Builder::new()
            .name(format!("airhand-term-err-{term_id}"))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                while let Ok(n) = r.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    send_output(&out_c, term_id, buf[..n].to_vec());
                }
            });
    }

    let waiter_child = child_arc.clone();
    let _ = std::thread::Builder::new()
        .name(format!("airhand-term-wait-{term_id}"))
        .spawn(move || {
            loop {
                let status = {
                    let mut guard = waiter_child.lock().unwrap();
                    match guard.as_mut() {
                        Some(c) => match c.try_wait() {
                            Ok(Some(st)) => {
                                *guard = None;
                                Some(st.code())
                            }
                            Ok(None) => None,
                            Err(_) => {
                                *guard = None;
                                Some(None)
                            }
                        },
                        None => return,
                    }
                };
                if let Some(code) = status {
                    registry.lock().unwrap().remove(&term_id);
                    let _ = out.send(&HostMsg::Term(TermHost::Exited { term_id, code }));
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        });

    Ok((
        Box::new(PipedTerm {
            stdin,
            child: child_arc,
        }),
        label,
    ))
}

/// 检测 ConPTY 输出中的标准终端能力查询（如 `codex` / `claude` / `crossterm` 启动时发送的
/// `ESC[6n` 光标查询、`ESC[c` 设备属性、`ESC[?u` Kitty 键盘协议、`ESC]11;?` 背景色查询），
/// 立即生成规范应答写回 PTY stdin，避免交互式 TUI CLI 启动时等待终端应答超时失败。
struct VtQueryResponder {
    tail: Vec<u8>,
}

impl VtQueryResponder {
    fn new() -> Self {
        Self { tail: Vec::new() }
    }

    fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(self.tail.len() + chunk.len());
        buf.extend_from_slice(&self.tail);
        buf.extend_from_slice(chunk);

        let mut replies = Vec::new();
        let mut i = 0;
        let len = buf.len();
        let mut consumed = 0;

        while i < len {
            if buf[i] != 0x1b {
                i += 1;
                consumed = i;
                continue;
            }
            if i + 1 >= len {
                break; // 不完整，留到下一个分片
            }
            match buf[i + 1] {
                b'[' => {
                    // CSI: ESC [ params final_byte (0x40..=0x7E)
                    let mut j = i + 2;
                    while j < len && !(0x40..=0x7E).contains(&buf[j]) {
                        j += 1;
                    }
                    if j >= len {
                        // 超长未闭合则丢弃防止无限堆积
                        if len - i > 32 {
                            i += 2;
                            consumed = i;
                            continue;
                        }
                        break;
                    }
                    let seq = &buf[i + 2..=j];
                    match seq {
                        b"6n" => replies.extend_from_slice(b"\x1b[1;1R"),
                        b"5n" => replies.extend_from_slice(b"\x1b[0n"),
                        b"c" | b"0c" => replies.extend_from_slice(b"\x1b[?62;c"),
                        b">c" | b">0c" => replies.extend_from_slice(b"\x1b[>0;10;1c"),
                        b"?u" => replies.extend_from_slice(b"\x1b[?0u"),
                        _ => {}
                    }
                    i = j + 1;
                    consumed = i;
                }
                b']' => {
                    // OSC: ESC ] ... (BEL 或 ESC \)
                    let mut j = i + 2;
                    let mut end = None;
                    while j < len {
                        if buf[j] == 0x07 {
                            end = Some(j + 1);
                            break;
                        }
                        if buf[j] == 0x1b && j + 1 < len && buf[j + 1] == b'\\' {
                            end = Some(j + 2);
                            break;
                        }
                        j += 1;
                    }
                    let Some(next_i) = end else {
                        if len - i > 64 {
                            i += 2;
                            consumed = i;
                            continue;
                        }
                        break;
                    };
                    let body = &buf[i + 2..j];
                    if body == b"11;?" {
                        replies.extend_from_slice(b"\x1b]11;rgb:0d0d/1111/1717\x07");
                    } else if body == b"10;?" {
                        replies.extend_from_slice(b"\x1b]10;rgb:e6e6/eded/f3f3\x07");
                    }
                    i = next_i;
                    consumed = i;
                }
                _ => {
                    i += 2;
                    consumed = i;
                }
            }
        }

        self.tail.clear();
        if consumed < len {
            self.tail.extend_from_slice(&buf[consumed..]);
        }
        replies
    }
}

/// Windows 服务（`--agent`）以真实登录用户身份启动的 ConPTY 代理子进程入口。
/// 命令行：`airhand.exe --pty-helper --cols <N> --rows <N> --shell <powershell|cmd>`
#[cfg(windows)]
pub fn pty_helper_cli() -> Option<i32> {
    win_conpty::pty_helper_cli()
}

// ───────────────────────────── Windows 原生 ConPTY ─────────────────────────────

#[cfg(windows)]
mod win_conpty {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::ptr::null;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HLOCAL, HMODULE,
        INVALID_HANDLE_VALUE, LUID, LocalFree,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, PSECURITY_DESCRIPTOR, SE_PRIVILEGE_ENABLED,
        SECURITY_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_GENERIC_READ,
        FILE_SHARE_NONE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, OPEN_EXISTING,
        PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND, SYNCHRONIZE,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Pipes::{
        CreateNamedPipeW, CreatePipe, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ConnectNamedPipe(h_named_pipe: HANDLE, lp_overlapped: *mut c_void) -> i32;
    }
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessW,
        DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
        GetCurrentProcessId, GetExitCodeProcess, InitializeProcThreadAttributeList,
        LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOEXW,
        STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
    };
    use windows::core::{HSTRING, PCSTR, PCWSTR, PWSTR};

    const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    /// 与 `winsvc::ipc` 一致的命名管道 SDDL：SYSTEM/管理员/创建者完全控制，交互登录用户（IU）可读写且无法抢注同名实例
    const PTY_PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x12019b;;;IU)";
    static PIPE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

    // --agent <-> --pty-helper 二进制帧协议（[kind: u8][len: u32 LE][payload]）
    const H2P_INPUT: u8 = 1;
    const H2P_RESIZE: u8 = 2;
    const H2P_CLOSE: u8 = 3;
    const P2H_OUTPUT: u8 = 1;
    const P2H_READY: u8 = 2;
    const P2H_EXITED: u8 = 3;
    const P2H_ERROR: u8 = 4;
    const MAX_HELPER_FRAME: usize = 512 * 1024;

    fn write_frame<W: Write>(w: &mut W, kind: u8, payload: &[u8]) -> std::io::Result<()> {
        let mut hdr = [0u8; 5];
        hdr[0] = kind;
        hdr[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        w.write_all(&hdr)?;
        if !payload.is_empty() {
            w.write_all(payload)?;
        }
        w.flush()
    }

    fn read_frame<R: Read>(r: &mut R) -> std::io::Result<Option<(u8, Vec<u8>)>> {
        let mut hdr = [0u8; 5];
        let mut got = 0usize;
        while got < 5 {
            let n = r.read(&mut hdr[got..])?;
            if n == 0 {
                return Ok(None);
            }
            got += n;
        }
        let kind = hdr[0];
        let len = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if len > MAX_HELPER_FRAME {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "helper frame too large",
            ));
        }
        let mut buf = vec![0u8; len];
        if len > 0 {
            r.read_exact(&mut buf)?;
        }
        Ok(Some((kind, buf)))
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    type HPCON = isize;
    type CreatePseudoConsoleFn =
        unsafe extern "system" fn(Coord, HANDLE, HANDLE, u32, *mut HPCON) -> i32;
    type ResizePseudoConsoleFn = unsafe extern "system" fn(HPCON, Coord) -> i32;
    type ClosePseudoConsoleFn = unsafe extern "system" fn(HPCON);

    struct ConPtyApi {
        create: CreatePseudoConsoleFn,
        resize: ResizePseudoConsoleFn,
        close: ClosePseudoConsoleFn,
    }

    unsafe fn load_conpty_api() -> Result<ConPtyApi, String> {
        let k32_name: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let hmod: HMODULE = unsafe { GetModuleHandleW(PCWSTR(k32_name.as_ptr())) }
            .map_err(|e| format!("GetModuleHandleW kernel32: {e}"))?;
        let c = unsafe { GetProcAddress(hmod, PCSTR(b"CreatePseudoConsole\0".as_ptr())) }
            .ok_or("CreatePseudoConsole not found")?;
        let r = unsafe { GetProcAddress(hmod, PCSTR(b"ResizePseudoConsole\0".as_ptr())) }
            .ok_or("ResizePseudoConsole not found")?;
        let x = unsafe { GetProcAddress(hmod, PCSTR(b"ClosePseudoConsole\0".as_ptr())) }
            .ok_or("ClosePseudoConsole not found")?;
        Ok(ConPtyApi {
            create: unsafe { std::mem::transmute(c) },
            resize: unsafe { std::mem::transmute(r) },
            close: unsafe { std::mem::transmute(x) },
        })
    }

    struct ConPtyTerm {
        hpcon: HPCON,
        resize_fn: ResizePseudoConsoleFn,
        close_fn: ClosePseudoConsoleFn,
        in_write: Arc<Mutex<Option<std::fs::File>>>,
        process: HANDLE,
        closed: bool,
    }

    // Win32 HANDLE / HPCON 仅由 TermManager Mutex 串行访问，可安全跨线程传递
    unsafe impl Send for ConPtyTerm {}

    impl TermInstance for ConPtyTerm {
        fn write_input(&mut self, data: &[u8]) -> Result<(), String> {
            let mut guard = self.in_write.lock().unwrap();
            let Some(writer) = guard.as_mut() else {
                return Err("terminal closed".into());
            };
            writer
                .write_all(data)
                .and_then(|_| writer.flush())
                .map_err(|e| format!("write: {e}"))
        }

        fn resize(&mut self, cols: u16, rows: u16) {
            if self.closed || self.hpcon == 0 {
                return;
            }
            let coord = Coord {
                x: cols.min(i16::MAX as u16) as i16,
                y: rows.min(i16::MAX as u16) as i16,
            };
            unsafe {
                let _ = (self.resize_fn)(self.hpcon, coord);
            }
        }

        fn kill(&mut self) {
            if self.closed {
                return;
            }
            self.closed = true;
            self.in_write.lock().unwrap().take();
            unsafe {
                if self.hpcon != 0 {
                    (self.close_fn)(self.hpcon);
                    self.hpcon = 0;
                }
                if self.process != INVALID_HANDLE_VALUE {
                    let _ = TerminateProcess(self.process, 0);
                    let _ = CloseHandle(self.process);
                    self.process = INVALID_HANDLE_VALUE;
                }
            }
        }
    }

    impl Drop for ConPtyTerm {
        fn drop(&mut self) {
            self.kill();
        }
    }

    fn to_wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// 为子进程准备带有 `TERM=xterm-256color` 与 `COLORTERM=truecolor` 的 Unicode 环境块
    fn local_env_with_term_defaults() -> Vec<u16> {
        let mut entries: Vec<String> = std::env::vars().map(|(k, v)| format!("{k}={v}")).collect();
        let has_term = entries.iter().any(|e| {
            e.split_once('=')
                .map(|(k, _)| k.eq_ignore_ascii_case("TERM"))
                .unwrap_or(false)
        });
        let has_colorterm = entries.iter().any(|e| {
            e.split_once('=')
                .map(|(k, _)| k.eq_ignore_ascii_case("COLORTERM"))
                .unwrap_or(false)
        });
        if !has_term {
            entries.push("TERM=xterm-256color".into());
        }
        if !has_colorterm {
            entries.push("COLORTERM=truecolor".into());
        }
        entries.sort_by(|a, b| {
            let key = |s: &str| {
                let split_at = if s.starts_with('=') {
                    s[1..].find('=').map(|i| i + 1)
                } else {
                    s.find('=')
                };
                split_at.map(|i| &s[..i]).unwrap_or(s).to_ascii_uppercase()
            };
            key(a).cmp(&key(b))
        });
        let mut out_env = Vec::new();
        for e in entries {
            out_env.extend(e.encode_utf16());
            out_env.push(0);
        }
        out_env.push(0);
        out_env
    }

    struct RawConPty {
        hpcon: HPCON,
        resize_fn: ResizePseudoConsoleFn,
        close_fn: ClosePseudoConsoleFn,
        in_write: Arc<Mutex<Option<std::fs::File>>>,
        out_read: Option<std::fs::File>,
        process: HANDLE,
        label: String,
    }

    /// 在当前进程令牌下创建原生 ConPTY 与 Shell 子进程（保证 `conhost.exe` 与子进程令牌 100% 一致）。
    fn create_local_conpty(
        cols: u16,
        rows: u16,
        cwd: &PathBuf,
        shell: Option<&str>,
        override_env: Option<*const c_void>,
    ) -> Result<RawConPty, String> {
        let api = unsafe { load_conpty_api()? };

        let mut pty_in_read = HANDLE::default();
        let mut pty_in_write = HANDLE::default();
        let mut pty_out_read = HANDLE::default();
        let mut pty_out_write = HANDLE::default();
        let mut hpcon: HPCON = 0;

        let coord = Coord {
            x: cols.min(i16::MAX as u16) as i16,
            y: rows.min(i16::MAX as u16) as i16,
        };

        unsafe {
            CreatePipe(&mut pty_in_read, &mut pty_in_write, None, 0)
                .map_err(|e| format!("CreatePipe in: {e}"))?;
            if let Err(e) = CreatePipe(&mut pty_out_read, &mut pty_out_write, None, 0) {
                let _ = CloseHandle(pty_in_read);
                let _ = CloseHandle(pty_in_write);
                return Err(format!("CreatePipe out: {e}"));
            }
        }
        let hr = unsafe { (api.create)(coord, pty_in_read, pty_out_write, 0, &mut hpcon) };
        unsafe {
            let _ = CloseHandle(pty_in_read);
            let _ = CloseHandle(pty_out_write);
        }
        if hr != 0 || hpcon == 0 {
            unsafe {
                let _ = CloseHandle(pty_in_write);
                let _ = CloseHandle(pty_out_read);
            }
            return Err(format!("CreatePseudoConsole HRESULT=0x{hr:08x}"));
        }

        let mut attr_size: usize = 0;
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut attr_size);
        }
        let mut attr_buf = vec![0u8; attr_size.max(64)];
        let attr_list = LPPROC_THREAD_ATTRIBUTE_LIST(attr_buf.as_mut_ptr() as *mut c_void);
        if let Err(e) =
            unsafe { InitializeProcThreadAttributeList(Some(attr_list), 1, None, &mut attr_size) }
        {
            unsafe {
                (api.close)(hpcon);
                let _ = CloseHandle(pty_in_write);
                let _ = CloseHandle(pty_out_read);
            }
            return Err(format!("InitializeProcThreadAttributeList: {e}"));
        }

        if let Err(e) = unsafe {
            UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                Some(hpcon as *const c_void),
                std::mem::size_of::<HPCON>(),
                None,
                None,
            )
        } {
            unsafe {
                DeleteProcThreadAttributeList(attr_list);
                (api.close)(hpcon);
                let _ = CloseHandle(pty_in_write);
                let _ = CloseHandle(pty_out_read);
            }
            return Err(format!("UpdateProcThreadAttribute: {e}"));
        }

        let mut si: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags =
            windows::Win32::System::Threading::STARTUPINFOW_FLAGS(STARTF_USESTDHANDLES);
        si.lpAttributeList = attr_list;

        let (cmdline, label): (String, String) = match shell.map(str::to_lowercase).as_deref() {
            Some("cmd") => ("cmd.exe /K chcp 65001 >nul".into(), "cmd.exe".into()),
            _ => (
                "powershell.exe -NoLogo -ExecutionPolicy Bypass".into(),
                "PowerShell".into(),
            ),
        };
        let mut cmd_w: Vec<u16> = cmdline.encode_utf16().chain(std::iter::once(0)).collect();
        let cwd_w = to_wide(cwd.as_os_str());
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

        let local_env = if override_env.is_none() {
            Some(local_env_with_term_defaults())
        } else {
            None
        };
        let env_ptr =
            override_env.or_else(|| local_env.as_ref().map(|v| v.as_ptr() as *const c_void));

        let created = unsafe {
            CreateProcessW(
                PCWSTR(null()),
                Some(PWSTR(cmd_w.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                env_ptr,
                PCWSTR(cwd_w.as_ptr()),
                &si.StartupInfo,
                &mut pi,
            )
        };
        unsafe {
            DeleteProcThreadAttributeList(attr_list);
        }
        if let Err(e) = created {
            unsafe {
                (api.close)(hpcon);
                let _ = CloseHandle(pty_in_write);
                let _ = CloseHandle(pty_out_read);
            }
            return Err(format!("CreateProcessW ({cmdline}): {e}"));
        }
        unsafe {
            let _ = CloseHandle(pi.hThread);
        }

        let out_read_file = unsafe { std::fs::File::from_raw_handle(pty_out_read.0) };
        let in_write_file = Arc::new(Mutex::new(Some(unsafe {
            std::fs::File::from_raw_handle(pty_in_write.0)
        })));

        Ok(RawConPty {
            hpcon,
            resize_fn: api.resize,
            close_fn: api.close,
            in_write: in_write_file,
            out_read: Some(out_read_file),
            process: pi.hProcess,
            label,
        })
    }

    fn spawn_conpty_current_token(
        term_id: u32,
        cols: u16,
        rows: u16,
        cwd: &PathBuf,
        shell: Option<&str>,
        out: Outbox,
        registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
        override_env: Option<*const c_void>,
    ) -> Result<(Box<dyn TermInstance>, String), String> {
        let mut raw = create_local_conpty(cols, rows, cwd, shell, override_env)?;
        let out_read_file = raw.out_read.take().unwrap();
        let in_write_reader = raw.in_write.clone();
        let proc_raw = raw.process.0 as usize;

        let _ = std::thread::Builder::new()
            .name(format!("airhand-conpty-read-{term_id}"))
            .spawn(move || {
                let mut reader = out_read_file;
                let mut responder = VtQueryResponder::new();
                let mut buf = [0u8; 8192];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let slice = &buf[..n];
                    let replies = responder.feed(slice);
                    if !replies.is_empty() {
                        if let Ok(mut guard) = in_write_reader.lock() {
                            if let Some(writer) = guard.as_mut() {
                                let _ = writer.write_all(&replies);
                                let _ = writer.flush();
                            }
                        }
                    }
                    send_output(&out, term_id, slice.to_vec());
                }
                drop(reader);
                let h_proc = HANDLE(proc_raw as *mut c_void);
                let code = unsafe {
                    let _ = WaitForSingleObject(h_proc, 500);
                    let mut exit_code = 0u32;
                    if GetExitCodeProcess(h_proc, &mut exit_code).is_ok() {
                        Some(exit_code as i32)
                    } else {
                        None
                    }
                };
                registry.lock().unwrap().remove(&term_id);
                let _ = out.send(&HostMsg::Term(TermHost::Exited { term_id, code }));
            });

        Ok((
            Box::new(ConPtyTerm {
                hpcon: raw.hpcon,
                resize_fn: raw.resize_fn,
                close_fn: raw.close_fn,
                in_write: raw.in_write,
                process: raw.process,
                closed: false,
            }),
            raw.label,
        ))
    }

    // ───────── 用户态 --pty-helper 子进程（解决 SYSTEM 服务与用户进程 ConPTY 令牌隔离） ─────────

    pub(crate) fn run_pty_helper_io<R, W>(
        cols: u16,
        rows: u16,
        cwd: &PathBuf,
        shell: Option<&str>,
        mut parent_in: R,
        parent_out: W,
    ) -> i32
    where
        R: Read,
        W: Write + Send + 'static,
    {
        let parent_out = Arc::new(Mutex::new(parent_out));
        let mut raw = match create_local_conpty(cols, rows, cwd, shell, None) {
            Ok(r) => r,
            Err(e) => {
                if let Ok(mut w) = parent_out.lock() {
                    let _ = write_frame(&mut *w, P2H_ERROR, e.as_bytes());
                }
                return 1;
            }
        };

        if let Ok(mut w) = parent_out.lock() {
            if write_frame(&mut *w, P2H_READY, raw.label.as_bytes()).is_err() {
                unsafe {
                    (raw.close_fn)(raw.hpcon);
                    let _ = TerminateProcess(raw.process, 0);
                    let _ = CloseHandle(raw.process);
                }
                return 1;
            }
        }

        let out_read_file = raw.out_read.take().unwrap();
        let in_write_reader = raw.in_write.clone();
        let parent_out_reader = parent_out.clone();
        let proc_raw = raw.process.0 as usize;

        let reader_thread = std::thread::spawn(move || {
            let mut reader = out_read_file;
            let mut responder = VtQueryResponder::new();
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let slice = &buf[..n];
                let replies = responder.feed(slice);
                if !replies.is_empty() {
                    if let Ok(mut guard) = in_write_reader.lock() {
                        if let Some(writer) = guard.as_mut() {
                            let _ = writer.write_all(&replies);
                            let _ = writer.flush();
                        }
                    }
                }
                if let Ok(mut w) = parent_out_reader.lock() {
                    if write_frame(&mut *w, P2H_OUTPUT, slice).is_err() {
                        break;
                    }
                }
            }
            drop(reader);
            let h_proc = HANDLE(proc_raw as *mut c_void);
            let code_bytes: Vec<u8> = unsafe {
                let _ = WaitForSingleObject(h_proc, 500);
                let mut exit_code = 0u32;
                if GetExitCodeProcess(h_proc, &mut exit_code).is_ok() {
                    (exit_code as i32).to_le_bytes().to_vec()
                } else {
                    Vec::new()
                }
            };
            if let Ok(mut w) = parent_out_reader.lock() {
                let _ = write_frame(&mut *w, P2H_EXITED, &code_bytes);
            }
        });

        let mut term = ConPtyTerm {
            hpcon: raw.hpcon,
            resize_fn: raw.resize_fn,
            close_fn: raw.close_fn,
            in_write: raw.in_write,
            process: raw.process,
            closed: false,
        };

        while let Ok(Some((kind, payload))) = read_frame(&mut parent_in) {
            match kind {
                H2P_INPUT => {
                    let _ = term.write_input(&payload);
                }
                H2P_RESIZE if payload.len() >= 4 => {
                    let c = u16::from_le_bytes([payload[0], payload[1]]);
                    let r = u16::from_le_bytes([payload[2], payload[3]]);
                    term.resize(c, r);
                }
                H2P_CLOSE => break,
                _ => {}
            }
        }

        term.kill();
        let _ = reader_thread.join();
        0
    }

    /// 为 `--pty-helper` 客户端打开一对单向命名管道（`-in` 只读，`-out` 只写），彻底避免跨令牌匿名管道继承和 `LineWriter` 缓冲干扰。
    pub(crate) fn open_pty_helper_pipes(
        base: &str,
    ) -> Result<(std::fs::File, std::fs::File), String> {
        let in_name = format!("{base}-in");
        let out_name = format!("{base}-out");
        let open_with_retry = |name: &str, access: u32| -> Result<std::fs::File, String> {
            let mut last_err = String::new();
            for _ in 0..20 {
                match unsafe {
                    CreateFileW(
                        &HSTRING::from(name),
                        access,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        None,
                    )
                } {
                    Ok(h) if !h.is_invalid() => {
                        return Ok(unsafe { std::fs::File::from_raw_handle(h.0) });
                    }
                    Ok(_) => last_err = "invalid pipe handle".into(),
                    Err(e) => last_err = e.to_string(),
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(format!("CreateFileW({name}): {last_err}"))
        };
        let in_file = open_with_retry(&in_name, FILE_GENERIC_READ.0)?;
        let out_file = open_with_retry(
            &out_name,
            FILE_WRITE_DATA.0 | FILE_WRITE_ATTRIBUTES.0 | SYNCHRONIZE.0,
        )?;
        Ok((in_file, out_file))
    }

    pub fn pty_helper_cli() -> Option<i32> {
        let args: Vec<String> = std::env::args().collect();
        if !args.iter().any(|a| a == "--pty-helper") {
            return None;
        }
        let get_arg = |name: &str| -> Option<String> {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let cols = get_arg("--cols")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(84)
            .clamp(20, 400);
        let rows = get_arg("--rows")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(28)
            .clamp(5, 200);
        let shell = get_arg("--shell").filter(|s| !s.is_empty());
        let pipe_base = get_arg("--pipe").filter(|s| !s.is_empty());
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        if let Some(base) = pipe_base {
            let Ok((in_file, out_file)) = open_pty_helper_pipes(&base) else {
                return Some(2);
            };
            return Some(run_pty_helper_io(
                cols,
                rows,
                &cwd,
                shell.as_deref(),
                in_file,
                out_file,
            ));
        }
        Some(run_pty_helper_io(
            cols,
            rows,
            &cwd,
            shell.as_deref(),
            std::io::stdin(),
            std::io::stdout(),
        ))
    }

    struct HelperPtyTerm {
        to_helper: Option<std::fs::File>,
        process: HANDLE,
        closed: bool,
    }

    unsafe impl Send for HelperPtyTerm {}

    impl TermInstance for HelperPtyTerm {
        fn write_input(&mut self, data: &[u8]) -> Result<(), String> {
            let Some(w) = self.to_helper.as_mut() else {
                return Err("terminal helper closed".into());
            };
            write_frame(w, H2P_INPUT, data).map_err(|e| format!("helper write: {e}"))
        }

        fn resize(&mut self, cols: u16, rows: u16) {
            if let Some(w) = self.to_helper.as_mut() {
                let mut payload = [0u8; 4];
                payload[0..2].copy_from_slice(&cols.to_le_bytes());
                payload[2..4].copy_from_slice(&rows.to_le_bytes());
                let _ = write_frame(w, H2P_RESIZE, &payload);
            }
        }

        fn kill(&mut self) {
            if self.closed {
                return;
            }
            self.closed = true;
            if let Some(mut w) = self.to_helper.take() {
                let _ = write_frame(&mut w, H2P_CLOSE, &[]);
            }
            unsafe {
                if self.process != INVALID_HANDLE_VALUE && !self.process.0.is_null() {
                    let _ = WaitForSingleObject(self.process, 400);
                    let _ = TerminateProcess(self.process, 0);
                    let _ = CloseHandle(self.process);
                    self.process = INVALID_HANDLE_VALUE;
                }
            }
        }
    }

    impl Drop for HelperPtyTerm {
        fn drop(&mut self) {
            self.kill();
        }
    }

    /// 显式在当前进程令牌中启用指定权限（如 `SeAssignPrimaryTokenPrivilege` / `SeIncreaseQuotaPrivilege`），
    /// 避免 `--agent` 复制令牌中相关特权默认处于禁用态导致 `CreateProcessAsUserW` 返回 1314。
    fn enable_process_privilege(name: &str) {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .is_err()
            {
                return;
            }
            let mut luid = LUID::default();
            if LookupPrivilegeValueW(PCWSTR::null(), &HSTRING::from(name), &mut luid).is_ok() {
                let mut tp = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    ..Default::default()
                };
                tp.Privileges[0].Luid = luid;
                tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
                let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
            }
            let _ = CloseHandle(token);
        }
    }

    /// 创建一对单向命名管道（`{base}-in` 供父写子读，`{base}-out` 供子写父读），使用与 `winsvc::ipc` 相同的 SDDL。
    pub(crate) fn create_pty_pipe_pair(base: &str) -> Result<(HANDLE, HANDLE), String> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(PTY_PIPE_SDDL),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| format!("ConvertSDDL: {e}"))?;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let in_name = format!("{base}-in");
        let out_name = format!("{base}-out");
        let pipe_in = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(in_name.as_str()),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                Some(&sa),
            )
        };
        if pipe_in.is_invalid() {
            unsafe {
                LocalFree(Some(HLOCAL(sd.0)));
            }
            return Err(format!("CreateNamedPipeW({in_name}) failed"));
        }
        let pipe_out = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(out_name.as_str()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                0,
                Some(&sa),
            )
        };
        unsafe {
            LocalFree(Some(HLOCAL(sd.0)));
        }
        if pipe_out.is_invalid() {
            unsafe {
                let _ = CloseHandle(pipe_in);
            }
            return Err(format!("CreateNamedPipeW({out_name}) failed"));
        }
        Ok((pipe_in, pipe_out))
    }

    pub(crate) fn connect_single_pipe(
        handle: HANDLE,
        expected_pid: Option<u32>,
    ) -> Result<(), String> {
        let ok = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_PIPE_CONNECTED {
                return Err(format!("ConnectNamedPipe: code {}", err.0));
            }
        }
        if let Some(pid) = expected_pid {
            let mut client_pid = 0u32;
            if unsafe { GetNamedPipeClientProcessId(handle, &mut client_pid) }.is_ok()
                && client_pid != pid
            {
                return Err(format!(
                    "unexpected pipe client pid {client_pid} (expected {pid})"
                ));
            }
        }
        Ok(())
    }

    fn poke_pipe_to_unblock(name: &str, access: u32) {
        if let Ok(h) = unsafe {
            CreateFileW(
                &HSTRING::from(name),
                access,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        } {
            if !h.is_invalid() {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
    }

    fn spawn_via_user_helper(
        term_id: u32,
        cols: u16,
        rows: u16,
        cwd: &PathBuf,
        shell: Option<&str>,
        out: Outbox,
        registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
        token: HANDLE,
        env_ptr: *const c_void,
    ) -> Result<(Box<dyn TermInstance>, String), String> {
        enable_process_privilege("SeAssignPrimaryTokenPrivilege");
        enable_process_privilege("SeIncreaseQuotaPrivilege");

        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let seq = PIPE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let pipe_base = format!(r"\\.\pipe\airhand-pty-{}-{term_id}-{seq}", unsafe {
            GetCurrentProcessId()
        });
        let (pipe_in, pipe_out) = create_pty_pipe_pair(&pipe_base)?;

        let mut desktop: Vec<u16> = "winsta0\\default".encode_utf16().chain([0]).collect();
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };

        let sh_arg = shell.unwrap_or("powershell");
        let cmdline = format!(
            "\"{}\" --pty-helper --pipe {} --cols {} --rows {} --shell {}",
            exe.display(),
            pipe_base,
            cols,
            rows,
            sh_arg
        );
        let mut cmd_w: Vec<u16> = cmdline.encode_utf16().chain([0]).collect();
        let cwd_w = to_wide(cwd.as_os_str());
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

        let created = unsafe {
            CreateProcessAsUserW(
                Some(token),
                &HSTRING::from(exe.as_os_str()),
                Some(PWSTR(cmd_w.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                Some(env_ptr),
                PCWSTR(cwd_w.as_ptr()),
                &si,
                &mut pi,
            )
        };
        if let Err(e) = created {
            unsafe {
                let _ = CloseHandle(pipe_in);
                let _ = CloseHandle(pipe_out);
            }
            return Err(format!("CreateProcessAsUserW helper: {e}"));
        }
        unsafe {
            let _ = CloseHandle(pi.hThread);
        }

        // 在后台线程执行管道连接 + READY 首帧握手，带严格 5 秒超时，绝不挂死
        let child_pid = pi.dwProcessId;
        let pipe_in_raw = pipe_in.0 as usize;
        let pipe_out_raw = pipe_out.0 as usize;
        let (tx, rx) = std::sync::mpsc::sync_channel::<
            Result<(std::fs::File, std::fs::File, String), String>,
        >(1);

        let _ = std::thread::Builder::new()
            .name(format!("airhand-pty-handshake-{term_id}"))
            .spawn(move || {
                // 立即由 File 接管句柄所有权，确保任何错误/超时路径都能自动 CloseHandle 不泄漏
                let to_helper =
                    unsafe { std::fs::File::from_raw_handle(pipe_in_raw as *mut c_void) };
                let mut from_helper =
                    unsafe { std::fs::File::from_raw_handle(pipe_out_raw as *mut c_void) };
                let res = (|| -> Result<(std::fs::File, std::fs::File, String), String> {
                    use std::os::windows::io::AsRawHandle;
                    connect_single_pipe(HANDLE(to_helper.as_raw_handle()), Some(child_pid))?;
                    connect_single_pipe(HANDLE(from_helper.as_raw_handle()), Some(child_pid))?;
                    match read_frame(&mut from_helper) {
                        Ok(Some((P2H_READY, payload))) => {
                            let label = String::from_utf8_lossy(&payload).to_string();
                            Ok((to_helper, from_helper, label))
                        }
                        Ok(Some((P2H_ERROR, payload))) => Err(format!(
                            "pty-helper error: {}",
                            String::from_utf8_lossy(&payload)
                        )),
                        other => Err(format!("pty-helper handshake failed: {other:?}")),
                    }
                })();
                let _ = tx.send(res);
            });

        // 轮询等待握手结果，同时监控 helper 进程是否提前异常退出，做到毫秒级失败回退
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let handshake = loop {
            match rx.recv_timeout(std::time::Duration::from_millis(80)) {
                Ok(res) => break res,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("pty-helper handshake thread aborted".into());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let exited = unsafe { WaitForSingleObject(pi.hProcess, 0) }
                        == windows::Win32::Foundation::WAIT_OBJECT_0;
                    if exited {
                        // 再给管道缓冲 100ms 读完可能的 P2H_ERROR 帧
                        if let Ok(res) = rx.recv_timeout(std::time::Duration::from_millis(100)) {
                            break res;
                        }
                        let mut code = 0u32;
                        unsafe {
                            let _ = GetExitCodeProcess(pi.hProcess, &mut code);
                        }
                        break Err(format!("pty-helper exited early (code 0x{code:08x})"));
                    }
                    if std::time::Instant::now() >= deadline {
                        break Err("pty-helper handshake timed out (5s)".into());
                    }
                }
            }
        };

        let (to_helper, from_helper, label) = match handshake {
            Ok(v) => v,
            Err(err) => {
                unsafe {
                    let _ = TerminateProcess(pi.hProcess, 0);
                    let _ = CloseHandle(pi.hProcess);
                }
                // 唤醒可能正阻塞在 ConnectNamedPipe 的握手线程，防止句柄与线程泄漏
                poke_pipe_to_unblock(&format!("{pipe_base}-in"), FILE_GENERIC_READ.0);
                poke_pipe_to_unblock(
                    &format!("{pipe_base}-out"),
                    FILE_WRITE_DATA.0 | FILE_WRITE_ATTRIBUTES.0 | SYNCHRONIZE.0,
                );
                return Err(err);
            }
        };

        let _ = std::thread::Builder::new()
            .name(format!("airhand-pty-helper-read-{term_id}"))
            .spawn(move || {
                let mut reader = from_helper;
                let mut exit_code: Option<i32> = None;
                while let Ok(Some((kind, payload))) = read_frame(&mut reader) {
                    match kind {
                        P2H_OUTPUT => send_output(&out, term_id, payload),
                        P2H_EXITED => {
                            if payload.len() >= 4 {
                                exit_code = Some(i32::from_le_bytes([
                                    payload[0], payload[1], payload[2], payload[3],
                                ]));
                            }
                            break;
                        }
                        P2H_ERROR => {
                            let msg = String::from_utf8_lossy(&payload).to_string();
                            let _ = out.send(&HostMsg::Term(TermHost::Error {
                                term_id,
                                message: msg,
                            }));
                            break;
                        }
                        _ => {}
                    }
                }
                registry.lock().unwrap().remove(&term_id);
                let _ = out.send(&HostMsg::Term(TermHost::Exited {
                    term_id,
                    code: exit_code,
                }));
            });

        Ok((
            Box::new(HelperPtyTerm {
                to_helper: Some(to_helper),
                process: pi.hProcess,
                closed: false,
            }),
            label,
        ))
    }

    pub fn spawn_conpty(
        term_id: u32,
        cols: u16,
        rows: u16,
        cwd: &PathBuf,
        shell: Option<&str>,
        elevated: bool,
        out: Outbox,
        registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
    ) -> Result<(Box<dyn TermInstance>, String), String> {
        let tag_label = |(inst, label): (Box<dyn TermInstance>, String)| {
            let final_label = if elevated {
                format!("{label} (管理员)")
            } else {
                label
            };
            (inst, final_label)
        };
        if let Some(user_ctx) = crate::host::fs::active_user_launch_context() {
            if elevated {
                // 管理员终端：优先使用当前登录用户关联的 UAC 提权管理员令牌（TokenLinkedToken），
                // 若账户未启用拆分令牌或提权启动失败，则回退到服务自身的高权限 SYSTEM 令牌 + 用户环境块
                if let Some(elev_token) = user_ctx.duplicate_elevated_token() {
                    let res = spawn_via_user_helper(
                        term_id,
                        cols,
                        rows,
                        cwd,
                        shell,
                        out.clone(),
                        registry.clone(),
                        elev_token,
                        user_ctx.env_ptr(),
                    );
                    unsafe {
                        let _ = CloseHandle(elev_token);
                    }
                    match res {
                        Ok(pair) => return Ok(tag_label(pair)),
                        Err(err) => {
                            warn!(term_id, %err, "elevated user-token pty-helper failed, falling back to SYSTEM ConPTY");
                        }
                    }
                }
                return spawn_conpty_current_token(
                    term_id,
                    cols,
                    rows,
                    cwd,
                    shell,
                    out,
                    registry,
                    Some(user_ctx.env_ptr()),
                )
                .map(tag_label);
            }

            match spawn_via_user_helper(
                term_id,
                cols,
                rows,
                cwd,
                shell,
                out.clone(),
                registry.clone(),
                user_ctx.token,
                user_ctx.env_ptr(),
            ) {
                Ok(res) => return Ok(res),
                Err(err) => {
                    warn!(term_id, %err, "user-token pty-helper failed, falling back to same-token ConPTY");
                    return spawn_conpty_current_token(
                        term_id,
                        cols,
                        rows,
                        cwd,
                        shell,
                        out,
                        registry,
                        Some(user_ctx.env_ptr()),
                    );
                }
            }
        }
        spawn_conpty_current_token(term_id, cols, rows, cwd, shell, out, registry, None)
            .map(tag_label)
    }
}

#[cfg(test)]
mod tests {
    use super::VtQueryResponder;

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn unix_pty_launches_an_interactive_shell_and_applies_resizes() {
        assert!(super::installed_unix_shell("sh").unwrap().is_absolute());
        assert!(super::installed_unix_shell("./sh").is_none());
        assert!(super::installed_unix_shell("/tmp/sh").is_none());
        assert!(super::installed_unix_shell("powershell").is_none());
        use super::{open_unix_pty, set_unix_controlling_tty, set_unix_pty_size};
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};

        let (mut master, slave) = open_unix_pty(64, 20).expect("create PTY");
        let reader = master.try_clone().expect("clone PTY reader");
        let mut command = Command::new("/bin/sh");
        command
            .arg("-i")
            .stdin(Stdio::from(slave.try_clone().expect("clone shell stdin")))
            .stdout(Stdio::from(slave.try_clone().expect("clone shell stdout")))
            .stderr(Stdio::from(slave))
            .env("TERM", "xterm-256color");
        set_unix_controlling_tty(&mut command);
        let mut child = command.spawn().expect("launch interactive shell on PTY");
        drop(command); // Release the parent's copies of the slave descriptors before waiting for EOF.

        set_unix_pty_size(&master, 83, 27);
        let output = std::thread::spawn(move || {
            let mut reader = reader;
            let mut output = Vec::new();
            let mut buffer = [0u8; 1024];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => output.extend_from_slice(&buffer[..count]),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(error) if error.raw_os_error() == Some(libc::EIO) => break,
                    Err(error) => panic!("read PTY output: {error}"),
                }
            }
            output
        });

        master
            .write_all(b"test -t 0 && printf 'AIRHAND_%s\\n' PTY_IS_TTY; stty size; exit\n")
            .expect("write terminal test commands");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match child.try_wait().expect("poll terminal process") {
                Some(status) => {
                    assert!(status.success(), "shell returned {status}");
                    break;
                }
                None if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("interactive PTY shell did not exit");
                }
            }
        }

        let bytes = output.join().expect("join PTY reader");
        let output = String::from_utf8_lossy(&bytes);
        assert!(
            output.contains("AIRHAND_PTY_IS_TTY"),
            "shell did not receive a controlling TTY: {output:?}"
        );
        assert!(
            output.contains("27 83"),
            "resize did not reach the shell: {output:?}"
        );
    }

    #[test]
    fn responds_to_tui_queries_even_across_split_chunks() {
        let mut r = VtQueryResponder::new();
        assert_eq!(r.feed(b"hello \x1b["), b"");
        assert_eq!(r.feed(b"6n world\x1b]11;?"), b"\x1b[1;1R");
        assert_eq!(
            r.feed(b"\x07\x1b[?u\x1b[c"),
            b"\x1b]11;rgb:0d0d/1111/1717\x07\x1b[?0u\x1b[?62;c"
        );
    }

    #[cfg(windows)]
    #[test]
    fn pty_helper_pipes_powershell_and_codex_roundtrip() {
        use std::io::Write;
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Pipes::CreatePipe;

        let (mut in_r, mut in_w, mut out_r, mut out_w) = (
            HANDLE::default(),
            HANDLE::default(),
            HANDLE::default(),
            HANDLE::default(),
        );
        unsafe {
            CreatePipe(&mut in_r, &mut in_w, None, 0).unwrap();
            CreatePipe(&mut out_r, &mut out_w, None, 0).unwrap();
        }
        let helper_in = unsafe { std::fs::File::from_raw_handle(in_r.0) };
        let mut parent_in_w = unsafe { std::fs::File::from_raw_handle(in_w.0) };
        let mut parent_out_r = unsafe { std::fs::File::from_raw_handle(out_r.0) };
        let helper_out = unsafe { std::fs::File::from_raw_handle(out_w.0) };

        let cwd = dirs::home_dir().unwrap_or_else(|| std::env::current_dir().unwrap());
        let t = std::thread::spawn(move || {
            super::win_conpty::run_pty_helper_io(
                84,
                28,
                &cwd,
                Some("powershell"),
                helper_in,
                helper_out,
            )
        });

        let send = |w: &mut std::fs::File, kind: u8, payload: &[u8]| {
            let mut hdr = [0u8; 5];
            hdr[0] = kind;
            hdr[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            w.write_all(&hdr).unwrap();
            w.write_all(payload).unwrap();
            w.flush().unwrap();
        };

        // 读首帧 READY
        let mut hdr = [0u8; 5];
        std::io::Read::read_exact(&mut parent_out_r, &mut hdr).unwrap();
        assert_eq!(hdr[0], 2, "expected P2H_READY");
        let len = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        let mut label = vec![0u8; len];
        std::io::Read::read_exact(&mut parent_out_r, &mut label).unwrap();
        assert_eq!(String::from_utf8_lossy(&label), "PowerShell");

        // 发 echo 测试命令并收集输出
        send(&mut parent_in_w, 1, b"echo AIRHAND_PTY_OK\r");
        let mut collected = String::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        while std::time::Instant::now() < deadline && !collected.contains("AIRHAND_PTY_OK") {
            let mut h = [0u8; 5];
            std::io::Read::read_exact(&mut parent_out_r, &mut h).unwrap();
            let l = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
            let mut body = vec![0u8; l];
            if l > 0 {
                std::io::Read::read_exact(&mut parent_out_r, &mut body).unwrap();
            }
            if h[0] == 1 {
                collected.push_str(&String::from_utf8_lossy(&body));
            }
        }
        assert!(
            collected.contains("AIRHAND_PTY_OK"),
            "missing expected output, got: {collected}"
        );

        // 发 CLOSE 干净退出
        send(&mut parent_in_w, 3, &[]);
        drop(parent_in_w);
        assert_eq!(t.join().unwrap(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn named_pipe_pty_helper_roundtrip_with_sddl_and_resize() {
        use std::io::Write;
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::Foundation::HANDLE;

        let base = format!(
            r"\\.\pipe\airhand-pty-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let (h_in, h_out) = super::win_conpty::create_pty_pipe_pair(&base).unwrap();
        let base_client = base.clone();
        let cwd = dirs::home_dir().unwrap_or_else(|| std::env::current_dir().unwrap());

        let helper_thread = std::thread::spawn(move || {
            let (in_f, out_f) = super::win_conpty::open_pty_helper_pipes(&base_client).unwrap();
            super::win_conpty::run_pty_helper_io(64, 24, &cwd, Some("powershell"), in_f, out_f)
        });

        let mut to_helper = unsafe { std::fs::File::from_raw_handle(h_in.0) };
        let mut from_helper = unsafe { std::fs::File::from_raw_handle(h_out.0) };
        super::win_conpty::connect_single_pipe(HANDLE(h_in.0), None).unwrap();
        super::win_conpty::connect_single_pipe(HANDLE(h_out.0), None).unwrap();

        let send = |w: &mut std::fs::File, kind: u8, payload: &[u8]| {
            let mut hdr = [0u8; 5];
            hdr[0] = kind;
            hdr[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
            w.write_all(&hdr).unwrap();
            w.write_all(payload).unwrap();
            w.flush().unwrap();
        };

        // 首帧 READY
        let mut hdr = [0u8; 5];
        std::io::Read::read_exact(&mut from_helper, &mut hdr).unwrap();
        assert_eq!(hdr[0], 2, "expected P2H_READY");
        let len = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        let mut label = vec![0u8; len];
        std::io::Read::read_exact(&mut from_helper, &mut label).unwrap();
        assert_eq!(String::from_utf8_lossy(&label), "PowerShell");

        // 发 resize + 命令
        send(&mut to_helper, 2, &[52, 0, 20, 0]);
        send(&mut to_helper, 1, b"echo AIRHAND_NPIPE_OK\r");

        let mut collected = String::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        while std::time::Instant::now() < deadline && !collected.contains("AIRHAND_NPIPE_OK") {
            let mut h = [0u8; 5];
            std::io::Read::read_exact(&mut from_helper, &mut h).unwrap();
            let l = u32::from_le_bytes([h[1], h[2], h[3], h[4]]) as usize;
            let mut body = vec![0u8; l];
            if l > 0 {
                std::io::Read::read_exact(&mut from_helper, &mut body).unwrap();
            }
            if h[0] == 1 {
                collected.push_str(&String::from_utf8_lossy(&body));
            }
        }
        assert!(
            collected.contains("AIRHAND_NPIPE_OK"),
            "missing expected output over named pipe, got: {collected}"
        );

        send(&mut to_helper, 3, &[]);
        drop(to_helper);
        assert_eq!(helper_thread.join().unwrap(), 0);
    }
}
