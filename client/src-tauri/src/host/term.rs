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
}

#[derive(Default)]
pub(crate) struct TermManager {
    terms: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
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
            } => {
                self.open(term_id, cols, rows, cwd, shell, out.clone());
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
                let removed = self.terms.lock().unwrap().remove(&term_id);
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
        out: Outbox,
    ) {
        // 清理已存在的同 ID 终端，限制单会话最大并发终端数
        {
            let mut map = self.terms.lock().unwrap();
            if let Some(mut old) = map.remove(&term_id) {
                old.kill();
            }
            if map.len() >= MAX_TERMS_PER_SESSION {
                let _ = out.send(&HostMsg::Term(TermHost::Error {
                    term_id,
                    message: "too many open terminals".into(),
                }));
                return;
            }
        }

        let work_dir = cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(super::fs::active_user_home_dir)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let cwd_str = work_dir.to_string_lossy().to_string();
        let cols = cols.clamp(20, 400);
        let rows = rows.clamp(5, 200);

        match spawn_terminal(
            term_id,
            cols,
            rows,
            &work_dir,
            shell.as_deref(),
            out.clone(),
            self.terms.clone(),
        ) {
            Ok((inst, shell_label)) => {
                self.terms.lock().unwrap().insert(term_id, inst);
                info!(term_id, shell = %shell_label, cwd = %cwd_str, "remote terminal opened");
                let _ = out.send(&HostMsg::Term(TermHost::Opened {
                    term_id,
                    shell: shell_label,
                    cwd: cwd_str,
                }));
            }
            Err(message) => {
                warn!(term_id, %message, "failed to open remote terminal");
                let _ = out.send(&HostMsg::Term(TermHost::Error { term_id, message }));
            }
        }
    }
}

impl Drop for TermManager {
    fn drop(&mut self) {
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
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    match win_conpty::spawn_conpty(term_id, cols, rows, cwd, shell, out.clone(), registry.clone()) {
        Ok(res) => Ok(res),
        Err(err) => {
            warn!(term_id, %err, "ConPTY unavailable, falling back to piped shell");
            spawn_piped_shell(term_id, cwd, shell, out, registry)
        }
    }
}

#[cfg(not(windows))]
fn spawn_terminal(
    term_id: u32,
    _cols: u16,
    _rows: u16,
    cwd: &PathBuf,
    shell: Option<&str>,
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    spawn_piped_shell(term_id, cwd, shell, out, registry)
}

// ───────────────────────────── 跨平台管道回退终端 ─────────────────────────────

struct PipedTerm {
    stdin: Option<std::process::ChildStdin>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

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

fn spawn_piped_shell(
    term_id: u32,
    cwd: &PathBuf,
    shell: Option<&str>,
    out: Outbox,
    registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
) -> Result<(Box<dyn TermInstance>, String), String> {
    use std::process::{Command, Stdio};

    #[cfg(windows)]
    let (program, args, label): (String, Vec<&str>, String) = match shell.map(str::to_lowercase).as_deref() {
        Some("cmd") => ("cmd.exe".into(), vec!["/K", "chcp 65001 >nul"], "cmd.exe".into()),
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
        const ALLOWED_SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ash", "ksh"];
        const TRUSTED_BIN_DIRS: &[&str] = &["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];
        let resolve_allowed_shell = |name: &str| -> Option<String> {
            let trimmed = name.trim();
            if trimmed.is_empty()
                || trimmed.contains('/')
                || trimmed.contains('\\')
                || trimmed.contains('\0')
                || !ALLOWED_SHELLS.contains(&trimmed)
            {
                return None;
            }
            for dir in TRUSTED_BIN_DIRS {
                let candidate = std::path::Path::new(dir).join(trimmed);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().into_owned());
                }
            }
            None
        };
        let requested = shell.and_then(resolve_allowed_shell);
        let env_shell = std::env::var("SHELL").ok().and_then(|env_path| {
            let fname = std::path::Path::new(&env_path)
                .file_name()
                .and_then(|n| n.to_str())?;
            resolve_allowed_shell(fname)
        });
        let sh = requested
            .or(env_shell)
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

// ───────────────────────────── Windows 原生 ConPTY ─────────────────────────────

#[cfg(windows)]
mod win_conpty {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::ptr::null;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
        EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, InitializeProcThreadAttributeList,
        LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, STARTUPINFOEXW, TerminateProcess,
        UpdateProcThreadAttribute, WaitForSingleObject,
    };
    use windows::core::{PCSTR, PCWSTR, PWSTR};

    const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;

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

    pub fn spawn_conpty(
        term_id: u32,
        cols: u16,
        rows: u16,
        cwd: &PathBuf,
        shell: Option<&str>,
        out: Outbox,
        registry: Arc<Mutex<HashMap<u32, Box<dyn TermInstance>>>>,
    ) -> Result<(Box<dyn TermInstance>, String), String> {
        let api = unsafe { load_conpty_api()? };

        let mut pty_in_read = HANDLE::default();
        let mut pty_in_write = HANDLE::default();
        let mut pty_out_read = HANDLE::default();
        let mut pty_out_write = HANDLE::default();

        unsafe {
            CreatePipe(&mut pty_in_read, &mut pty_in_write, None, 0)
                .map_err(|e| format!("CreatePipe in: {e}"))?;
            if let Err(e) = CreatePipe(&mut pty_out_read, &mut pty_out_write, None, 0) {
                let _ = CloseHandle(pty_in_read);
                let _ = CloseHandle(pty_in_write);
                return Err(format!("CreatePipe out: {e}"));
            }
        }

        let mut hpcon: HPCON = 0;
        let coord = Coord {
            x: cols.min(i16::MAX as u16) as i16,
            y: rows.min(i16::MAX as u16) as i16,
        };
        let hr = unsafe { (api.create)(coord, pty_in_read, pty_out_write, 0, &mut hpcon) };
        // ConPTY 创建后立即关闭交由 ConPTY 持有的两端句柄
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

        // 准备 STARTUPINFOEXW + PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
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
        si.StartupInfo.dwFlags = windows::Win32::System::Threading::STARTUPINFOW_FLAGS(STARTF_USESTDHANDLES);
        si.lpAttributeList = attr_list;

        let (cmdline, label): (String, String) = match shell.map(str::to_lowercase).as_deref() {
            Some("cmd") => ("cmd.exe /K chcp 65001 >nul".into(), "cmd.exe".into()),
            _ => ("powershell.exe -NoLogo -ExecutionPolicy Bypass".into(), "PowerShell".into()),
        };
        let mut cmd_w: Vec<u16> = cmdline.encode_utf16().chain(std::iter::once(0)).collect();
        let cwd_w = to_wide(cwd.as_os_str());
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

        let user_env = crate::host::fs::active_user_env_block();
        let env_ptr = user_env.as_ref().map(|b| b.as_ptr());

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
        drop(user_env);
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
        let in_write_reader = in_write_file.clone();
        let proc_raw = pi.hProcess.0 as usize;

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
                // 管道关闭后读取进程退出码并通知控制端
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
                hpcon,
                resize_fn: api.resize,
                close_fn: api.close,
                in_write: in_write_file,
                process: pi.hProcess,
                closed: false,
            }),
            label,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::VtQueryResponder;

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
}
