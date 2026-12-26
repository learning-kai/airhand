//! 显示设置（Windows 的 CCD：`QueryDisplayConfig` / `SetDisplayConfig`）：哪些显示器是虚拟的、哪些在桌面上，
//! 只留虚拟显示器（防窥），按 Windows 记着的设置恢复。
//!
//! * 认虚拟显示器先看显卡：多数电脑上虚拟显示器的"显卡"就是 Airhand 建的那个设备，它的设备路径里有设备的实例 ID
//!   （`\\?\ROOT#AIRHANDVIRTUALDISPLAY#0000#{...}`）。有的电脑上看显卡认不出来（#50：核显停用、内屏接在 NVIDIA 上
//!   的笔记本，虚拟显示器和内屏列在同一块显卡下），再一个个输出看显示器：显示器的设备节点挂在报告它的显卡下面，
//!   虚拟显示器的就挂在 Airhand 建的设备下面（见 [`monitor`]）；
//! * 改设置一律不存进 Windows 的显示设置数据库（不带 `SDC_SAVE_TO_DATABASE`）：Windows 按"接着哪些显示器"记着
//!   各自的设置，存进去的话，下次接着同样的显示器时它自己就会套用"本机的显示器不在桌面上"——开机就黑屏。
//!   恢复时用的正是这个数据库（`SDC_USE_DATABASE_CURRENT`）；
//! * 要在控制台会话、当前的输入桌面上调用（调用的线程先 `desktop::follow`）。

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, ensure};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_NO_SUCH_DEVNODE, CR_SUCCESS,
};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID, POINTL};
use windows::Win32::Graphics::Gdi::{
    CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
    DISPLAYCONFIG_PATH_ACTIVE, DISPLAYCONFIG_PATH_MODE_IDX_INVALID, DM_DISPLAYFREQUENCY,
    DM_PELSHEIGHT, DM_PELSWIDTH,
};
use windows::core::HSTRING;

use super::Mode;
use super::device::INSTANCE;
use super::plan::{Facts, Target};
use super::snapshot::{SavedDisplay, TopologySnapshot};

struct Config {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn query(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Result<Config> {
    loop {
        let (mut np, mut nm) = (0u32, 0u32);
        unsafe { GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) }
            .ok()
            .context("GetDisplayConfigBufferSizes")?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        let r = unsafe {
            QueryDisplayConfig(
                flags,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                None,
            )
        };
        // 两次调用之间显示器变了：重新问大小
        if r == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        r.ok().context("QueryDisplayConfig")?;
        paths.truncate(np as usize);
        modes.truncate(nm as usize);
        return Ok(Config { paths, modes });
    }
}

fn luid_key(l: LUID) -> i64 {
    ((l.HighPart as i64) << 32) | l.LowPart as i64
}

fn wide_str(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len])
}

/// 显卡的设备路径
fn adapter_path(adapter: LUID) -> Option<String> {
    let mut name = DISPLAYCONFIG_ADAPTER_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME;
    name.header.size = size_of::<DISPLAYCONFIG_ADAPTER_NAME>() as u32;
    name.header.adapterId = adapter;
    let r = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    (r == 0).then(|| wide_str(&name.adapterDevicePath))
}

/// 输出（源）在 GDI 里的名字，例如 `\\.\DISPLAY5`
fn source_name(adapter: LUID, id: u32) -> Option<String> {
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
    name.header.adapterId = adapter;
    name.header.id = id;
    let r = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    (r == 0).then(|| wide_str(&name.viewGdiDeviceName))
}

/// 接在一个输出上的显示器（见 [`monitor`]）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Monitor {
    /// Airhand 的虚拟显示器：设备节点挂在 Airhand 建的设备下面
    Airhand,
    /// 别的显示器，设备节点在
    Other,
    /// 拔掉了：设备节点没了
    Missing,
    /// 看不出来（算在、不是虚拟的）
    Unknown,
}

/// 认得出哪些输出接着虚拟显示器、显示器还在不在。每次查询显示设置用一个新的：每块显卡、每个输出只问一次
/// （同一个输出在好几条路径上：每个源配每个输出），记下的只对这次查到的有效
struct Displays {
    /// Airhand 建的设备的设备节点（不在时为 `None`）
    airhand_node: Option<u32>,
    /// 按 LUID：这块显卡就是 Airhand 建的设备
    adapters: HashMap<i64, bool>,
    /// 按输出：接着的显示器
    monitors: HashMap<Target, Monitor>,
}

impl Displays {
    fn new() -> Self {
        Self {
            airhand_node: super::device::devnode(),
            adapters: HashMap::new(),
            monitors: HashMap::new(),
        }
    }

    /// 接在这条路径的输出上的显示器
    fn monitor(&mut self, p: &DISPLAYCONFIG_PATH_INFO) -> Monitor {
        *self
            .monitors
            .entry(target(p))
            .or_insert_with(|| monitor(p.targetInfo.adapterId, p.targetInfo.id, self.airhand_node))
    }

    /// 这条路径的输出接着虚拟显示器：显卡就是 Airhand 建的设备，或者显示器挂在它下面（见模块说明）
    fn is_virtual(&mut self, p: &DISPLAYCONFIG_PATH_INFO) -> bool {
        let adapter = p.targetInfo.adapterId;
        let dedicated = *self.adapters.entry(luid_key(adapter)).or_insert_with(|| {
            let ours = INSTANCE.replace('\\', "#");
            adapter_path(adapter).is_some_and(|p| p.to_uppercase().contains(&ours))
        });
        dedicated || self.monitor(p) == Monitor::Airhand
    }
}

fn active(p: &DISPLAYCONFIG_PATH_INFO) -> bool {
    p.flags & DISPLAYCONFIG_PATH_ACTIVE != 0
}

fn target(p: &DISPLAYCONFIG_PATH_INFO) -> Target {
    (luid_key(p.targetInfo.adapterId), p.targetInfo.id)
}

fn source(p: &DISPLAYCONFIG_PATH_INFO) -> Target {
    (luid_key(p.sourceInfo.adapterId), p.sourceInfo.id)
}

fn source_mode_idx(p: &DISPLAYCONFIG_PATH_INFO) -> u32 {
    // 不带 QDC_VIRTUAL_MODE_AWARE 查询的：联合体里是 modeInfoIdx
    unsafe { p.sourceInfo.Anonymous.modeInfoIdx }
}

fn source_mode(cfg: &Config, p: &DISPLAYCONFIG_PATH_INFO) -> Option<DISPLAYCONFIG_SOURCE_MODE> {
    let m = cfg.modes.get(source_mode_idx(p) as usize)?;
    if m.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
        return None;
    }
    Some(unsafe { m.Anonymous.sourceMode })
}

/// 接在这个输出上的显示器的设备接口路径（查不到时为 `None`；显示器拔掉了的时候是空的，见 [`monitor`]）
fn monitor_path(adapter: LUID, id: u32) -> Option<String> {
    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    name.header.adapterId = adapter;
    name.header.id = id;
    let r = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    (r == 0).then(|| wide_str(&name.monitorDevicePath))
}

/// 接在这个输出上的显示器：是不是 Airhand 的虚拟显示器（设备节点的父节点是 `airhand_node`），还在不在。
///
/// 拔掉最后一个显示器时 Windows 可能什么都不改（实测：合着盖的笔记本拔掉接在 NVIDIA 上的 HDMI）：那条路径照样
/// 在桌面上，`targetAvailable` 照样是真的，名字也照样查得到，DXGI 也还列着它，只是再也没有新画面。这时显示器的
/// 设备节点没了（Kernel-PnP 1010：surprise removed），查到的 `monitorDevicePath` 是空的（实测如此）；
/// 不是空的也再看一眼设备节点在不在
fn monitor(adapter: LUID, id: u32, airhand_node: Option<u32>) -> Monitor {
    let Some(path) = monitor_path(adapter, id) else {
        return Monitor::Unknown;
    };
    if path.is_empty() {
        return Monitor::Missing;
    }
    let Some(instance) = monitor_instance(&path) else {
        return Monitor::Unknown;
    };
    let mut node = 0u32;
    let r = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            &HSTRING::from(instance),
            CM_LOCATE_DEVNODE_NORMAL,
        )
    };
    match r {
        CR_SUCCESS => {
            let mut parent = 0;
            if airhand_node.is_some()
                && unsafe { CM_Get_Parent(&mut parent, node, 0) } == CR_SUCCESS
                && Some(parent) == airhand_node
            {
                Monitor::Airhand
            } else {
                Monitor::Other
            }
        }
        CR_NO_SUCH_DEVNODE => Monitor::Missing,
        _ => Monitor::Unknown,
    }
}

/// 显示器的设备接口路径 → 设备实例 ID：`\\?\DISPLAY#XMI27B3#5&17d37f5&0&UID4355#{e6f07b5f-…}` →
/// `DISPLAY\XMI27B3\5&17d37f5&0&UID4355`
fn monitor_instance(path: &str) -> Option<String> {
    let (id, _) = path.strip_prefix(r"\\?\")?.rsplit_once("#{")?;
    (!id.is_empty()).then(|| id.replace('#', "\\"))
}

/// 现在的样子（`enabled`：设备启用着没有，见 `super::device::enabled`）。本机的显示器接着、设备节点也在
/// （见 [`monitor`]，看不出来的算在）才算接着；拔掉了还在桌面上的是 `physical_stale`
pub(super) fn facts(enabled: bool) -> Result<Facts> {
    let cfg = query(QDC_ALL_PATHS)?;
    let mut displays = Displays::new();
    let mut f = Facts {
        enabled,
        ..Facts::default()
    };
    for p in &cfg.paths {
        let available = p.targetInfo.targetAvailable.as_bool();
        if !available && !active(p) {
            continue;
        }
        if displays.is_virtual(p) {
            f.virtual_connected |= available;
            f.virtual_active |= active(p);
            continue;
        }
        let live = available && displays.monitor(p) != Monitor::Missing;
        if active(p) {
            if live {
                f.physical_active = true;
            } else {
                f.physical_stale = true;
            }
        }
        if live {
            f.physical_connected.push(target(p));
        }
    }
    f.physical_connected.sort_unstable();
    f.physical_connected.dedup();
    Ok(f)
}

/// 本机的主显示器现在的分辨率和刷新率（不在桌面上时为 `None`）：虚拟显示器用一样的，控制端看到的画面大小不变
pub(super) fn primary_mode() -> Option<Mode> {
    let cfg = query(QDC_ONLY_ACTIVE_PATHS).ok()?;
    let mut displays = Displays::new();
    cfg.paths.iter().find_map(|p| {
        if !active(p) || displays.is_virtual(p) {
            return None;
        }
        let m = source_mode(&cfg, p)?;
        if (m.position.x, m.position.y) != (0, 0) {
            return None;
        }
        let r = p.targetInfo.refreshRate;
        let hz = if r.Denominator > 0 {
            (r.Numerator as f64 / r.Denominator as f64).round() as u32
        } else {
            0
        };
        Some(Mode {
            width: m.width,
            height: m.height,
            hz,
        })
    })
}

/// 本机物理主显示器（非虚拟显示器，坐标 `(0, 0)`）的 GDI 名称，例如 `\\.\DISPLAY1`。
pub(super) fn primary_physical_gdi() -> Option<String> {
    let cfg = query(QDC_ONLY_ACTIVE_PATHS).ok()?;
    let mut displays = Displays::new();
    cfg.paths.iter().find_map(|p| {
        if !active(p) || displays.is_virtual(p) {
            return None;
        }
        let m = source_mode(&cfg, p)?;
        if (m.position.x, m.position.y) != (0, 0) {
            return None;
        }
        source_name(p.sourceInfo.adapterId, p.sourceInfo.id)
    })
}

/// 只留虚拟显示器在桌面上（防窥）：它已经在桌面上的接着用，不在的接上一个空着的输出，本机的显示器都撤下；
/// 虚拟显示器从 (0, 0) 起往右排，第一个是主显示器。新接上的输出不指定分辨率，由 Windows 选（驱动的首选）
pub(super) fn isolate() -> Result<()> {
    let cfg = query(QDC_ALL_PATHS)?;
    let mut displays = Displays::new();
    let mut chosen: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut sources: HashSet<Target> = HashSet::new();
    let mut targets: HashSet<Target> = HashSet::new();
    for p in &cfg.paths {
        if active(p) && displays.is_virtual(p) {
            sources.insert(source(p));
            targets.insert(target(p));
            chosen.push(*p);
        }
    }
    for p in &cfg.paths {
        if active(p)
            || !p.targetInfo.targetAvailable.as_bool()
            || !displays.is_virtual(p)
            || targets.contains(&target(p))
            || sources.contains(&source(p))
        {
            continue;
        }
        let mut q = *p;
        q.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        q.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        sources.insert(source(&q));
        targets.insert(target(&q));
        chosen.push(q);
    }
    ensure!(!chosen.is_empty(), "the virtual display isn't connected");
    // 只带上留下的这几条用到的模式（编号重排）
    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
    let mut x = 0i32;
    for q in &mut chosen {
        unsafe {
            for idx in [
                &mut q.sourceInfo.Anonymous.modeInfoIdx,
                &mut q.targetInfo.Anonymous.modeInfoIdx,
            ] {
                if *idx == DISPLAYCONFIG_PATH_MODE_IDX_INVALID {
                    continue;
                }
                let Some(m) = cfg.modes.get(*idx as usize) else {
                    *idx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                    continue;
                };
                let mut m = *m;
                if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                    m.Anonymous.sourceMode.position = POINTL { x, y: 0 };
                    x += m.Anonymous.sourceMode.width as i32;
                }
                *idx = modes.len() as u32;
                modes.push(m);
            }
        }
    }
    let r = unsafe {
        SetDisplayConfig(
            Some(&chosen),
            (!modes.is_empty()).then_some(modes.as_slice()),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
        )
    };
    if r == 0 {
        return Ok(());
    }
    // 退一步：只给路径（哪些显示器在桌面上），模式由 Windows 按它记着的或者首选的定
    for q in &mut chosen {
        q.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    }
    let again = unsafe {
        SetDisplayConfig(
            Some(&chosen),
            None,
            SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES,
        )
    };
    ensure!(again == 0, "SetDisplayConfig failed ({r}, then {again})");
    Ok(())
}

/// 保留当前在桌面上的本机显示器，同时启用虚拟显示器作为扩展副屏（不存进 Windows 显示设置数据库）。
/// 优先沿用现有物理显示器的模式并请求 Windows 补齐新虚拟路径的模式；不行时优先只提供显式路径，再退回 `SDC_TOPOLOGY_EXTEND`
pub(super) fn extend() -> Result<()> {
    let cfg = query(QDC_ALL_PATHS)?;
    let mut displays = Displays::new();
    let mut chosen: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut sources: HashSet<Target> = HashSet::new();
    let mut targets: HashSet<Target> = HashSet::new();
    let mut has_virtual = false;
    for p in &cfg.paths {
        if active(p) {
            if displays.is_virtual(p) {
                has_virtual = true;
            }
            sources.insert(source(p));
            targets.insert(target(p));
            chosen.push(*p);
        }
    }
    if !has_virtual {
        for p in &cfg.paths {
            if active(p)
                || !p.targetInfo.targetAvailable.as_bool()
                || !displays.is_virtual(p)
                || targets.contains(&target(p))
                || sources.contains(&source(p))
            {
                continue;
            }
            let mut q = *p;
            q.flags |= DISPLAYCONFIG_PATH_ACTIVE;
            q.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            sources.insert(source(&q));
            targets.insert(target(&q));
            chosen.push(q);
            has_virtual = true;
            break;
        }
    }
    ensure!(has_virtual, "the virtual display isn't connected");

    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
    for q in &mut chosen {
        unsafe {
            for idx in [
                &mut q.sourceInfo.Anonymous.modeInfoIdx,
                &mut q.targetInfo.Anonymous.modeInfoIdx,
            ] {
                if *idx == DISPLAYCONFIG_PATH_MODE_IDX_INVALID {
                    continue;
                }
                let Some(m) = cfg.modes.get(*idx as usize) else {
                    *idx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                    continue;
                };
                *idx = modes.len() as u32;
                modes.push(*m);
            }
        }
    }
    let r = unsafe {
        SetDisplayConfig(
            Some(&chosen),
            (!modes.is_empty()).then_some(modes.as_slice()),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
        )
    };
    if r == 0 && virtual_source().is_some() {
        return Ok(());
    }
    // 优先只提供显式路径（不改物理显示器原有拓扑），再退回系统原生的 SDC_TOPOLOGY_EXTEND
    for q in &mut chosen {
        q.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    }
    let again = unsafe {
        SetDisplayConfig(
            Some(&chosen),
            None,
            SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES,
        )
    };
    if again == 0 && virtual_source().is_some() {
        return Ok(());
    }
    let ext = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    ensure!(
        ext == 0 && virtual_source().is_some(),
        "SetDisplayConfig(extend) failed ({r}, supplied={again}, extend={ext}, active={})",
        virtual_source().is_some()
    );
    Ok(())
}

/// 捕获当前所有处于激活状态的物理显示器完整拓扑快照（T5：切换前落盘）。
pub(super) fn capture_snapshot(curtain_active: bool) -> Result<TopologySnapshot> {
    let cfg = query(QDC_ONLY_ACTIVE_PATHS)?;
    let mut displays = Displays::new();
    let mut saved = Vec::new();
    for p in &cfg.paths {
        if !active(p) || displays.is_virtual(p) {
            continue;
        }
        let Some(m) = source_mode(&cfg, p) else {
            continue;
        };
        let mon_inst = monitor_path(p.targetInfo.adapterId, p.targetInfo.id)
            .and_then(|path| monitor_instance(&path));
        let gdi = source_name(p.sourceInfo.adapterId, p.sourceInfo.id);
        let r = p.targetInfo.refreshRate;
        saved.push(SavedDisplay {
            adapter_luid_high: p.targetInfo.adapterId.HighPart,
            adapter_luid_low: p.targetInfo.adapterId.LowPart,
            source_id: p.sourceInfo.id,
            target_id: p.targetInfo.id,
            monitor_instance: mon_inst,
            gdi_name: gdi,
            width: m.width,
            height: m.height,
            x: m.position.x,
            y: m.position.y,
            hz_num: r.Numerator,
            hz_den: r.Denominator,
            primary: m.position.x == 0 && m.position.y == 0,
            rotation: p.targetInfo.rotation.0 as u32,
            scaling: p.targetInfo.scaling.0 as u32,
            pixel_format: m.pixelFormat.0 as u32,
        });
    }
    // 主屏排第一
    saved.sort_by_key(|d| !d.primary);
    Ok(TopologySnapshot::new(saved, curtain_active))
}

/// 按持久化的 [`TopologySnapshot`] 恢复物理主屏、分辨率、坐标与多屏布局。
pub(super) fn apply_snapshot(snap: &TopologySnapshot) -> Result<()> {
    ensure!(!snap.displays.is_empty(), "snapshot has no saved displays");
    let cfg = query(QDC_ALL_PATHS)?;
    let mut displays = Displays::new();
    let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
    let mut used_sources: HashSet<Target> = HashSet::new();
    let mut used_targets: HashSet<Target> = HashSet::new();

    for saved in &snap.displays {
        // 先按跨重启稳定的 monitor_instance 匹配，再按 (adapter LUID, target_id) 匹配
        let matched = cfg
            .paths
            .iter()
            .filter(|p| {
                p.targetInfo.targetAvailable.as_bool()
                    && !displays.is_virtual(p)
                    && displays.monitor(p) != Monitor::Missing
                    && !used_targets.contains(&target(p))
                    && !used_sources.contains(&source(p))
            })
            .find(|p| {
                if let Some(ref inst) = saved.monitor_instance {
                    let cur_inst = monitor_path(p.targetInfo.adapterId, p.targetInfo.id)
                        .and_then(|path| monitor_instance(&path));
                    if cur_inst.as_deref() == Some(inst.as_str()) {
                        return true;
                    }
                }
                p.targetInfo.adapterId.HighPart == saved.adapter_luid_high
                    && p.targetInfo.adapterId.LowPart == saved.adapter_luid_low
                    && p.targetInfo.id == saved.target_id
                    && p.sourceInfo.id == saved.source_id
            })
            .or_else(|| {
                cfg.paths.iter().find(|p| {
                    p.targetInfo.targetAvailable.as_bool()
                        && !displays.is_virtual(p)
                        && displays.monitor(p) != Monitor::Missing
                        && !used_targets.contains(&target(p))
                        && !used_sources.contains(&source(p))
                        && p.targetInfo.adapterId.HighPart == saved.adapter_luid_high
                        && p.targetInfo.adapterId.LowPart == saved.adapter_luid_low
                        && p.targetInfo.id == saved.target_id
                })
            });

        let Some(base) = matched else {
            continue;
        };
        let mut q = *base;
        q.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        q.targetInfo.rotation = DISPLAYCONFIG_ROTATION(saved.rotation as i32);
        q.targetInfo.scaling = DISPLAYCONFIG_SCALING(saved.scaling as i32);
        if saved.hz_den > 0 && saved.hz_num > 0 {
            q.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
                Numerator: saved.hz_num,
                Denominator: saved.hz_den,
            };
        } else {
            q.targetInfo.refreshRate = Default::default();
        }
        q.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_UNSPECIFIED;

        let mode_idx = modes.len() as u32;
        let mut src_mode = DISPLAYCONFIG_MODE_INFO {
            infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
            id: q.sourceInfo.id,
            adapterId: q.sourceInfo.adapterId,
            ..Default::default()
        };
        src_mode.Anonymous.sourceMode = DISPLAYCONFIG_SOURCE_MODE {
            width: saved.width,
            height: saved.height,
            pixelFormat: DISPLAYCONFIG_PIXELFORMAT(saved.pixel_format as i32),
            position: POINTL {
                x: saved.x,
                y: saved.y,
            },
        };
        modes.push(src_mode);
        q.sourceInfo.Anonymous.modeInfoIdx = mode_idx;
        q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;

        used_sources.insert(source(&q));
        used_targets.insert(target(&q));
        paths.push(q);
    }

    ensure!(
        !paths.is_empty(),
        "none of the saved physical displays are currently connected"
    );
    // 保证至少有一个坐标在 (0, 0) 作为主屏，避免主屏断开后坐标偏移导致 SetDisplayConfig 拒绝
    let has_origin = modes
        .iter()
        .any(|m| unsafe { m.Anonymous.sourceMode.position.x == 0 && m.Anonymous.sourceMode.position.y == 0 });
    if !has_origin && let Some(first) = modes.first_mut() {
        first.Anonymous.sourceMode.position = POINTL { x: 0, y: 0 };
    }

    let r = unsafe {
        SetDisplayConfig(
            Some(&paths),
            Some(&modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
        )
    };
    if r == 0 {
        return Ok(());
    }
    // 退一步：保留路径拓扑，分辨率由 Windows 按首选模式选定
    for q in &mut paths {
        q.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        q.targetInfo.refreshRate = Default::default();
    }
    let again = unsafe {
        SetDisplayConfig(
            Some(&paths),
            None,
            SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES,
        )
    };
    ensure!(
        again == 0,
        "SetDisplayConfig(snapshot) failed ({r}, then {again})"
    );
    Ok(())
}

/// 按 Windows 保存的显示数据库恢复（`SDC_USE_DATABASE_CURRENT`）
pub(super) fn apply_system_database() -> Result<()> {
    let r = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_USE_DATABASE_CURRENT) };
    ensure!(r == 0, "SetDisplayConfig(DATABASE_CURRENT) failed ({r})");
    Ok(())
}

/// 兜底 1：`SDC_TOPOLOGY_EXTEND` 强制点亮所有已连接显示器
pub(super) fn apply_extend_fallback() -> Result<()> {
    let r = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    ensure!(r == 0, "SetDisplayConfig(TOPOLOGY_EXTEND) failed ({r})");
    Ok(())
}

/// 兜底 2：`SDC_TOPOLOGY_CLONE` 强制点亮已连接物理屏；仍不行则直接点亮任意一块物理路径
pub(super) fn apply_clone_fallback() -> Result<()> {
    let r = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_CLONE) };
    if r == 0 {
        return Ok(());
    }
    // 终极兜底：构造一条干净的物理显示路径
    let cfg = query(QDC_ALL_PATHS)?;
    let mut displays = Displays::new();
    let mut chosen = Vec::new();
    let mut used_sources: HashSet<Target> = HashSet::new();
    let mut used_targets: HashSet<Target> = HashSet::new();
    for p in cfg.paths {
        if p.targetInfo.targetAvailable.as_bool()
            && !displays.is_virtual(&p)
            && displays.monitor(&p) != Monitor::Missing
            && !used_targets.contains(&target(&p))
            && !used_sources.contains(&source(&p))
        {
            let mut q = p;
            q.flags |= DISPLAYCONFIG_PATH_ACTIVE;
            q.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            q.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            q.targetInfo.refreshRate = Default::default();
            q.targetInfo.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_UNSPECIFIED;
            used_sources.insert(source(&q));
            used_targets.insert(target(&q));
            chosen.push(q);
        }
    }
    ensure!(!chosen.is_empty(), "no local display is connected");
    let fallback = unsafe {
        SetDisplayConfig(
            Some(&chosen),
            None,
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
        )
    };
    ensure!(
        fallback == 0,
        "SetDisplayConfig(CLONE={r}, explicit_physical={fallback}) failed"
    );
    Ok(())
}

/// 桌面上的第一个虚拟显示器：GDI 名字、现在的分辨率和刷新率
fn virtual_source() -> Option<(String, u32, u32, u32)> {
    let cfg = query(QDC_ONLY_ACTIVE_PATHS).ok()?;
    let mut displays = Displays::new();
    cfg.paths.iter().find_map(|p| {
        if !active(p) || !displays.is_virtual(p) {
            return None;
        }
        let m = source_mode(&cfg, p)?;
        let name = source_name(p.sourceInfo.adapterId, p.sourceInfo.id)?;
        let r = p.targetInfo.refreshRate;
        let hz = if r.Denominator > 0 {
            (r.Numerator as f64 / r.Denominator as f64).round() as u32
        } else {
            0
        };
        Some((name, m.width, m.height, hz))
    })
}

/// 接着的、在桌面上的输出一个一行：显卡和输出编号，接着没有、在不在桌面上，显卡和显示器的设备路径，认成了什么。
/// 防窥没打开时写进日志（见 `super::manager`）：看得出虚拟显示器出来了没有、认没认出来
pub(super) fn describe() -> String {
    let cfg = match query(QDC_ALL_PATHS) {
        Ok(cfg) => cfg,
        Err(e) => return format!("{e:#}"),
    };
    let mut displays = Displays::new();
    let mut out = format!("airhand device node: {:?}", displays.airhand_node);
    let mut seen: HashSet<Target> = HashSet::new();
    for p in &cfg.paths {
        let t = target(p);
        // 同一个输出在好几条路径上：在桌面上的是其中一条
        let on = cfg.paths.iter().any(|q| target(q) == t && active(q));
        let available = p.targetInfo.targetAvailable.as_bool();
        if (!available && !on) || !seen.insert(t) {
            continue;
        }
        let (adapter, id) = (p.targetInfo.adapterId, p.targetInfo.id);
        let monitor = displays.monitor(p);
        let kind = if displays.is_virtual(p) {
            "virtual"
        } else {
            "local"
        };
        out.push_str(&format!(
            "\n{:x}/{id} {kind}: available {available}, active {on}, adapter {:?}, monitor {:?} ({monitor:?})",
            t.0,
            adapter_path(adapter),
            monitor_path(adapter, id),
        ));
    }
    out
}

/// 桌面上的第一个虚拟显示器的名字，和 `DisplayInfo::name` 一样（`DISPLAY19`，没有前面的 `\\.\`）
pub(super) fn virtual_name() -> Option<String> {
    virtual_source().map(|(name, ..)| name.trim_start_matches(r"\\.\").to_string())
}

/// 桌面上的虚拟显示器换成 `mode`（分辨率或刷新率不一样的话）。只改这一次（不存进注册表）：下次启用时驱动的首选就是它
/// （见 `super::device::write_settings`），这里防止 Windows 套用以前记着的分辨率或刷新率。
/// `allow_hz_fallback` 为 true 时，若驱动拒绝目标刷新率则退回只改分辨率；为 false 时返回错误以便上层重写 `vdd_settings.xml` 后重载驱动。
/// 返回有没有虚拟显示器在桌面上（没有就是还不用改）
pub(super) fn apply_mode(mode: Mode, allow_hz_fallback: bool) -> Result<bool> {
    let Some((name, w, h, hz)) = virtual_source() else {
        return Ok(false);
    };
    let want_hz = mode.hz.clamp(24, 240);
    if (w, h) == (mode.width, mode.height) && hz > 0 && hz.abs_diff(want_hz) <= 1 {
        return Ok(true);
    }
    let mut dm = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        dmPelsWidth: mode.width,
        dmPelsHeight: mode.height,
        dmDisplayFrequency: want_hz,
        dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY,
        ..Default::default()
    };
    let name = HSTRING::from(name);
    let mut r = unsafe { ChangeDisplaySettingsExW(&name, Some(&dm), None, CDS_TYPE(0), None) };
    if r != DISP_CHANGE_SUCCESSFUL && allow_hz_fallback {
        // 驱动没有这个刷新率：只改大小
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
        r = unsafe { ChangeDisplaySettingsExW(&name, Some(&dm), None, CDS_TYPE(0), None) };
    }
    ensure!(
        r == DISP_CHANGE_SUCCESSFUL,
        "can't set the virtual display to {}x{}@{}Hz ({})",
        mode.width,
        mode.height,
        want_hz,
        r.0
    );
    // Some drivers accept ChangeDisplaySettings before the new mode is active.
    // Do not mark the request ready while Windows still reports the old size.
    for attempt in 0..=6 {
        if let Some((_, width, height, actual_hz)) = virtual_source()
            && (width, height) == (mode.width, mode.height)
            && (allow_hz_fallback || actual_hz == 0 || actual_hz.abs_diff(want_hz) <= 1)
        {
            return Ok(true);
        }
        if attempt < 6 {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
    anyhow::bail!("virtual display did not switch to {}x{}@{}Hz", mode.width, mode.height, want_hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 虚拟显示器和本机的显示器在同一块显卡下（显卡不是 Airhand 建的设备）：一个个输出各认各的
    #[test]
    fn virtual_and_physical_targets_on_the_same_gpu() {
        let mut panel = DISPLAYCONFIG_PATH_INFO::default();
        panel.targetInfo.id = 1;
        let mut vdd = panel;
        vdd.targetInfo.id = 2;
        let mut displays = Displays {
            airhand_node: None,
            adapters: HashMap::from([(luid_key(panel.targetInfo.adapterId), false)]),
            monitors: HashMap::from([
                (target(&panel), Monitor::Other),
                (target(&vdd), Monitor::Airhand),
            ]),
        };
        assert!(!displays.is_virtual(&panel));
        assert!(displays.is_virtual(&vdd));
        assert!(!displays.is_virtual(&panel));
    }

    /// 只读：列出现在的显示器、哪些是虚拟的（`cargo test --lib list_displays -- --ignored --nocapture`）
    #[test]
    #[ignore]
    fn list_displays() {
        println!("{}", describe());
        let f = super::facts(false).unwrap();
        println!("{f:#?}");
        println!("primary: {:?}", super::primary_mode());
    }

    /// 显示器的设备接口路径 → 设备实例 ID；看不懂的不猜
    #[test]
    fn monitor_instance_from_its_interface_path() {
        assert_eq!(
            super::monitor_instance(
                r"\\?\DISPLAY#XMI27B3#5&17d37f5&0&UID4355#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
            )
            .as_deref(),
            Some(r"DISPLAY\XMI27B3\5&17d37f5&0&UID4355")
        );
        assert_eq!(super::monitor_instance(""), None);
        assert_eq!(super::monitor_instance(r"DISPLAY\XMI27B3\1"), None);
        assert_eq!(super::monitor_instance(r"\\?\#{guid}"), None);
    }
}
