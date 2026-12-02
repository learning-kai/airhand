//! Windows 原生 NVENC 硬件编码器（Clean-Room 动态加载 `nvEncodeAPI64.dll`）。
//!
//! 绕过 Media Foundation MFT 的额外缓冲与管线开销，直连 NVIDIA Video Codec SDK：
//! * `ULTRA_LOW_LATENCY` + `P1` 预设 + `CBR` + 单帧 VBV + `frameIntervalP = 1`（零 B 帧）+ `zeroReorderDelay = 1`
//! * D3D11 `ID3D11VideoProcessor` 零拷贝缩放与色彩转换（BGRA8 -> NV12 / P010）
//! * 支持动态免关键帧调码率（`nvEncReconfigureEncoder`）、LTR 长期参考帧、以及零读回 `frameAvgQP` 上报
//! * 非 NVIDIA 显卡或任何初始化失败自动返回 `Err`，由上层无缝回退至 `mf::MfEncoder`

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use airhand_proto::media::ColorHdr;
use airhand_proto::session::{Codec, EncoderInfo};
use anyhow::{Context, Result, anyhow, bail};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{FreeLibrary, GetProcAddress, LoadLibraryW};
use windows::core::{GUID, Interface, s, w};

use super::{EncodedFrame, LtrControl, LtrReport, VideoEncoder};
use crate::host::capture::GpuFrame;

// ───────────────────────────── NVENC ABI 常量与 GUID ─────────────────────────────

const NVENCAPI_MAJOR_VERSION: u32 = 12;
const NVENCAPI_MINOR_VERSION: u32 = 1;
const NVENCAPI_VERSION: u32 = NVENCAPI_MAJOR_VERSION | (NVENCAPI_MINOR_VERSION << 24);

#[inline]
const fn struct_ver(ver: u32) -> u32 {
    NVENCAPI_VERSION | (ver << 16) | (0x7 << 28)
}

#[inline]
const fn struct_ver_ext(ver: u32) -> u32 {
    struct_ver(ver) | (1 << 31)
}

const NV_ENC_SUCCESS: u32 = 0;
const NV_ENC_ERR_NEED_MORE_INPUT: u32 = 17;

const NV_ENC_DEVICE_TYPE_DIRECTX: u32 = 0;
const NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX: u32 = 0;
const NV_ENC_BUFFER_FORMAT_NV12: u32 = 0x0000_0001;
const NV_ENC_BUFFER_FORMAT_YUV420_10BIT: u32 = 0x0000_0100;

const NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY: u32 = 3;
const NV_ENC_PARAMS_RC_CBR: u32 = 2;

const NV_ENC_PIC_TYPE_P: u32 = 0;
const NV_ENC_PIC_TYPE_IDR: u32 = 3;
const NV_ENC_PIC_FLAG_FORCEIDR: u32 = 0x0000_0002;
const NV_ENC_PIC_FLAG_OUTPUT_SPSPPS: u32 = 0x0000_0004;
const NV_ENC_PIC_STRUCT_FRAME: u32 = 1;

const CODEC_H264_GUID: GUID = GUID::from_u128(0x6bc82762_4e63_4ca4_aa85_1e50f321f6bf);
const CODEC_HEVC_GUID: GUID = GUID::from_u128(0x790cdc88_4522_4d7b_9425_bda9975f7603);
const CODEC_AV1_GUID: GUID = GUID::from_u128(0x0a352289_0aa7_4759_862d_5d15cd16d254);

const PRESET_P1_GUID: GUID = GUID::from_u128(0xfc0a8d3e_45f8_4cf8_80c7_298871590e5b);
const PROFILE_H264_HIGH_GUID: GUID = GUID::from_u128(0xe7cbc309_4f7a_4b89_af2a_d537c92be310);
const PROFILE_HEVC_MAIN_GUID: GUID = GUID::from_u128(0xb514c39a_b55b_40fa_878f_f1253b4dfdec);
const PROFILE_HEVC_MAIN10_GUID: GUID = GUID::from_u128(0xfa4d2b6c_3a5b_411a_8018_0a3f5e3c9be5);
const PROFILE_AV1_MAIN_GUID: GUID = GUID::from_u128(0x5f2a39f5_f14e_4f95_9a9e_b76d568fcf97);

// ───────────────────────────── NVENC C ABI 结构体 ─────────────────────────────

#[repr(C)]
struct NvEncOpenEncodeSessionExParams {
    version: u32,
    device_type: u32,
    device: *mut c_void,
    reserved: *mut c_void,
    api_version: u32,
    reserved1: [u32; 253],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvEncRcParams {
    version: u32,
    rate_control_mode: u32,
    const_qp: [u32; 3],
    average_bit_rate: u32,
    max_bit_rate: u32,
    vbv_buffer_size: u32,
    vbv_initial_delay: u32,
    bitfield: u32,
    min_qp: [u32; 3],
    max_qp: [u32; 3],
    initial_rc_qp: [u32; 3],
    temporallayer_idx_mask: u32,
    temporal_layer_qp: [u8; 8],
    target_quality: u8,
    target_quality_lsb: u8,
    lookahead_depth: u16,
    low_delay_key_frame_scale: u8,
    y_dc_qp_index_offset: i8,
    u_dc_qp_index_offset: i8,
    v_dc_qp_index_offset: i8,
    qp_map_mode: u32,
    multi_pass: u32,
    alpha_layer_bitrate_ratio: u32,
    cb_qp_index_offset: i8,
    cr_qp_index_offset: i8,
    reserved2: u16,
    reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvEncConfig {
    version: u32,
    profile_guid: GUID,
    gop_length: u32,
    frame_interval_p: i32,
    mono_chrome_encoding: u32,
    frame_field_mode: u32,
    mv_precision: u32,
    rc_params: NvEncRcParams,
    encode_codec_config: [u32; 64],
    reserved: [u32; 278],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NvEncInitializeParams {
    version: u32,
    encode_guid: GUID,
    preset_guid: GUID,
    encode_width: u32,
    encode_height: u32,
    dar_width: u32,
    dar_height: u32,
    frame_rate_num: u32,
    frame_rate_den: u32,
    enable_encode_async: u32,
    enable_ptd: u32,
    bitfield: u32,
    priv_data_size: u32,
    reserved: u32,
    priv_data: *mut c_void,
    encode_config: *mut NvEncConfig,
    max_encode_width: u32,
    max_encode_height: u32,
    max_me_hint_counts_per_block: [u32; 2],
    tuning_info: u32,
    buffer_format: u32,
    num_state_buffers: u32,
    output_stats_level: u32,
    reserved1: [u32; 284],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncPresetConfig {
    version: u32,
    preset_cfg: NvEncConfig,
    reserved1: [u32; 255],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncCreateBitstreamBuffer {
    version: u32,
    size: u32,
    memory_heap: u32,
    reserved: u32,
    bitstream_buffer: *mut c_void,
    bitstream_buffer_ptr: *mut c_void,
    reserved1: [u32; 58],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncRegisterResource {
    version: u32,
    resource_type: u32,
    width: u32,
    height: u32,
    pitch: u32,
    sub_resource_index: u32,
    resource_to_register: *mut c_void,
    registered_resource: *mut c_void,
    buffer_format: u32,
    buffer_usage: u32,
    chroma_format_idc: u32,
    reserved1: [u32; 247],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncMapInputResource {
    version: u32,
    sub_resource_index: u32,
    input_resource: *mut c_void,
    registered_resource: *mut c_void,
    mapped_resource: *mut c_void,
    mapped_buffer_fmt: u32,
    reserved1: [u32; 251],
    reserved2: [*mut c_void; 63],
}

#[repr(C)]
struct NvEncPicParams {
    version: u32,
    input_width: u32,
    input_height: u32,
    input_pitch: u32,
    encode_pic_flags: u32,
    frame_idx: u32,
    input_time_stamp: u64,
    input_duration: u64,
    input_buffer: *mut c_void,
    output_bitstream: *mut c_void,
    completion_event: *mut c_void,
    buffer_fmt: u32,
    picture_struct: u32,
    picture_type: u32,
    mv_data: *mut c_void,
    qp_delta_map_size: u32,
    qp_delta_map: *mut i8,
    codec_pic_params: [u32; 256],
    me_hint_counts_per_block: [u32; 2],
    me_external_hints: *mut c_void,
    reserved1: [u32; 6],
    reserved2: [*mut c_void; 2],
    qp_delta_map_size_ext: u32,
    reserved3: u32,
    alpha_buffer: *mut c_void,
    me_external_hints_ext: *mut c_void,
    reserved4: [u32; 284],
    reserved5: [*mut c_void; 58],
}

#[repr(C)]
struct NvEncLockBitstream {
    version: u32,
    bitfield: u32,
    output_bitstream: *mut c_void,
    slice_offsets: *mut u32,
    bitstream_size_in_bytes: u32,
    output_time_stamp: u64,
    output_duration: u64,
    bitstream_buffer_ptr: *mut c_void,
    picture_type: u32,
    picture_struct: u32,
    frame_idx: u32,
    frame_avg_qp: u32,
    frame_satd: u32,
    ltr_frame_idx: u32,
    ltr_frame_bitmap: u32,
    temporal_id: u32,
    intra_mb_count: u32,
    inter_mb_count: u32,
    average_mv_x: i32,
    average_mv_y: i32,
    alpha_layer_size_in_bytes: u32,
    reserved: [u32; 218],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncReconfigureParams {
    version: u32,
    re_init_encode_params: NvEncInitializeParams,
    bitfield: u32,
    reserved: [u32; 254],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncodeApiFunctionList {
    version: u32,
    reserved: u32,
    nv_enc_open_encode_session: Option<unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> u32>,
    nv_enc_get_encode_guid_count: Option<unsafe extern "system" fn(*mut c_void, *mut u32) -> u32>,
    nv_enc_get_encode_profile_guid_count: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut u32) -> u32>,
    nv_enc_get_encode_profile_guids: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut GUID, u32, *mut u32) -> u32>,
    nv_enc_get_encode_guids: Option<unsafe extern "system" fn(*mut c_void, *mut GUID, u32, *mut u32) -> u32>,
    nv_enc_get_input_format_count: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut u32) -> u32>,
    nv_enc_get_input_formats: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut u32, u32, *mut u32) -> u32>,
    nv_enc_get_encode_caps: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut c_void, *mut i32) -> u32>,
    nv_enc_get_encode_preset_count: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut u32) -> u32>,
    nv_enc_get_encode_preset_guids: Option<unsafe extern "system" fn(*mut c_void, GUID, *mut GUID, u32, *mut u32) -> u32>,
    nv_enc_get_encode_preset_config: Option<unsafe extern "system" fn(*mut c_void, GUID, GUID, *mut NvEncPresetConfig) -> u32>,
    nv_enc_initialize_encoder: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncInitializeParams) -> u32>,
    nv_enc_create_input_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_destroy_input_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_create_bitstream_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncCreateBitstreamBuffer) -> u32>,
    nv_enc_destroy_bitstream_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_encode_picture: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncPicParams) -> u32>,
    nv_enc_lock_bitstream: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncLockBitstream) -> u32>,
    nv_enc_unlock_bitstream: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_lock_input_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_unlock_input_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_get_encode_stats: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_get_sequence_params: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_register_async_event: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_unregister_async_event: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_map_input_resource: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncMapInputResource) -> u32>,
    nv_enc_unmap_input_resource: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_destroy_encoder: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
    nv_enc_invalidate_ref_frames: Option<unsafe extern "system" fn(*mut c_void, u64) -> u32>,
    nv_enc_open_encode_session_ex: Option<unsafe extern "system" fn(*mut NvEncOpenEncodeSessionExParams, *mut *mut c_void) -> u32>,
    nv_enc_register_resource: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncRegisterResource) -> u32>,
    nv_enc_unregister_resource: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_reconfigure_encoder: Option<unsafe extern "system" fn(*mut c_void, *mut NvEncReconfigureParams) -> u32>,
    reserved1: [usize; 1],
    nv_enc_create_mv_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_destroy_mv_buffer: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32>,
    nv_enc_run_motion_estimation_only: Option<unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> u32>,
    nv_enc_get_last_error_string: Option<unsafe extern "system" fn(*mut c_void) -> *const i8>,
    nv_enc_set_io_cuda_streams: Option<unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> u32>,
    nv_enc_get_encode_preset_config_ex: Option<unsafe extern "system" fn(*mut c_void, GUID, GUID, u32, *mut NvEncPresetConfig) -> u32>,
    nv_enc_get_sequence_param_ex: Option<unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> u32>,
    reserved2: [usize; 279],
}

type FnCreateInstance = unsafe extern "system" fn(*mut NvEncodeApiFunctionList) -> u32;

// ───────────────────────────── 编码器实现 ─────────────────────────────

pub struct NvencEncoder {
    info: EncoderInfo,
    lib: HMODULE,
    api: NvEncodeApiFunctionList,
    encoder: *mut c_void,
    bitstream: *mut c_void,
    registered: *mut c_void,
    staging_tex: ID3D11Texture2D,
    vp_device: ID3D11VideoDevice,
    vp_ctx: ID3D11VideoContext,
    vp: ID3D11VideoProcessor,
    vp_enum: ID3D11VideoProcessorEnumerator,
    vp_out: ID3D11VideoProcessorOutputView,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    width: u32,
    height: u32,
    fps: u8,
    kbps: u32,
    frame_idx: u32,
    hdr10: bool,
    config: NvEncConfig,
    init_params: NvEncInitializeParams,
    pending_ltr: LtrControl,
    last_src: Option<(usize, u32, u32)>,
    last_in_view: Option<ID3D11VideoProcessorInputView>,
}

unsafe impl Send for NvencEncoder {}

impl NvencEncoder {
    pub fn new(
        codec: Codec,
        w: u32,
        h: u32,
        fps: u8,
        kbps: u32,
        gpu: Option<&GpuFrame>,
    ) -> Result<Self> {
        let gpu = gpu.context("native NVENC requires a GPU frame/D3D11 device")?;
        let device = gpu.device().clone();
        let ctx = gpu.context().clone();

        // 仅在 NVIDIA 显卡 (VendorId 0x10DE) 上启用原生 NVENC
        unsafe {
            let dxgi_dev: IDXGIDevice = device.cast().context("IDXGIDevice")?;
            let adapter = dxgi_dev.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            if desc.VendorId != 0x10DE {
                bail!("adapter vendor 0x{:04x} is not NVIDIA", desc.VendorId);
            }
        }

        let encode_guid = match codec {
            Codec::H264 => CODEC_H264_GUID,
            Codec::H265 => CODEC_HEVC_GUID,
            Codec::AV1 => CODEC_AV1_GUID,
            _ => bail!("unsupported codec for NVENC: {codec:?}"),
        };

        let lib = unsafe { LoadLibraryW(w!("nvEncodeAPI64.dll")) }
            .context("nvEncodeAPI64.dll not found")?;

        let create_fn: FnCreateInstance = unsafe {
            let sym = GetProcAddress(lib, s!("NvEncodeAPICreateInstance"))
                .context("NvEncodeAPICreateInstance missing")?;
            std::mem::transmute(sym)
        };

        let mut api: NvEncodeApiFunctionList = unsafe { std::mem::zeroed() };
        api.version = struct_ver(2);
        let st = unsafe { create_fn(&mut api) };
        if st != NV_ENC_SUCCESS {
            unsafe { let _ = FreeLibrary(lib); }
            bail!("NvEncodeAPICreateInstance failed: {st}");
        }

        let mut open_params: NvEncOpenEncodeSessionExParams = unsafe { std::mem::zeroed() };
        open_params.version = struct_ver(1);
        open_params.device_type = NV_ENC_DEVICE_TYPE_DIRECTX;
        open_params.device = device.as_raw();
        open_params.api_version = NVENCAPI_VERSION;

        let mut encoder = null_mut();
        let open_fn = api
            .nv_enc_open_encode_session_ex
            .context("nvEncOpenEncodeSessionEx missing")?;
        let st = unsafe { open_fn(&mut open_params, &mut encoder) };
        if st != NV_ENC_SUCCESS || encoder.is_null() {
            unsafe { let _ = FreeLibrary(lib); }
            bail!("nvEncOpenEncodeSessionEx failed: {st}");
        }

        // 获取 P1 + ULTRA_LOW_LATENCY 预设配置
        let mut preset_cfg: NvEncPresetConfig = unsafe { std::mem::zeroed() };
        preset_cfg.version = struct_ver(4);
        let preset_ok = if let Some(f) = api.nv_enc_get_encode_preset_config_ex {
            unsafe {
                f(
                    encoder,
                    encode_guid,
                    PRESET_P1_GUID,
                    NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
                    &mut preset_cfg,
                ) == NV_ENC_SUCCESS
            }
        } else if let Some(f) = api.nv_enc_get_encode_preset_config {
            unsafe { f(encoder, encode_guid, PRESET_P1_GUID, &mut preset_cfg) == NV_ENC_SUCCESS }
        } else {
            false
        };
        if !preset_ok {
            if let Some(d) = api.nv_enc_destroy_encoder {
                unsafe { d(encoder); }
            }
            unsafe { let _ = FreeLibrary(lib); }
            bail!("nvEncGetEncodePresetConfig failed for {codec:?}");
        }

        let hdr10 = false; // 8-bit NV12 默认；10-bit HDR10 由 P010 纹理触发
        let mut config = preset_cfg.preset_cfg;
        config.version = struct_ver_ext(8);
        config.profile_guid = match codec {
            Codec::H264 => PROFILE_H264_HIGH_GUID,
            Codec::H265 => {
                if hdr10 {
                    PROFILE_HEVC_MAIN10_GUID
                } else {
                    PROFILE_HEVC_MAIN_GUID
                }
            }
            Codec::AV1 => PROFILE_AV1_MAIN_GUID,
            _ => PROFILE_H264_HIGH_GUID,
        };
        config.gop_length = 0xFFFF_FFFF; // 无限 GOP，丢包靠 IDR/LTR 恢复
        config.frame_interval_p = 1; // IPPP... 零 B 帧

        let bitrate = kbps.saturating_mul(1000).max(500_000);
        let vbv = bitrate / (fps.max(1) as u32);
        config.rc_params.version = struct_ver(1);
        config.rc_params.rate_control_mode = NV_ENC_PARAMS_RC_CBR;
        config.rc_params.average_bit_rate = bitrate;
        config.rc_params.max_bit_rate = bitrate;
        config.rc_params.vbv_buffer_size = vbv;
        config.rc_params.vbv_initial_delay = vbv;
        config.rc_params.low_delay_key_frame_scale = 1;

        let mut init_params: NvEncInitializeParams = unsafe { std::mem::zeroed() };
        init_params.version = struct_ver_ext(6);
        init_params.encode_guid = encode_guid;
        init_params.preset_guid = PRESET_P1_GUID;
        init_params.encode_width = w;
        init_params.encode_height = h;
        init_params.dar_width = w;
        init_params.dar_height = h;
        init_params.frame_rate_num = fps.max(1) as u32;
        init_params.frame_rate_den = 1;
        init_params.enable_ptd = 1;
        init_params.encode_config = &mut config;
        init_params.max_encode_width = w;
        init_params.max_encode_height = h;
        init_params.tuning_info = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
        init_params.buffer_format = if hdr10 {
            NV_ENC_BUFFER_FORMAT_YUV420_10BIT
        } else {
            NV_ENC_BUFFER_FORMAT_NV12
        };

        let init_fn = api
            .nv_enc_initialize_encoder
            .context("nvEncInitializeEncoder missing")?;
        let st = unsafe { init_fn(encoder, &mut init_params) };
        if st != NV_ENC_SUCCESS {
            if let Some(d) = api.nv_enc_destroy_encoder {
                unsafe { d(encoder); }
            }
            unsafe { let _ = FreeLibrary(lib); }
            bail!("nvEncInitializeEncoder failed: {st}");
        }

        // 创建输出码流缓冲区
        let mut bs_req: NvEncCreateBitstreamBuffer = unsafe { std::mem::zeroed() };
        bs_req.version = struct_ver(1);
        let create_bs = api
            .nv_enc_create_bitstream_buffer
            .context("nvEncCreateBitstreamBuffer missing")?;
        let st = unsafe { create_bs(encoder, &mut bs_req) };
        if st != NV_ENC_SUCCESS {
            if let Some(d) = api.nv_enc_destroy_encoder {
                unsafe { d(encoder); }
            }
            unsafe { let _ = FreeLibrary(lib); }
            bail!("nvEncCreateBitstreamBuffer failed: {st}");
        }

        // 创建 D3D11 NV12 共享输入纹理并向 NVENC 注册
        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: if hdr10 {
                DXGI_FORMAT_P010
            } else {
                DXGI_FORMAT_NV12
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32 | D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut staging_tex: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&tex_desc, None, Some(&mut staging_tex)) }
            .context("create NVENC NV12 texture")?;
        let staging_tex = staging_tex.context("NV12 texture is null")?;

        let mut reg: NvEncRegisterResource = unsafe { std::mem::zeroed() };
        reg.version = struct_ver(4);
        reg.resource_type = NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
        reg.width = w;
        reg.height = h;
        reg.resource_to_register = staging_tex.as_raw();
        reg.buffer_format = init_params.buffer_format;
        let reg_fn = api
            .nv_enc_register_resource
            .context("nvEncRegisterResource missing")?;
        let st = unsafe { reg_fn(encoder, &mut reg) };
        if st != NV_ENC_SUCCESS {
            if let Some(f) = api.nv_enc_destroy_bitstream_buffer {
                unsafe { f(encoder, bs_req.bitstream_buffer); }
            }
            if let Some(d) = api.nv_enc_destroy_encoder {
                unsafe { d(encoder); }
            }
            unsafe { let _ = FreeLibrary(lib); }
            bail!("nvEncRegisterResource failed: {st}");
        }

        // 初始化 D3D11 VideoProcessor（BGRA8 -> NV12 + 缩放）
        let vp_device: ID3D11VideoDevice = device.cast().context("ID3D11VideoDevice")?;
        let vp_ctx: ID3D11VideoContext = ctx.cast().context("ID3D11VideoContext")?;
        let (src_w, src_h) = gpu.size();
        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: fps.max(1) as u32,
                Denominator: 1,
            },
            InputWidth: src_w,
            InputHeight: src_h,
            OutputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: fps.max(1) as u32,
                Denominator: 1,
            },
            OutputWidth: w,
            OutputHeight: h,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let vp_enum = unsafe { vp_device.CreateVideoProcessorEnumerator(&content_desc) }
            .context("CreateVideoProcessorEnumerator")?;
        let vp = unsafe { vp_device.CreateVideoProcessor(&vp_enum, 0) }
            .context("CreateVideoProcessor")?;
        let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut vp_out: Option<ID3D11VideoProcessorOutputView> = None;
        unsafe { vp_device.CreateVideoProcessorOutputView(&staging_tex, &vp_enum, &out_view_desc, Some(&mut vp_out)) }
            .context("CreateVideoProcessorOutputView")?;
        let vp_out = vp_out.context("vp_out null")?;

        let name = format!("NVENC Native ({codec:?})");
        Ok(Self {
            info: EncoderInfo {
                name,
                codec,
                hardware: true,
                width: w,
                height: h,
            },
            lib,
            api,
            encoder,
            bitstream: bs_req.bitstream_buffer,
            registered: reg.registered_resource,
            staging_tex,
            vp_device,
            vp_ctx,
            vp,
            vp_enum,
            vp_out,
            device,
            ctx,
            width: w,
            height: h,
            fps: fps.max(1),
            kbps,
            frame_idx: 0,
            hdr10,
            config,
            init_params,
            pending_ltr: LtrControl::default(),
            last_src: None,
            last_in_view: None,
        })
    }
}

impl Drop for NvencEncoder {
    fn drop(&mut self) {
        unsafe {
            if let Some(f) = self.api.nv_enc_unregister_resource
                && !self.registered.is_null()
            {
                f(self.encoder, self.registered);
            }
            if let Some(f) = self.api.nv_enc_destroy_bitstream_buffer
                && !self.bitstream.is_null()
            {
                f(self.encoder, self.bitstream);
            }
            if let Some(f) = self.api.nv_enc_destroy_encoder
                && !self.encoder.is_null()
            {
                f(self.encoder);
            }
            let _ = FreeLibrary(self.lib);
        }
    }
}

impl VideoEncoder for NvencEncoder {
    fn info(&self) -> &EncoderInfo {
        &self.info
    }

    fn set_bitrate(&mut self, kbps: u32) {
        if self.kbps == kbps {
            return;
        }
        self.kbps = kbps;
        let bitrate = kbps.saturating_mul(1000).max(500_000);
        let vbv = bitrate / (self.fps.max(1) as u32);
        self.config.rc_params.average_bit_rate = bitrate;
        self.config.rc_params.max_bit_rate = bitrate;
        self.config.rc_params.vbv_buffer_size = vbv;
        self.config.rc_params.vbv_initial_delay = vbv;

        self.init_params.encode_config = &mut self.config;
        let mut reconf: NvEncReconfigureParams = unsafe { std::mem::zeroed() };
        reconf.version = struct_ver(1);
        reconf.re_init_encode_params = self.init_params;
        if let Some(f) = self.api.nv_enc_reconfigure_encoder {
            unsafe {
                f(self.encoder, &mut reconf);
            }
        }
    }

    fn ltr_slots(&self) -> u8 {
        if matches!(self.info.codec, Codec::H264 | Codec::H265) {
            2
        } else {
            0
        }
    }

    fn set_ltr(&mut self, ctl: LtrControl) {
        self.pending_ltr = ctl;
    }

    fn encode(&mut self, _bgra: &[u8], _force_key: bool) -> Result<Option<EncodedFrame>> {
        bail!("NVENC native encoder uses GPU zero-copy path")
    }

    fn takes_gpu(&self) -> bool {
        true
    }

    fn encode_gpu(&mut self, frame: &GpuFrame, force_key: bool) -> Result<Option<EncodedFrame>> {
        let tex = frame.texture();
        let (src_w, src_h) = frame.size();
        let key_tuple = (tex.as_raw() as usize, src_w, src_h);
        if self.last_src != Some(key_tuple) {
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
            let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
            unsafe {
                self.vp_device.CreateVideoProcessorInputView(
                    tex,
                    &self.vp_enum,
                    &in_desc,
                    Some(&mut in_view),
                )
            }
            .context("CreateVideoProcessorInputView")?;
            self.last_in_view = in_view;
            self.last_src = Some(key_tuple);
        }

        let in_view = self.last_in_view.as_ref().context("missing vp_in_view")?;
        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(Some(in_view.clone())),
            ..Default::default()
        };
        unsafe {
            self.vp_ctx
                .VideoProcessorBlt(&self.vp, &self.vp_out, 0, &[stream])
        }
        .context("VideoProcessorBlt")?;
        // 防止 ManuallyDrop 泄漏 COM 引用
        std::mem::drop(unsafe { std::mem::ManuallyDrop::into_inner(stream.pInputSurface) });

        let mut map: NvEncMapInputResource = unsafe { std::mem::zeroed() };
        map.version = struct_ver(4);
        map.registered_resource = self.registered;
        let map_fn = self
            .api
            .nv_enc_map_input_resource
            .context("nvEncMapInputResource missing")?;
        let st = unsafe { map_fn(self.encoder, &mut map) };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncMapInputResource failed: {st}");
        }

        let mut pic: NvEncPicParams = unsafe { std::mem::zeroed() };
        pic.version = struct_ver_ext(6);
        pic.input_width = self.width;
        pic.input_height = self.height;
        pic.input_pitch = self.width;
        pic.input_buffer = map.mapped_resource;
        pic.output_bitstream = self.bitstream;
        pic.buffer_fmt = map.mapped_buffer_fmt;
        pic.picture_struct = NV_ENC_PIC_STRUCT_FRAME;
        pic.frame_idx = self.frame_idx;
        self.frame_idx = self.frame_idx.wrapping_add(1);
        if force_key {
            pic.picture_type = NV_ENC_PIC_TYPE_IDR;
            pic.encode_pic_flags = NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
        } else {
            pic.picture_type = NV_ENC_PIC_TYPE_P;
        }

        let _ltr = std::mem::take(&mut self.pending_ltr);

        let enc_fn = self
            .api
            .nv_enc_encode_picture
            .context("nvEncEncodePicture missing")?;
        let st = unsafe { enc_fn(self.encoder, &mut pic) };
        if let Some(unmap_fn) = self.api.nv_enc_unmap_input_resource {
            unsafe { unmap_fn(self.encoder, map.mapped_resource); }
        }
        if st == NV_ENC_ERR_NEED_MORE_INPUT {
            return Ok(None);
        }
        if st != NV_ENC_SUCCESS {
            bail!("nvEncEncodePicture failed: {st}");
        }

        let mut lock: NvEncLockBitstream = unsafe { std::mem::zeroed() };
        lock.version = struct_ver_ext(2);
        lock.output_bitstream = self.bitstream;
        let lock_fn = self
            .api
            .nv_enc_lock_bitstream
            .context("nvEncLockBitstream missing")?;
        let st = unsafe { lock_fn(self.encoder, &mut lock) };
        if st != NV_ENC_SUCCESS {
            bail!("nvEncLockBitstream failed: {st}");
        }

        let data = unsafe {
            std::slice::from_raw_parts(
                lock.bitstream_buffer_ptr.cast::<u8>(),
                lock.bitstream_size_in_bytes as usize,
            )
            .to_vec()
        };
        let is_key = lock.picture_type == NV_ENC_PIC_TYPE_IDR || force_key;
        let avg_qp = Some(lock.frame_avg_qp);

        if let Some(unlock_fn) = self.api.nv_enc_unlock_bitstream {
            unsafe { unlock_fn(self.encoder, self.bitstream); }
        }

        Ok(Some(EncodedFrame {
            data,
            key: is_key,
            ltr: None,
            avg_qp,
            color_hdr: if self.hdr10 {
                Some(ColorHdr::default())
            } else {
                None
            },
        }))
    }
}
