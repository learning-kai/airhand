//! Windows 原生 NVIDIA NVENC 零拷贝硬件编码器（Clean-Room MIT，动态加载 `nvEncodeAPI64.dll`）。
//!
//! 绕过 Media Foundation MFT 的异步队列、隐藏缓冲与进程间调度开销，直接通过 D3D11 共享设备驱动 GPU 硬件编码芯片：
//! * `NV_ENC_PRESET_P1_GUID` + `NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY`（0 B 帧、`zeroReorderDelay = 1`、单帧 VBV `CBR`）；
//! * 8-bit SDR：复用采集端同一 `ID3D11Device` 上的 `ID3D11VideoProcessor` 零拷贝缩放/旋转并输出 `NV12` 纹理池；
//! * 10-bit HDR10：当 Windows 桌面处于 FP16 HDR 且对端协商 `CAP_HDR10` 并开启 HDR 时，经 `ScrgbToP010` GPU 着色器直出
//!   BT.2020 ST.2084 PQ Limited-Range `DXGI_FORMAT_P010` 纹理送入 HEVC Main10 / AV1 10-bit 硬件编码；
//! * 原生长期参考帧（H.264 / HEVC：`enableLTR = 1`, `ltrNumFrames = 2`, `nvEncInvalidateRefFrames`）与每帧 `frameAvgQP` 反馈；
//! * 仅在采集设备归属 NVIDIA GPU（`VendorId == 0x10DE`）且驱动支持 NVENC API 12.0+ 时启用；否则干净返回 `Err` 回退 `mf.rs`。

use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::Instant;

use airhand_proto::media::ColorHdr;
use airhand_proto::session::{Codec, EncoderInfo};
use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{GUID, Interface, s, w};

use super::{EncodedFrame, LtrControl, LtrReport, VideoEncoder, annexb_nal_types};
use crate::host::capture::{D3dSource, GpuFrame, ScrgbToP010};

// ───────────────────────────── NVENC SDK 12.0 ABI 常量 ─────────────────────────────

const NVIDIA_VENDOR_ID: u32 = 0x10DE;
const NVENC_MIN_MAJOR: u32 = 12;
const NVENCAPI_VERSION: u32 = NVENC_MIN_MAJOR; // (12 | (0 << 24))
const NVENC_INFINITE_GOPLENGTH: u32 = 0xFFFF_FFFF;

const fn struct_ver(v: u32) -> u32 {
    NVENCAPI_VERSION | (v << 16) | (0x7 << 28)
}

const fn struct_ver_ex(v: u32) -> u32 {
    struct_ver(v) | (1 << 31)
}

const NV_ENCODE_API_FUNCTION_LIST_VER: u32 = struct_ver(2);
const NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER: u32 = struct_ver(1);
const NV_ENC_PRESET_CONFIG_VER: u32 = struct_ver_ex(4);
const NV_ENC_CONFIG_VER: u32 = struct_ver_ex(8);
const NV_ENC_INITIALIZE_PARAMS_VER: u32 = struct_ver_ex(5);
const NV_ENC_RECONFIGURE_PARAMS_VER: u32 = struct_ver_ex(1);
const NV_ENC_CREATE_BITSTREAM_BUFFER_VER: u32 = struct_ver(1);
const NV_ENC_REGISTER_RESOURCE_VER: u32 = struct_ver(4);
const NV_ENC_MAP_INPUT_RESOURCE_VER: u32 = struct_ver(4);
const NV_ENC_PIC_PARAMS_VER: u32 = struct_ver_ex(6);
const NV_ENC_LOCK_BITSTREAM_VER: u32 = struct_ver(2);
const NV_ENC_CAPS_PARAM_VER: u32 = struct_ver(1);

const NV_ENC_SUCCESS: u32 = 0;

const NV_ENC_DEVICE_TYPE_DIRECTX: u32 = 0;
const NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY: u32 = 3;
const NV_ENC_PARAMS_RC_CBR: u32 = 2;
const NV_ENC_MULTI_PASS_DISABLED: u32 = 0;
const NV_ENC_BUFFER_FORMAT_NV12: u32 = 1;
const NV_ENC_BUFFER_FORMAT_YUV420_10BIT: u32 = 0x0001_0000;
const NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX: u32 = 0;
const NV_ENC_INPUT_IMAGE: u32 = 0;
const NV_ENC_PIC_STRUCT_FRAME: u32 = 1;
const NV_ENC_PIC_FLAG_FORCEIDR: u32 = 2;
const NV_ENC_PIC_FLAG_OUTPUT_SPSPPS: u32 = 4;
const NV_ENC_PIC_TYPE_I: u32 = 2;
const NV_ENC_PIC_TYPE_IDR: u32 = 3;
const NV_ENC_CAPS_SUPPORT_REF_PIC_INVALIDATION: u32 = 28;
const NV_ENC_CAPS_SUPPORT_10BIT_ENCODE: u32 = 39;
const NV_ENC_CAPS_NUM_MAX_LTR_FRAMES: u32 = 40;

const GUID_CODEC_H264: GUID = GUID::from_values(
    0x6bc82762,
    0x4e63,
    0x4ca4,
    [0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf],
);
const GUID_CODEC_HEVC: GUID = GUID::from_values(
    0x790cdc88,
    0x4522,
    0x4d7b,
    [0x94, 0x25, 0xbd, 0xa9, 0x97, 0x5f, 0x76, 0x03],
);
const GUID_CODEC_AV1: GUID = GUID::from_values(
    0x0a352289,
    0x0aa7,
    0x4759,
    [0x86, 0x2d, 0x5d, 0x15, 0xcd, 0x16, 0xd2, 0x54],
);
const GUID_PRESET_P1: GUID = GUID::from_values(
    0xfc0a8d3e,
    0x45f8,
    0x4cf8,
    [0x80, 0xc7, 0x29, 0x88, 0x71, 0x59, 0x0e, 0xbf],
);
const GUID_H264_HIGH: GUID = GUID::from_values(
    0xe7cbc309,
    0x4f7a,
    0x4b89,
    [0xaf, 0x2a, 0xd5, 0x37, 0xc9, 0x2b, 0xe3, 0x10],
);
const GUID_HEVC_MAIN: GUID = GUID::from_values(
    0xb514c39a,
    0xb55b,
    0x40fa,
    [0x87, 0x8f, 0xf1, 0x25, 0x3b, 0x4d, 0xfd, 0xec],
);
const GUID_HEVC_MAIN10: GUID = GUID::from_values(
    0xfa4d2b6c,
    0x3a5b,
    0x411a,
    [0x80, 0x18, 0x0a, 0x3f, 0x5e, 0x3c, 0x9b, 0xe5],
);
const GUID_AV1_MAIN: GUID = GUID::from_values(
    0x5f2a39f5,
    0xf14e,
    0x4f95,
    [0x9a, 0x9e, 0xb7, 0x6d, 0x56, 0x8f, 0xcf, 0x97],
);

// ───────────────────────────── 字节精确 ABI 缓冲辅助 ─────────────────────────────

#[repr(C, align(8))]
struct RawBuf<const N: usize>([u8; N]);

impl<const N: usize> RawBuf<N> {
    fn zeroed() -> Self {
        Self([0u8; N])
    }

    fn as_mut_ptr(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }

    fn write_u32(&mut self, off: usize, v: u32) {
        self.0[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn read_u32(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.0[off..off + 4].try_into().unwrap())
    }

    fn or_u32(&mut self, off: usize, mask: u32) {
        let cur = self.read_u32(off);
        self.write_u32(off, cur | mask);
    }

    fn write_u64(&mut self, off: usize, v: u64) {
        self.0[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn write_ptr(&mut self, off: usize, p: *mut c_void) {
        self.write_u64(off, p as usize as u64);
    }

    fn read_ptr(&self, off: usize) -> *mut c_void {
        u64::from_le_bytes(self.0[off..off + 8].try_into().unwrap()) as usize as *mut c_void
    }

    fn write_guid(&mut self, off: usize, g: GUID) {
        let bytes: [u8; 16] = unsafe { std::mem::transmute(g) };
        self.0[off..off + 16].copy_from_slice(&bytes);
    }
}

// ───────────────────────────── 动态加载 nvEncodeAPI64.dll ─────────────────────────────

type FnGetMaxVersion = unsafe extern "system" fn(*mut u32) -> u32;
type FnCreateInstance = unsafe extern "system" fn(*mut c_void) -> u32;

type FnOpenEncodeSessionEx = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> u32;
type FnGetEncodeCaps =
    unsafe extern "system" fn(*mut c_void, GUID, *mut c_void, *mut i32) -> u32;
type FnGetPresetConfigEx =
    unsafe extern "system" fn(*mut c_void, GUID, GUID, u32, *mut c_void) -> u32;
type FnInitializeEncoder = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnReconfigureEncoder = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnCreateBitstreamBuffer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnDestroyBitstreamBuffer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnRegisterResource = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnUnregisterResource = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnMapInputResource = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnUnmapInputResource = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnEncodePicture = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnLockBitstream = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnUnlockBitstream = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
type FnInvalidateRefFrames = unsafe extern "system" fn(*mut c_void, u64) -> u32;
type FnDestroyEncoder = unsafe extern "system" fn(*mut c_void) -> u32;

#[derive(Clone, Copy)]
struct NvEncApi {
    open_session_ex: FnOpenEncodeSessionEx,
    get_encode_caps: FnGetEncodeCaps,
    get_preset_config_ex: FnGetPresetConfigEx,
    initialize: FnInitializeEncoder,
    reconfigure: FnReconfigureEncoder,
    create_bs: FnCreateBitstreamBuffer,
    destroy_bs: FnDestroyBitstreamBuffer,
    register_res: FnRegisterResource,
    unregister_res: FnUnregisterResource,
    map_res: FnMapInputResource,
    unmap_res: FnUnmapInputResource,
    encode_pic: FnEncodePicture,
    lock_bs: FnLockBitstream,
    unlock_bs: FnUnlockBitstream,
    invalidate_ref: Option<FnInvalidateRefFrames>,
    destroy_encoder: FnDestroyEncoder,
}

unsafe impl Send for NvEncApi {}
unsafe impl Sync for NvEncApi {}

fn load_nvenc_api() -> Result<NvEncApi> {
    static API: OnceLock<Result<NvEncApi, String>> = OnceLock::new();
    let res = API.get_or_init(|| unsafe {
        let lib: HMODULE =
            LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|e| format!("nvEncodeAPI64.dll unavailable: {e}"))?;
        let get_max = GetProcAddress(lib, s!("NvEncodeAPIGetMaxSupportedVersion"))
            .ok_or_else(|| "NvEncodeAPIGetMaxSupportedVersion missing".to_string())?;
        let get_max: FnGetMaxVersion = std::mem::transmute(get_max);
        let mut max_ver = 0u32;
        let st = get_max(&mut max_ver);
        if st != NV_ENC_SUCCESS {
            return Err(format!("NvEncodeAPIGetMaxSupportedVersion failed: {st}"));
        }
        let major = max_ver >> 4;
        let minor = max_ver & 0xF;
        if major < NVENC_MIN_MAJOR {
            return Err(format!(
                "NVIDIA driver NVENC API {major}.{minor} < required {NVENC_MIN_MAJOR}.0"
            ));
        }
        let create_inst = GetProcAddress(lib, s!("NvEncodeAPICreateInstance"))
            .ok_or_else(|| "NvEncodeAPICreateInstance missing".to_string())?;
        let create_inst: FnCreateInstance = std::mem::transmute(create_inst);
        let mut fl = RawBuf::<2552>::zeroed();
        fl.write_u32(0, NV_ENCODE_API_FUNCTION_LIST_VER);
        let st = create_inst(fl.as_mut_ptr());
        if st != NV_ENC_SUCCESS {
            return Err(format!("NvEncodeAPICreateInstance failed: {st}"));
        }
        let need = |off: usize, name: &str| -> Result<*mut c_void, String> {
            let p = fl.read_ptr(off);
            if p.is_null() {
                Err(format!("NVENC function {name} is null"))
            } else {
                Ok(p)
            }
        };
        let inv = fl.read_ptr(232);
        Ok(NvEncApi {
            get_encode_caps: std::mem::transmute(need(64, "nvEncGetEncodeCaps")?),
            initialize: std::mem::transmute(need(96, "nvEncInitializeEncoder")?),
            create_bs: std::mem::transmute(need(120, "nvEncCreateBitstreamBuffer")?),
            destroy_bs: std::mem::transmute(need(128, "nvEncDestroyBitstreamBuffer")?),
            encode_pic: std::mem::transmute(need(136, "nvEncEncodePicture")?),
            lock_bs: std::mem::transmute(need(144, "nvEncLockBitstream")?),
            unlock_bs: std::mem::transmute(need(152, "nvEncUnlockBitstream")?),
            map_res: std::mem::transmute(need(208, "nvEncMapInputResource")?),
            unmap_res: std::mem::transmute(need(216, "nvEncUnmapInputResource")?),
            destroy_encoder: std::mem::transmute(need(224, "nvEncDestroyEncoder")?),
            invalidate_ref: if inv.is_null() {
                None
            } else {
                Some(std::mem::transmute(inv))
            },
            open_session_ex: std::mem::transmute(need(240, "nvEncOpenEncodeSessionEx")?),
            register_res: std::mem::transmute(need(248, "nvEncRegisterResource")?),
            unregister_res: std::mem::transmute(need(256, "nvEncUnregisterResource")?),
            reconfigure: std::mem::transmute(need(264, "nvEncReconfigureEncoder")?),
            get_preset_config_ex: std::mem::transmute(need(320, "nvEncGetEncodePresetConfigEx")?),
        })
    });
    res.clone().map_err(|e| anyhow!(e))
}

fn is_nvidia_device(device: &ID3D11Device) -> Result<String> {
    unsafe {
        let dxgi: IDXGIDevice = device.cast().context("IDXGIDevice")?;
        let adapter = dxgi.GetAdapter().context("GetAdapter")?;
        let desc = adapter.GetDesc().context("GetDesc")?;
        if desc.VendorId != NVIDIA_VENDOR_ID {
            bail!(
                "capture D3D11 adapter is not NVIDIA (VendorId=0x{:04X})",
                desc.VendorId
            );
        }
        let end = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        Ok(String::from_utf16_lossy(&desc.Description[..end]))
    }
}

fn codec_guid(c: Codec) -> GUID {
    match c {
        Codec::H264 | Codec::Unknown(_) => GUID_CODEC_H264,
        Codec::H265 => GUID_CODEC_HEVC,
        Codec::AV1 => GUID_CODEC_AV1,
    }
}

fn profile_guid(c: Codec, hdr10: bool) -> GUID {
    match (c, hdr10) {
        (Codec::H264 | Codec::Unknown(_), _) => GUID_H264_HIGH,
        (Codec::H265, true) => GUID_HEVC_MAIN10,
        (Codec::H265, false) => GUID_HEVC_MAIN,
        (Codec::AV1, _) => GUID_AV1_MAIN,
    }
}

// ───────────────────────────── GPU 预处理（8-bit NV12 / 10-bit P010） ─────────────────────────────

const RING_SIZE: usize = 3;

enum SurfacePipe {
    SdrNv12 {
        video_device: ID3D11VideoDevice,
        video_ctx: ID3D11VideoContext,
        proc_enum: ID3D11VideoProcessorEnumerator,
        processor: ID3D11VideoProcessor,
        views: Vec<ID3D11VideoProcessorOutputView>,
    },
    HdrP010 {
        converter: ScrgbToP010,
    },
}

struct RegisteredSlot {
    tex: ID3D11Texture2D,
    registered: *mut c_void,
}

/// Windows 原生 NVENC 零拷贝编码器。
pub struct NvencEncoder {
    api: NvEncApi,
    encoder: *mut c_void,
    bitstream: *mut c_void,
    d3d: std::sync::Arc<D3dSource>,
    source_id: u64,
    pipe: SurfacePipe,
    slots: Vec<RegisteredSlot>,
    next_slot: usize,
    info: EncoderInfo,
    hdr10: bool,
    buffer_fmt: u32,
    w: u32,
    h: u32,
    fps: u8,
    kbps: u32,
    frame_idx: u32,
    /// 记录每个 LTR 槽位最近一次标记帧的时间戳（用于 `nvEncInvalidateRefFrames`）
    ltr_slots: u8,
    next_ltr: LtrControl,
    last_good_ts: [u64; 4],
    /// 保存用于 `nvEncReconfigureEncoder` 运行时平滑调码率的配置模板
    init_params: Box<RawBuf<1808>>,
    encode_cfg: Box<RawBuf<3584>>,
    epoch: Instant,
}

// 所有调用都局限在单条编码管线线程内（D3D11 立即上下文已启用多线程保护）
unsafe impl Send for NvencEncoder {}

impl NvencEncoder {
    pub fn new(
        codec: Codec,
        w: u32,
        h: u32,
        fps: u8,
        kbps: u32,
        gpu: Option<&GpuFrame>,
        want_hdr: bool,
    ) -> Result<Self> {
        let Some(first) = gpu else {
            bail!("NVENC direct path requires a D3D11 GpuFrame");
        };
        let d3d = first.d3d().clone();
        let adapter_name = is_nvidia_device(d3d.device())?;
        let api = load_nvenc_api()?;

        // 1. 打开与 DXGI 采集共享同一 ID3D11Device 的 NVENC 编码会话
        let mut open_params = RawBuf::<1552>::zeroed();
        open_params.write_u32(0, NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER);
        open_params.write_u32(4, NV_ENC_DEVICE_TYPE_DIRECTX);
        open_params.write_ptr(8, d3d.device().as_raw());
        open_params.write_u32(24, NVENCAPI_VERSION);

        let mut encoder: *mut c_void = std::ptr::null_mut();
        let st = unsafe { (api.open_session_ex)(open_params.as_mut_ptr(), &mut encoder) };
        if st != NV_ENC_SUCCESS || encoder.is_null() {
            bail!("nvEncOpenEncodeSessionEx failed: status={st}");
        }

        // 任何中途失败都要销毁 encoder 句柄，避免泄漏 NVENC 并发会话额度
        let mut guard = SessionGuard { api, encoder };

        let cguid = codec_guid(codec);
        let query_cap = |cap: u32| -> i32 {
            let mut param = RawBuf::<256>::zeroed();
            param.write_u32(0, NV_ENC_CAPS_PARAM_VER);
            param.write_u32(4, cap);
            let mut val = 0i32;
            let st = unsafe { (api.get_encode_caps)(encoder, cguid, param.as_mut_ptr(), &mut val) };
            if st == NV_ENC_SUCCESS { val } else { 0 }
        };

        // 判断是否开启 10-bit HDR10：需要 HEVC/AV1 + 客户端协商开启 + 桌面提供 FP16 帧 + 硬件支持 10-bit
        let hdr10 = want_hdr
            && matches!(codec, Codec::H265 | Codec::AV1)
            && first.hdr_texture().is_some()
            && query_cap(NV_ENC_CAPS_SUPPORT_10BIT_ENCODE) > 0;
        let buffer_fmt = if hdr10 {
            NV_ENC_BUFFER_FORMAT_YUV420_10BIT
        } else {
            NV_ENC_BUFFER_FORMAT_NV12
        };

        // 查询硬件 LTR 与参考帧失效能力（H.264 / HEVC）
        let max_ltr = query_cap(NV_ENC_CAPS_NUM_MAX_LTR_FRAMES);
        let can_inv = query_cap(NV_ENC_CAPS_SUPPORT_REF_PIC_INVALIDATION) > 0;
        let ltr_slots: u8 = if matches!(codec, Codec::H264 | Codec::H265) && max_ltr >= 2 && can_inv
        {
            2
        } else {
            0
        };

        // 2. 拉取 P1 + ULTRA_LOW_LATENCY 预设模板并覆写关键参数
        let mut preset = RawBuf::<5128>::zeroed();
        preset.write_u32(0, NV_ENC_PRESET_CONFIG_VER);
        preset.write_u32(8, NV_ENC_CONFIG_VER);
        let st = unsafe {
            (api.get_preset_config_ex)(
                encoder,
                cguid,
                GUID_PRESET_P1,
                NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
                preset.as_mut_ptr(),
            )
        };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncGetEncodePresetConfigEx({codec:?}, P1, ULL) failed: status={st}");
        }

        let mut encode_cfg = Box::new(RawBuf::<3584>::zeroed());
        encode_cfg.0.copy_from_slice(&preset.0[8..8 + 3584]);
        encode_cfg.write_u32(0, NV_ENC_CONFIG_VER);
        encode_cfg.write_guid(4, profile_guid(codec, hdr10));
        encode_cfg.write_u32(20, NVENC_INFINITE_GOPLENGTH); // gopLength
        encode_cfg.write_u32(24, 1); // frameIntervalP = 1 (无 B 帧，纯 IPPP)

        // RC 参数（偏移 40）：CBR + 3 帧 VBV（最低 64 KiB，防低码率公网大帧冲击） + 零重排延迟 + 低延迟关键帧尺度
        let bps = kbps.saturating_mul(1000).max(200_000);
        let vbv = calc_vbv_bits(bps, fps);
        encode_cfg.write_u32(40 + 4, NV_ENC_PARAMS_RC_CBR);
        encode_cfg.write_u32(40 + 20, bps); // averageBitRate
        encode_cfg.write_u32(40 + 24, bps); // maxBitRate
        encode_cfg.write_u32(40 + 28, vbv); // vbvBufferSize
        encode_cfg.write_u32(40 + 32, vbv); // vbvInitialDelay
        // 显式关闭 lookahead（bit 5 = enableLookahead），开启 zeroReorderDelay（bit 9），杜绝前瞻帧缓冲
        let rc_flags = (encode_cfg.read_u32(40 + 36) & !(1u32 << 5)) | 0x0000_0200;
        encode_cfg.write_u32(40 + 36, rc_flags);
        encode_cfg.write_u32(40 + 52, 0); // lookaheadDepth = 0 (u16 at 40+52)
        encode_cfg.write_u32(40 + 92, 1); // lowDelayKeyFrameScale = 1
        encode_cfg.write_u32(40 + 100, NV_ENC_MULTI_PASS_DISABLED);

        // Codec 专属配置（偏移 168）
        let cc = 168usize;
        match codec {
            Codec::H264 | Codec::Unknown(_) => {
                encode_cfg.or_u32(cc, 0x0000_1000); // repeatSPSPPS = 1
                encode_cfg.write_u32(cc + 8, NVENC_INFINITE_GOPLENGTH); // idrPeriod
                if ltr_slots > 0 {
                    encode_cfg.or_u32(cc, 0x0000_4000); // enableLTR = 1
                    encode_cfg.write_u32(cc + 184, ltr_slots as u32); // ltrNumFrames
                    encode_cfg.write_u32(cc + 60, (ltr_slots as u32) + 2); // maxNumRefFrames
                }
                // BT.709 Limited Range VUI
                let vui = cc + 72;
                encode_cfg.write_u32(vui + 8, 1); // videoSignalTypePresentFlag
                encode_cfg.write_u32(vui + 16, 0); // videoFullRangeFlag = Limited
                encode_cfg.write_u32(vui + 20, 1); // colourDescriptionPresentFlag
                encode_cfg.write_u32(vui + 24, 1); // BT.709 primaries
                encode_cfg.write_u32(vui + 28, 1); // BT.709 transfer
                encode_cfg.write_u32(vui + 32, 1); // BT.709 matrix
            }
            Codec::H265 => {
                encode_cfg.or_u32(cc + 16, 0x0000_0080); // repeatSPSPPS = 1
                encode_cfg.write_u32(cc + 20, NVENC_INFINITE_GOPLENGTH); // idrPeriod
                if hdr10 {
                    // pixelBitDepthMinus8 = 2 (10-bit), 位于 byte 16 bit 11 (2 << 11 = 0x1000)
                    encode_cfg.or_u32(cc + 16, 2u32 << 11);
                }
                if ltr_slots > 0 {
                    encode_cfg.or_u32(cc + 16, 0x0000_0020); // enableLTR = 1
                    encode_cfg.write_u32(cc + 36, ltr_slots as u32); // ltrNumFrames
                    encode_cfg.write_u32(cc + 32, (ltr_slots as u32) + 2); // maxNumRefFramesInDPB
                }
                let vui = cc + 64;
                encode_cfg.write_u32(vui + 8, 1); // videoSignalTypePresentFlag
                encode_cfg.write_u32(vui + 16, 0); // videoFullRangeFlag = Limited
                encode_cfg.write_u32(vui + 20, 1); // colourDescriptionPresentFlag
                if hdr10 {
                    encode_cfg.write_u32(vui + 24, 9); // BT.2020 primaries
                    encode_cfg.write_u32(vui + 28, 16); // SMPTE ST.2084 PQ
                    encode_cfg.write_u32(vui + 32, 9); // BT.2020 NCL matrix
                } else {
                    encode_cfg.write_u32(vui + 24, 1);
                    encode_cfg.write_u32(vui + 28, 1);
                    encode_cfg.write_u32(vui + 32, 1);
                }
            }
            Codec::AV1 => {
                encode_cfg.or_u32(cc + 16, 0x0000_0020); // repeatSeqHdr = 1
                encode_cfg.write_u32(cc + 20, NVENC_INFINITE_GOPLENGTH); // idrPeriod
                if hdr10 {
                    // inputPixelBitDepthMinus8 = 2 (<< 12), pixelBitDepthMinus8 = 2 (<< 15)
                    encode_cfg.or_u32(cc + 16, (2u32 << 12) | (2u32 << 15));
                    encode_cfg.write_u32(cc + 68, 9); // BT.2020 primaries
                    encode_cfg.write_u32(cc + 72, 16); // ST.2084 PQ transfer
                    encode_cfg.write_u32(cc + 76, 9); // BT.2020 NCL matrix
                } else {
                    encode_cfg.write_u32(cc + 68, 1);
                    encode_cfg.write_u32(cc + 72, 1);
                    encode_cfg.write_u32(cc + 76, 1);
                }
                encode_cfg.write_u32(cc + 80, 0); // colorRange = Limited
            }
        }

        // 3. 初始化 NVENC 编码器
        let mut init_params = Box::new(RawBuf::<1808>::zeroed());
        init_params.write_u32(0, NV_ENC_INITIALIZE_PARAMS_VER);
        init_params.write_guid(4, cguid);
        init_params.write_guid(20, GUID_PRESET_P1);
        init_params.write_u32(36, w);
        init_params.write_u32(40, h);
        init_params.write_u32(44, w);
        init_params.write_u32(48, h);
        init_params.write_u32(52, fps.max(1) as u32);
        init_params.write_u32(56, 1);
        init_params.write_u32(60, 0); // enableEncodeAsync = 0 (同步零延迟直出)
        init_params.write_u32(64, 1); // enablePTD = 1
        init_params.write_ptr(88, encode_cfg.as_mut_ptr());
        init_params.write_u32(96, w); // maxEncodeWidth
        init_params.write_u32(100, h); // maxEncodeHeight
        init_params.write_u32(136, NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY);
        init_params.write_u32(140, buffer_fmt);

        let st = unsafe { (api.initialize)(encoder, init_params.as_mut_ptr()) };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncInitializeEncoder({codec:?}, hdr10={hdr10}, {w}x{h}) failed: status={st}");
        }

        // 4. 创建输出码流缓冲
        let mut bs_param = RawBuf::<776>::zeroed();
        bs_param.write_u32(0, NV_ENC_CREATE_BITSTREAM_BUFFER_VER);
        let st = unsafe { (api.create_bs)(encoder, bs_param.as_mut_ptr()) };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncCreateBitstreamBuffer failed: status={st}");
        }
        let bitstream = bs_param.read_ptr(16);
        if bitstream.is_null() {
            bail!("NVENC returned null bitstream buffer");
        }

        // 5. 构建 D3D11 零拷贝目标纹理环并注册进 NVENC
        let (pipe, textures) = if hdr10 {
            let converter = ScrgbToP010::new(d3d.device())?;
            let mut texs = Vec::with_capacity(RING_SIZE);
            for _ in 0..RING_SIZE {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_P010,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    ..Default::default()
                };
                let mut tex = None;
                unsafe { d3d.device().CreateTexture2D(&desc, None, Some(&mut tex)) }
                    .context("CreateTexture2D(P010)")?;
                texs.push(tex.ok_or_else(|| anyhow!("null P010 texture"))?);
            }
            (SurfacePipe::HdrP010 { converter }, texs)
        } else {
            build_nv12_processor(first, w, h, fps)?
        };

        let mut slots: Vec<RegisteredSlot> = Vec::with_capacity(textures.len());
        for tex in textures {
            let mut reg = RawBuf::<1536>::zeroed();
            reg.write_u32(0, NV_ENC_REGISTER_RESOURCE_VER);
            reg.write_u32(4, NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX);
            reg.write_u32(8, w);
            reg.write_u32(12, h);
            reg.write_u32(16, 0); // pitch = 0 for D3D11 textures
            reg.write_ptr(24, tex.as_raw());
            reg.write_u32(40, buffer_fmt);
            reg.write_u32(44, NV_ENC_INPUT_IMAGE);
            let st = unsafe { (api.register_res)(encoder, reg.as_mut_ptr()) };
            if st != NV_ENC_SUCCESS {
                // 清理已注册槽位与 bitstream
                for s in slots {
                    unsafe { (api.unregister_res)(encoder, s.registered) };
                }
                unsafe { (api.destroy_bs)(encoder, bitstream) };
                bail!("nvEncRegisterResource(D3D11) failed: status={st}");
            }
            slots.push(RegisteredSlot {
                tex,
                registered: reg.read_ptr(32),
            });
        }

        // 所有资源就绪，转移所有权退出 guard
        guard.encoder = std::ptr::null_mut();
        let mode_tag = if hdr10 { "HDR10" } else { "ULL" };
        let name = format!("NVENC {mode_tag} ({adapter_name})");

        let mut enc = Self {
            api,
            encoder,
            bitstream,
            d3d,
            source_id: first.source(),
            pipe,
            slots,
            next_slot: 0,
            info: EncoderInfo {
                codec,
                name,
                hardware: true,
                width: w,
                height: h,
                stream: 0,
            },
            hdr10,
            buffer_fmt,
            w,
            h,
            fps,
            kbps,
            frame_idx: 0,
            ltr_slots,
            next_ltr: LtrControl::default(),
            last_good_ts: [0; 4],
            init_params,
            encode_cfg,
            epoch: Instant::now(),
        };
        // 冒烟测试编码一帧，确保驱动与纹理管线完全畅通；失败时自动回退 mf.rs
        enc.encode_gpu(first, true)
            .context("NVENC smoke encode failed")?;
        Ok(enc)
    }

    fn convert_to_slot(&mut self, frame: &GpuFrame, slot_idx: usize) -> Result<()> {
        let tex = &self.slots[slot_idx].tex;
        match &mut self.pipe {
            SurfacePipe::HdrP010 { converter } => {
                let src = frame
                    .hdr_texture()
                    .ok_or_else(|| anyhow!("HDR10 encoder received an SDR frame"))?;
                converter.convert(
                    self.d3d.device(),
                    self.d3d.context(),
                    src,
                    tex,
                    self.w,
                    self.h,
                    frame.rotation_degrees(),
                )
            }
            SurfacePipe::SdrNv12 {
                video_device,
                video_ctx,
                proc_enum,
                processor,
                views,
            } => unsafe {
                let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                };
                let mut in_view = None;
                video_device
                    .CreateVideoProcessorInputView(
                        frame.texture(),
                        &*proc_enum,
                        &in_desc,
                        Some(&mut in_view),
                    )
                    .context("NVENC CreateVideoProcessorInputView")?;
                let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                    Enable: true.into(),
                    pInputSurface: std::mem::ManuallyDrop::new(in_view),
                    ..Default::default()
                };
                let res = video_ctx
                    .VideoProcessorBlt(
                        &*processor,
                        &views[slot_idx],
                        0,
                        std::slice::from_ref(&stream),
                    )
                    .context("NVENC VideoProcessorBlt");
                // stream 的 pInputSurface 由 ManuallyDrop 持有，需显式释放 COM 引用
                std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
                res
            },
        }
    }
}

struct SessionGuard {
    api: NvEncApi,
    encoder: *mut c_void,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        if !self.encoder.is_null() {
            unsafe { (self.api.destroy_encoder)(self.encoder) };
        }
    }
}

impl Drop for NvencEncoder {
    fn drop(&mut self) {
        unsafe {
            for slot in &self.slots {
                let _ = (self.api.unregister_res)(self.encoder, slot.registered);
            }
            if !self.bitstream.is_null() {
                let _ = (self.api.destroy_bs)(self.encoder, self.bitstream);
            }
            if !self.encoder.is_null() {
                let _ = (self.api.destroy_encoder)(self.encoder);
            }
        }
    }
}

fn calc_vbv_bits(bps: u32, fps: u8) -> u32 {
    let mbps = bps as f64 / 1_000_000.0;
    let t = ((mbps - 15.0) / 15.0).clamp(0.0, 1.0);
    let mult = 3.0 + t; // <=15Mbps: 3.0 帧容忍静后滚屏首帧突发; >=30Mbps: 4.0 帧保满屏滚动文字锐度
    let floor_bits = if mbps < 10.0 {
        64 * 1024 * 8
    } else {
        96 * 1024 * 8
    };
    let raw = ((bps as f64 / fps.max(1) as f64) * mult).round() as u32;
    raw.max(floor_bits)
}

impl VideoEncoder for NvencEncoder {
    fn info(&self) -> &EncoderInfo {
        &self.info
    }

    fn set_bitrate(&mut self, kbps: u32) {
        if kbps == self.kbps {
            return;
        }
        self.kbps = kbps;
        let bps = kbps.saturating_mul(1000).max(200_000);
        let vbv = calc_vbv_bits(bps, self.fps);
        self.encode_cfg.write_u32(40 + 20, bps);
        self.encode_cfg.write_u32(40 + 24, bps);
        self.encode_cfg.write_u32(40 + 28, vbv);
        self.encode_cfg.write_u32(40 + 32, vbv);
        self.init_params
            .write_ptr(88, self.encode_cfg.as_mut_ptr());

        let mut reconf = RawBuf::<1824>::zeroed();
        reconf.write_u32(0, NV_ENC_RECONFIGURE_PARAMS_VER);
        reconf.0[8..8 + 1808].copy_from_slice(&self.init_params.0);
        // 平滑调整码率：不强制 resetEncoder / forceIDR，零画面跳变
        let st = unsafe { (self.api.reconfigure)(self.encoder, reconf.as_mut_ptr()) };
        if st != NV_ENC_SUCCESS {
            tracing::warn!(kbps, status = st, "nvEncReconfigureEncoder failed");
        }
    }

    fn ltr_slots(&self) -> u8 {
        self.ltr_slots
    }

    fn set_ltr(&mut self, ctl: LtrControl) {
        self.next_ltr = ctl;
    }

    fn takes_gpu(&self) -> bool {
        true
    }

    fn encode(&mut self, _bgra: &[u8], _force_key: bool) -> Result<Option<EncodedFrame>> {
        bail!("NVENC encoder only accepts zero-copy GPU frames")
    }

    fn encode_gpu(&mut self, frame: &GpuFrame, force_key: bool) -> Result<Option<EncodedFrame>> {
        if frame.source() != self.source_id {
            bail!("GPU frame belongs to a different D3D11 capture source");
        }
        let slot_idx = self.next_slot;
        self.next_slot = (self.next_slot + 1) % self.slots.len();
        self.convert_to_slot(frame, slot_idx)?;

        // Map registered D3D11 texture -> NVENC input ptr
        let mut map = RawBuf::<1544>::zeroed();
        map.write_u32(0, NV_ENC_MAP_INPUT_RESOURCE_VER);
        map.write_ptr(16, self.slots[slot_idx].registered);
        let st = unsafe { (self.api.map_res)(self.encoder, map.as_mut_ptr()) };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncMapInputResource failed: status={st}");
        }
        let mapped = map.read_ptr(24);
        let mapped_fmt = map.read_u32(32);

        let ltr = std::mem::take(&mut self.next_ltr);
        let ts = self.epoch.elapsed().as_micros() as u64;
        let frame_idx = self.frame_idx;
        self.frame_idx = self.frame_idx.wrapping_add(1);

        // 若收到丢包恢复请求且支持参考帧失效：先失效旧短期参考帧，再显式指定只参考已确认的 LTR 槽
        if !force_key
            && let Some(recover_slot) = ltr.recover
            && let Some(inv_fn) = self.api.invalidate_ref
            && (recover_slot as usize) < self.last_good_ts.len()
        {
            let good_ts = self.last_good_ts[recover_slot as usize];
            if good_ts > 0 {
                let _ = unsafe { inv_fn(self.encoder, good_ts) };
            }
        }

        let mut pic = RawBuf::<3360>::zeroed();
        pic.write_u32(0, NV_ENC_PIC_PARAMS_VER);
        pic.write_u32(4, self.w);
        pic.write_u32(8, self.h);
        pic.write_u32(12, 0); // pitch = 0 for D3D11 mapped resource
        if force_key {
            pic.write_u32(16, NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS);
        }
        pic.write_u32(20, frame_idx);
        pic.write_u64(24, ts);
        pic.write_u64(32, 1_000_000 / self.fps.max(1) as u64);
        pic.write_ptr(40, mapped);
        pic.write_ptr(48, self.bitstream);
        pic.write_u32(64, if mapped_fmt != 0 { mapped_fmt } else { self.buffer_fmt });
        pic.write_u32(68, NV_ENC_PIC_STRUCT_FRAME);

        // H.264 / HEVC LTR 控制字段（codecPicParams 位于偏移 80）
        if !force_key && self.ltr_slots > 0 {
            match self.info.codec {
                Codec::H264 => {
                    if let Some(slot) = ltr.mark {
                        pic.or_u32(80 + 20, 0x0000_0004); // ltrMarkFrame = 1
                        pic.write_u32(80 + 56, slot as u32); // ltrMarkFrameIdx
                    }
                    if let Some(slot) = ltr.recover {
                        pic.or_u32(80 + 20, 0x0000_0008); // ltrUseFrames = 1
                        pic.write_u32(80 + 60, 1u32 << slot); // ltrUseFrameBitmap
                    }
                }
                Codec::H265 => {
                    if let Some(slot) = ltr.mark {
                        pic.or_u32(80 + 16, 0x0000_0004); // ltrMarkFrame = 1
                        pic.write_u32(80 + 44, slot as u32); // ltrMarkFrameIdx
                    }
                    if let Some(slot) = ltr.recover {
                        pic.or_u32(80 + 16, 0x0000_0008); // ltrUseFrames = 1
                        pic.write_u32(80 + 48, 1u32 << slot); // ltrUseFrameBitmap
                    }
                }
                _ => {}
            }
        }

        let enc_status = unsafe { (self.api.encode_pic)(self.encoder, pic.as_mut_ptr()) };
        let _ = unsafe { (self.api.unmap_res)(self.encoder, mapped) };
        if enc_status != NV_ENC_SUCCESS {
            bail!("nvEncEncodePicture failed: status={enc_status}");
        }

        // 锁定输出码流、提取数据、平均 QP 与 LTR 回执
        let mut lock = RawBuf::<1544>::zeroed();
        lock.write_u32(0, NV_ENC_LOCK_BITSTREAM_VER);
        lock.write_ptr(8, self.bitstream);
        let st = unsafe { (self.api.lock_bs)(self.encoder, lock.as_mut_ptr()) };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncLockBitstream failed: status={st}");
        }

        let bs_ptr = lock.read_ptr(56) as *const u8;
        let bs_len = lock.read_u32(36) as usize;
        let pic_type = lock.read_u32(64);
        let avg_qp_raw = lock.read_u32(72);
        let is_ltr = (lock.read_u32(4) & 0x0000_0002) != 0;
        let ltr_idx = lock.read_u32(80) as u8;

        let data = if !bs_ptr.is_null() && bs_len > 0 {
            unsafe { std::slice::from_raw_parts(bs_ptr, bs_len) }.to_vec()
        } else {
            Vec::new()
        };
        let _ = unsafe { (self.api.unlock_bs)(self.encoder, self.bitstream) };

        if data.is_empty() {
            return Ok(None);
        }

        let key = pic_type == NV_ENC_PIC_TYPE_IDR
            || pic_type == NV_ENC_PIC_TYPE_I
            || match self.info.codec {
                Codec::H264 => annexb_nal_types(&data, false).any(|t| t == 5),
                Codec::H265 => annexb_nal_types(&data, true).any(|t| (16..=21).contains(&t)),
                Codec::AV1 | Codec::Unknown(_) => false,
            };

        let ltr_report = if self.ltr_slots > 0 {
            let marked = if is_ltr {
                if (ltr_idx as usize) < self.last_good_ts.len() {
                    self.last_good_ts[ltr_idx as usize] = ts;
                }
                Some(ltr_idx)
            } else {
                None
            };
            let used = ltr.recover.map_or(0, |s| 1u16 << s);
            Some(LtrReport { marked, used })
        } else {
            None
        };

        let avg_qp = (avg_qp_raw > 0 && avg_qp_raw <= 255).then_some(avg_qp_raw as u8);
        let color = if self.hdr10 && key {
            Some(ColorHdr::hdr10(frame.sdr_white_nits().round() as u16))
        } else {
            None
        };

        Ok(Some(EncodedFrame {
            data,
            key,
            ltr: ltr_report,
            avg_qp,
            color,
        }))
    }
}

/// 为 8-bit SDR NVENC 构造 D3D11 `ID3D11VideoProcessor`（BGRA → BT.709 Limited NV12，含硬件旋转与缩放）。
fn build_nv12_processor(
    g: &GpuFrame,
    w: u32,
    h: u32,
    fps: u8,
) -> Result<(SurfacePipe, Vec<ID3D11Texture2D>)> {
    let d3d = g.d3d();
    let (in_w, in_h) = g.texture_size();
    let degrees = g.rotation_degrees();
    unsafe {
        let video_device: ID3D11VideoDevice = d3d.device().cast()?;
        let video_ctx: ID3D11VideoContext = d3d.context().cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: fps.max(1) as u32,
            Denominator: 1,
        };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: in_w,
            InputHeight: in_h,
            OutputFrameRate: rate,
            OutputWidth: w,
            OutputHeight: h,
            Usage: if in_w == w && in_h == h && degrees == 0 {
                D3D11_VIDEO_USAGE_OPTIMAL_SPEED
            } else {
                D3D11_VIDEO_USAGE_OPTIMAL_QUALITY
            },
        };
        let proc_enum = video_device
            .CreateVideoProcessorEnumerator(&desc)
            .context("NVENC CreateVideoProcessorEnumerator")?;
        let processor = video_device
            .CreateVideoProcessor(&proc_enum, 0)
            .context("NVENC CreateVideoProcessor")?;

        video_ctx.VideoProcessorSetStreamFrameFormat(
            &processor,
            0,
            D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        );
        video_ctx.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);

        let (fw, fh) = if degrees % 180 == 90 {
            (in_h, in_w)
        } else {
            (in_w, in_h)
        };
        let (cw, ch) = if super::crop_only((fw, fh), (w, h)) {
            (w, h)
        } else {
            (fw, fh)
        };
        let (cw, ch) = if degrees % 180 == 90 {
            (ch, cw)
        } else {
            (cw, ch)
        };
        let src = RECT {
            left: 0,
            top: 0,
            right: cw as i32,
            bottom: ch as i32,
        };
        let dst = RECT {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        video_ctx.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src));
        video_ctx.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst));
        video_ctx.VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst));
        if degrees != 0 {
            let rot = match degrees {
                90 => D3D11_VIDEO_PROCESSOR_ROTATION_90,
                180 => D3D11_VIDEO_PROCESSOR_ROTATION_180,
                270 => D3D11_VIDEO_PROCESSOR_ROTATION_270,
                _ => D3D11_VIDEO_PROCESSOR_ROTATION_IDENTITY,
            };
            video_ctx.VideoProcessorSetStreamRotation(&processor, 0, true, rot);
        }
        // BT.709 有限范围输出（与 mf.rs 及控制端解码器严格一致）
        match video_ctx.cast::<ID3D11VideoContext1>() {
            Ok(c1) => {
                c1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                c1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            }
            Err(_) => {
                let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
                let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: (1 << 2) | (1 << 4),
                };
                video_ctx.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
                video_ctx.VideoProcessorSetOutputColorSpace(&processor, &out_cs);
            }
        }

        let mut texs = Vec::with_capacity(RING_SIZE);
        let mut views = Vec::with_capacity(RING_SIZE);
        for _ in 0..RING_SIZE {
            let tdesc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            };
            let mut tex = None;
            d3d.device()
                .CreateTexture2D(&tdesc, None, Some(&mut tex))
                .context("NVENC NV12 texture")?;
            let tex = tex.ok_or_else(|| anyhow!("null NV12 texture"))?;
            let vdesc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut view = None;
            video_device
                .CreateVideoProcessorOutputView(&tex, &proc_enum, &vdesc, Some(&mut view))
                .context("NVENC CreateVideoProcessorOutputView")?;
            views.push(view.ok_or_else(|| anyhow!("null VPOV"))?);
            texs.push(tex);
        }

        Ok((
            SurfacePipe::SdrNv12 {
                video_device,
                video_ctx,
                proc_enum,
                processor,
                views,
            },
            texs,
        ))
    }
}
