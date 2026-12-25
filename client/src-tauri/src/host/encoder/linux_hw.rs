//! Linux 硬件编码器（NVENC / VA-API）：通过系统 `ffmpeg` 低延迟子进程实现零 C 编译依赖的 GPU 编码。
//!
//! 探测顺序：
//! 1. NVIDIA NVENC（存在 `/dev/nvidia0` 且 `ffmpeg` 编译了 `h264_nvenc` / `hevc_nvenc` / `av1_nvenc`）
//! 2. VA-API（存在 `/dev/dri/renderD128` 且 `ffmpeg` 编译了 `h264_vaapi` / `hevc_vaapi` / `av1_vaapi`）
//!
//! 均强制 0 B 帧（`-bf 0`）、超低延迟调优与 Annex-B 输出；若环境缺少对应驱动或 `ffmpeg`，
//! `Encoder::new` 会自动无缝回退到 OpenH264 软件编码器。

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::OnceLock;
use std::thread::JoinHandle;
use std::time::Duration;

use airhand_proto::session::{Codec, EncoderInfo};
use anyhow::{Context, Result, bail};
use tracing::debug;

use super::{EncodedFrame, VideoEncoder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    Nvenc,
    Vaapi,
}

#[derive(Debug, Clone, Copy)]
struct ProbedEncoder {
    backend: Backend,
    ffmpeg_name: &'static str,
    display_name: &'static str,
}

fn ffmpeg_encoders_output() -> &'static str {
    static OUT: OnceLock<String> = OnceLock::new();
    OUT.get_or_init(|| {
        Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    })
}

fn probe_backend(codec: Codec) -> Option<ProbedEncoder> {
    let list = ffmpeg_encoders_output();
    if list.is_empty() {
        return None;
    }
    let has_nvidia = Path::new("/dev/nvidia0").exists();
    let has_vaapi = Path::new("/dev/dri/renderD128").exists();

    let (nv_name, nv_label, va_name, va_label) = match codec {
        Codec::H264 => ("h264_nvenc", "Linux NVENC H.264", "h264_vaapi", "Linux VA-API H.264"),
        Codec::H265 => ("hevc_nvenc", "Linux NVENC H.265", "hevc_vaapi", "Linux VA-API H.265"),
        Codec::AV1 => ("av1_nvenc", "Linux NVENC AV1", "av1_vaapi", "Linux VA-API AV1"),
        Codec::Unknown(_) => return None,
    };

    if has_nvidia && list.contains(nv_name) {
        return Some(ProbedEncoder {
            backend: Backend::Nvenc,
            ffmpeg_name: nv_name,
            display_name: nv_label,
        });
    }
    if has_vaapi && list.contains(va_name) {
        return Some(ProbedEncoder {
            backend: Backend::Vaapi,
            ffmpeg_name: va_name,
            display_name: va_label,
        });
    }
    None
}

pub fn has_hardware(codec: Codec) -> bool {
    probe_backend(codec).is_some()
}

pub struct LinuxHwEncoder {
    info: EncoderInfo,
    codec: Codec,
    backend: Backend,
    ffmpeg_name: &'static str,
    width: u32,
    height: u32,
    fps: u8,
    kbps: u32,
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Vec<u8>>,
    reader_thread: Option<JoinHandle<()>>,
}

impl LinuxHwEncoder {
    pub fn new(codec: Codec, width: u32, height: u32, fps: u8, kbps: u32) -> Result<Self> {
        let probed = probe_backend(codec)
            .with_context(|| format!("no Linux hardware encoder (NVENC/VA-API) available for {codec:?}"))?;
        let (child, stdin, rx, reader_thread) =
            spawn_ffmpeg(probed.backend, probed.ffmpeg_name, codec, width, height, fps, kbps)?;
        Ok(Self {
            info: EncoderInfo {
                codec,
                name: probed.display_name.to_string(),
                hardware: true,
                width,
                height,
                stream: 0,
            },
            codec,
            backend: probed.backend,
            ffmpeg_name: probed.ffmpeg_name,
            width,
            height,
            fps,
            kbps,
            child,
            stdin: Some(stdin),
            rx,
            reader_thread: Some(reader_thread),
        })
    }

    fn respawn(&mut self) -> Result<()> {
        self.shutdown_child();
        let (child, stdin, rx, reader_thread) = spawn_ffmpeg(
            self.backend,
            self.ffmpeg_name,
            self.codec,
            self.width,
            self.height,
            self.fps,
            self.kbps,
        )?;
        self.child = child;
        self.stdin = Some(stdin);
        self.rx = rx;
        self.reader_thread = Some(reader_thread);
        Ok(())
    }

    fn shutdown_child(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(t) = self.reader_thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for LinuxHwEncoder {
    fn drop(&mut self) {
        self.shutdown_child();
    }
}

fn spawn_ffmpeg(
    backend: Backend,
    ffmpeg_name: &'static str,
    codec: Codec,
    width: u32,
    height: u32,
    fps: u8,
    kbps: u32,
) -> Result<(Child, ChildStdin, Receiver<Vec<u8>>, JoinHandle<()>)> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-fflags",
        "nobuffer",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "bgra",
        "-s",
        &format!("{width}x{height}"),
        "-r",
        &fps.max(1).to_string(),
        "-i",
        "pipe:0",
    ]);

    match backend {
        Backend::Nvenc => {
            cmd.args([
                "-c:v",
                ffmpeg_name,
                "-preset",
                "p1",
                "-tune",
                "ull",
                "-rc",
                "cbr",
                "-zerolatency",
                "1",
                "-bf",
                "0",
                "-g",
                "240",
                "-b:v",
                &format!("{}k", kbps.max(200)),
                "-maxrate",
                &format!("{}k", kbps.max(200)),
                "-bufsize",
                &format!("{}k", (kbps.max(200) / 2).max(200)),
            ]);
        }
        Backend::Vaapi => {
            cmd.args([
                "-vaapi_device",
                "/dev/dri/renderD128",
                "-vf",
                "format=nv12,hwupload",
                "-c:v",
                ffmpeg_name,
                "-bf",
                "0",
                "-g",
                "240",
                "-rc_mode",
                "CBR",
                "-b:v",
                &format!("{}k", kbps.max(200)),
                "-maxrate",
                &format!("{}k", kbps.max(200)),
            ]);
        }
    }

    let out_fmt = match codec {
        Codec::H264 => "h264",
        Codec::H265 => "hevc",
        Codec::AV1 => "ivf",
        Codec::Unknown(_) => bail!("unsupported codec {codec:?} for Linux hardware encoder"),
    };
    cmd.args(["-f", out_fmt, "pipe:1"]);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn ffmpeg ({ffmpeg_name})"))?;
    let stdin = child.stdin.take().context("ffmpeg stdin unavailable")?;
    let mut stdout = child.stdout.take().context("ffmpeg stdout unavailable")?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let reader_thread = std::thread::Builder::new()
        .name("linux-hw-enc-rx".into())
        .spawn(move || {
            let mut buf = [0u8; 65536];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        })
        .context("failed to spawn linux hw encoder reader thread")?;

    debug!(ffmpeg_name, width, height, fps, kbps, "Linux hardware encoder process started");
    Ok((child, stdin, rx, reader_thread))
}

fn is_keyframe_annexb(codec: Codec, data: &[u8]) -> bool {
    let mut i = 0;
    while i + 4 < data.len() {
        let start_len = if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            3
        } else if i + 4 < data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            4
        } else {
            i += 1;
            continue;
        };
        let nal = data[i + start_len];
        match codec {
            Codec::H264 => {
                let ntype = nal & 0x1F;
                if ntype == 5 || ntype == 7 {
                    return true;
                }
            }
            Codec::H265 => {
                let ntype = (nal >> 1) & 0x3F;
                if (16..=21).contains(&ntype) || ntype == 32 || ntype == 33 {
                    return true;
                }
            }
            Codec::AV1 => return true,
            Codec::Unknown(_) => return false,
        }
        i += start_len + 1;
    }
    false
}

impl VideoEncoder for LinuxHwEncoder {
    fn info(&self) -> &EncoderInfo {
        &self.info
    }

    fn set_bitrate(&mut self, kbps: u32) {
        self.kbps = kbps.max(200);
    }

    fn encode(&mut self, bgra: &[u8], force_key: bool) -> Result<Option<EncodedFrame>> {
        if force_key {
            // 通过极速重建管道强制输出新 IDR（仅在丢帧恢复时触发）
            self.respawn()?;
        }
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if bgra.len() < expected {
            bail!("short BGRA frame for LinuxHwEncoder");
        }
        let stdin = self.stdin.as_mut().context("LinuxHwEncoder stdin closed")?;
        stdin.write_all(&bgra[..expected])?;
        stdin.flush()?;

        let mut out = Vec::new();
        // 等待本帧输出并合并同一时间片内到达的分块
        if let Ok(first) = self.rx.recv_timeout(Duration::from_millis(25)) {
            out.extend_from_slice(&first);
            while let Ok(more) = self.rx.recv_timeout(Duration::from_millis(2)) {
                out.extend_from_slice(&more);
            }
        }
        if out.is_empty() {
            return Ok(None);
        }
        let key = force_key || is_keyframe_annexb(self.codec, &out);
        Ok(Some(EncodedFrame {
            data: out,
            key,
            ..Default::default()
        }))
    }
}
