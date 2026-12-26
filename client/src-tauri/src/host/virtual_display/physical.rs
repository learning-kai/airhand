//! 物理主显示器原生自适应分辨率（Windows）：保持物理显示器点亮、绝不触发防窥黑屏，
//! 通过 `EnumDisplaySettingsW` 枚举显卡与物理显示器原生支持的模式，挑选最贴合控制端宽高比的高清原生模式，
//! 并以非持久化 `ChangeDisplaySettingsExW(..., CDS_TYPE(0), ...)` 临时切换；在关闭自适应、开启防窥、
//! 断开连接或进程退出时自动还原原始分辨率与刷新率。

use airhand_proto::session::ClientDisplayPref;

use super::Mode;

/// 从物理显示器原生支持的模式列表 `available` 中，选出最贴合控制端比例且清晰度/刷新率不降级的原生模式。
///
/// * 绝不强行拉伸：仅从显示器原生枚举的模式里选；
/// * 绝不把高清屏降级到低清模式（例如 720×480）：要求短边 ≥ `min(cur_short, client_short, 900)`、
///   长边 ≥ `min(cur_long, client_long, 1280)`；
/// * 保持与当前物理主屏相同的横竖方向，不擅自旋转本地物理屏；
/// * 若当前分辨率已与控制端比例相差 ≤ 2%，或没有任何候选能把比例误差改善超过 3%，仅考虑同分辨率下受支持的更高刷新率。
pub(crate) fn pick_native_mode(
    available: &[Mode],
    current: Mode,
    pref: ClientDisplayPref,
) -> Option<Mode> {
    if !pref.match_client
        || pref.width == 0
        || pref.height == 0
        || current.width == 0
        || current.height == 0
    {
        return None;
    }

    let target_ratio = pref.width as f64 / pref.height as f64;
    let cur_ratio = current.width as f64 / current.height as f64;
    let cur_err = (cur_ratio / target_ratio).ln().abs();
    // Preserve the native resolution if it already fits. A faster supported
    // refresh rate can still be useful for a high-refresh controller.
    let faster_native = available
        .iter()
        .copied()
        .filter(|m| {
            m.width == current.width
                && m.height == current.height
                && m.hz > current.hz.saturating_add(1)
                && m.hz <= u32::from(pref.refresh_hz).min(240)
        })
        .max_by_key(|m| m.hz);
    if cur_err <= 0.02 {
        return faster_native;
    }

    let cur_landscape = current.width >= current.height;
    let cur_short = current.width.min(current.height);
    let cur_long = current.width.max(current.height);
    let pref_short = (pref.width as u32).min(pref.height as u32);
    let pref_long = (pref.width as u32).max(pref.height as u32);
    let min_short = cur_short.min(pref_short).min(900);
    let min_long = cur_long.min(pref_long).min(1280);
    let max_pref_hz = current.hz.max(pref.refresh_hz as u32).max(60);

    let aspect_err = |m: Mode| -> f64 { ((m.width as f64 / m.height as f64) / target_ratio).ln().abs() };

    let candidates: Vec<Mode> = available
        .iter()
        .copied()
        .filter(|m| {
            m.width > 0
                && m.height > 0
                && m.width.max(m.height) <= 3840
                && m.width.min(m.height) <= 2160
                && (m.width >= m.height) == cur_landscape
                && m.width.min(m.height) >= min_short
                && m.width.max(m.height) >= min_long
        })
        .collect();

    let best_err = candidates
        .iter()
        .map(|&m| aspect_err(m))
        .fold(f64::INFINITY, f64::min);

    // 若没有任何高清原生模式能明显缩小黑边（改善幅度 <= 3%），保持当前原生分辨率
    if !best_err.is_finite() || best_err + 0.03 >= cur_err {
        return faster_native;
    }

    // 在最佳宽高比档位（误差在 best_err + 0.02 内）中，优先最高像素数，再选最接近当前/期望的最高刷新率
    let chosen = candidates
        .into_iter()
        .filter(|&m| aspect_err(m) <= best_err + 0.02)
        .max_by(|a, b| {
            let px_a = (a.width as u64) * (a.height as u64);
            let px_b = (b.width as u64) * (b.height as u64);
            px_a.cmp(&px_b)
                .then_with(|| {
                    let hz_ok_a = a.hz <= max_pref_hz;
                    let hz_ok_b = b.hz <= max_pref_hz;
                    hz_ok_a.cmp(&hz_ok_b)
                })
                .then_with(|| a.hz.cmp(&b.hz))
                .then_with(|| {
                    // 若像素和刷新率都一样，选宽高比误差更小的
                    aspect_err(*b)
                        .partial_cmp(&aspect_err(*a))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        })?;

    if chosen.width == current.width && chosen.height == current.height {
        return None;
    }
    Some(chosen)
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    use airhand_proto::session::ClientDisplayPref;
    use tracing::{info, warn};
    use windows::Win32::Graphics::Gdi::{
        CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DMDFO_STRETCH,
        DM_DISPLAYFIXEDOUTPUT, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
        EnumDisplaySettingsW,
    };
    use windows::core::HSTRING;

    use super::pick_native_mode;
    use crate::host::desktop;
    use crate::host::virtual_display::{Mode, topology};

    struct SavedPhysical {
        device_name: String,
        original_dm: DEVMODEW,
        original_mode: Mode,
        applied_mode: Mode,
    }

    static STATE: LazyLock<Mutex<Option<SavedPhysical>>> = LazyLock::new(|| Mutex::new(None));

    fn dm_mode(dm: &DEVMODEW) -> Mode {
        Mode {
            width: dm.dmPelsWidth,
            height: dm.dmPelsHeight,
            hz: dm.dmDisplayFrequency.max(1),
        }
    }

    fn is_stretched(dm: &DEVMODEW) -> bool {
        if (dm.dmFields & DM_DISPLAYFIXEDOUTPUT).0 == 0 {
            return false;
        }
        unsafe { dm.Anonymous1.Anonymous2.dmDisplayFixedOutput == DMDFO_STRETCH }
    }

    fn enumerate_native_modes(device_name: &HSTRING, cur: &DEVMODEW) -> Vec<(Mode, DEVMODEW)> {
        let mut by_mode: HashMap<(u32, u32, u32), (bool, DEVMODEW)> = HashMap::new();
        let cur_orient = unsafe { cur.Anonymous1.Anonymous2.dmDisplayOrientation };
        let mut idx = 0u32;
        loop {
            let mut dm = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let ok = unsafe {
                EnumDisplaySettingsW(device_name, ENUM_DISPLAY_SETTINGS_MODE(idx), &mut dm)
            };
            if !ok.as_bool() {
                break;
            }
            idx += 1;
            if dm.dmBitsPerPel != cur.dmBitsPerPel {
                continue;
            }
            let orient = unsafe { dm.Anonymous1.Anonymous2.dmDisplayOrientation };
            if orient != cur_orient {
                continue;
            }
            let m = dm_mode(&dm);
            let stretched = is_stretched(&dm);
            let key = (m.width, m.height, m.hz);
            match by_mode.get(&key) {
                // 优先保留非拉伸（DMDFO_DEFAULT / DMDFO_CENTER）模式，避免在物理屏上强行拉伸
                Some((prev_stretched, _)) if !prev_stretched || stretched => {}
                _ => {
                    by_mode.insert(key, (stretched, dm));
                }
            }
        }
        by_mode
            .into_iter()
            .filter(|(_, (stretched, _))| !*stretched)
            .map(|((width, height, hz), (_, dm))| (Mode { width, height, hz }, dm))
            .collect()
    }

    /// 按控制端期望参数调整物理主屏原生分辨率（绝不关闭/隔离物理屏）。返回是否实际修改了显示模式。
    pub(crate) fn sync(pref: Option<ClientDisplayPref>) -> bool {
        let Some(pref) = pref.filter(|p| p.match_client) else {
            return restore();
        };

        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        desktop::follow();
        let Some(device_name) = topology::primary_physical_gdi() else {
            return false;
        };
        let wide_name = HSTRING::from(device_name.as_str());
        let mut cur_dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !unsafe { EnumDisplaySettingsW(&wide_name, ENUM_CURRENT_SETTINGS, &mut cur_dm) }.as_bool()
        {
            return false;
        }
        let cur_mode = dm_mode(&cur_dm);
        let base_mode = guard
            .as_ref()
            .filter(|s| s.device_name == device_name)
            .map(|s| s.original_mode)
            .unwrap_or(cur_mode);

        let native = enumerate_native_modes(&wide_name, &cur_dm);
        let modes: Vec<Mode> = native.iter().map(|(m, _)| *m).collect();
        let Some(chosen) = pick_native_mode(&modes, base_mode, pref) else {
            drop(guard);
            return restore();
        };

        if let Some(saved) = guard.as_ref()
            && saved.device_name == device_name
            && saved.applied_mode == chosen
            && cur_mode.width == chosen.width
            && cur_mode.height == chosen.height
            && cur_mode.hz.abs_diff(chosen.hz) <= 1
        {
            return false;
        }

        let Some((_, target_dm)) = native.into_iter().find(|(m, _)| *m == chosen) else {
            return false;
        };

        let r = unsafe {
            ChangeDisplaySettingsExW(&wide_name, Some(&target_dm), None, CDS_TYPE(0), None)
        };
        if r != DISP_CHANGE_SUCCESSFUL {
            warn!(
                device = %device_name,
                ?chosen,
                code = r.0,
                "native physical adaptive resolution switch failed, keeping current display mode"
            );
            return false;
        }

        info!(
            device = %device_name,
            from = ?base_mode,
            to = ?chosen,
            client = format_args!("{}x{}", pref.width, pref.height),
            "switched physical primary display to native adaptive mode (temporary, non-persistent)"
        );
        match guard.as_mut() {
            Some(saved) if saved.device_name == device_name => {
                saved.applied_mode = chosen;
            }
            _ => {
                *guard = Some(SavedPhysical {
                    device_name,
                    original_dm: cur_dm,
                    original_mode: cur_mode,
                    applied_mode: chosen,
                });
            }
        }
        true
    }

    /// 立即恢复被临时修改的物理主屏分辨率与刷新率（幂等）。返回是否实际执行了恢复。
    pub(crate) fn restore() -> bool {
        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(saved) = guard.take() else {
            return false;
        };
        desktop::follow();
        let wide_name = HSTRING::from(saved.device_name.as_str());
        let r = unsafe {
            ChangeDisplaySettingsExW(&wide_name, Some(&saved.original_dm), None, CDS_TYPE(0), None)
        };
        if r != DISP_CHANGE_SUCCESSFUL {
            warn!(
                device = %saved.device_name,
                to = ?saved.original_mode,
                code = r.0,
                "failed to restore exact DEVMODEW, resetting display settings to registry defaults"
            );
            let _ = unsafe { ChangeDisplaySettingsExW(None, None, None, CDS_TYPE(0), None) };
        } else {
            info!(
                device = %saved.device_name,
                to = ?saved.original_mode,
                "restored physical primary display resolution"
            );
        }
        true
    }
}

#[cfg(not(windows))]
mod imp {
    use airhand_proto::session::ClientDisplayPref;

    pub(crate) fn sync(_pref: Option<ClientDisplayPref>) -> bool {
        false
    }

    pub(crate) fn restore() -> bool {
        false
    }
}

pub(crate) use imp::{restore, sync};

#[cfg(test)]
mod tests {
    use super::*;

    fn m(width: u32, height: u32, hz: u32) -> Mode {
        Mode { width, height, hz }
    }

    #[test]
    fn picks_16_10_high_res_for_3_2_tablet_and_ignores_sd_720x480() {
        let current = m(2560, 1440, 180);
        let available = vec![
            m(2560, 1440, 180),
            m(1920, 1200, 180),
            m(1920, 1200, 60),
            m(1680, 1050, 180),
            m(1600, 1200, 180),
            m(1440, 1080, 180),
            m(1280, 800, 180),
            m(1920, 1080, 180),
            m(720, 480, 180), // 3:2 但过低清，绝不能选
        ];
        let pref = ClientDisplayPref {
            width: 3096,
            height: 2064,
            dpi: 400,
            refresh_hz: 144,
            match_client: true,
        };
        assert_eq!(
            pick_native_mode(&available, current, pref),
            Some(m(1920, 1200, 180))
        );
    }

    #[test]
    fn high_refresh_can_change_without_changing_resolution() {
        let current = m(1920, 1080, 60);
        let modes = [current, m(1920, 1080, 144), m(1920, 1080, 180)];
        let pref = ClientDisplayPref {
            width: 2560,
            height: 1440,
            dpi: 300,
            refresh_hz: 165,
            match_client: true,
        };
        assert_eq!(pick_native_mode(&modes, current, pref), Some(modes[1]));
        assert_eq!(pick_native_mode(&modes, modes[2], pref), None);
        let disabled = ClientDisplayPref { match_client: false, ..pref };
        assert_eq!(pick_native_mode(&modes, current, disabled), None);
    }

    #[test]
    fn picks_exact_3_2_custom_native_mode_when_available() {
        let current = m(2560, 1440, 180);
        let available = vec![
            m(2560, 1440, 180),
            m(2160, 1440, 180),
            m(1920, 1200, 180),
        ];
        let pref = ClientDisplayPref {
            width: 3096,
            height: 2064,
            dpi: 400,
            refresh_hz: 144,
            match_client: true,
        };
        assert_eq!(
            pick_native_mode(&available, current, pref),
            Some(m(2160, 1440, 180))
        );
    }

    #[test]
    fn picks_4_3_for_ipad_and_skips_when_already_matching_aspect() {
        let current = m(2560, 1440, 180);
        let available = vec![
            m(2560, 1440, 180),
            m(1920, 1200, 180),
            m(1600, 1200, 180),
            m(1440, 1080, 180),
        ];
        // iPad 4:3 -> 选 1600x1200@180
        let ipad = ClientDisplayPref {
            width: 2732,
            height: 2048,
            dpi: 264,
            refresh_hz: 120,
            match_client: true,
        };
        assert_eq!(
            pick_native_mode(&available, current, ipad),
            Some(m(1600, 1200, 180))
        );
        // 16:9 控制端 -> 已经匹配，无需切换
        let fhd = ClientDisplayPref {
            width: 1920,
            height: 1080,
            dpi: 320,
            refresh_hz: 60,
            match_client: true,
        };
        assert_eq!(pick_native_mode(&available, current, fhd), None);
        // match_client = false -> 不切换
        assert_eq!(
            pick_native_mode(
                &available,
                current,
                ClientDisplayPref {
                    match_client: false,
                    ..ipad
                }
            ),
            None
        );
    }
}
