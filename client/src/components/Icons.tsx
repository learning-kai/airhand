// 内联线性图标（24×24，currentColor），不依赖任何图标库
import type { SVGProps } from "react";

type P = SVGProps<SVGSVGElement> & { size?: number };

function base({ size = 18, ...rest }: P, children: React.ReactNode) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      {...rest}
    >
      {children}
    </svg>
  );
}

export const IconPlus = (p: P) => base(p, <path d="M12 5v14M5 12h14" />);
/** 鼠标（鼠标菜单：自动模式） */
export const IconMouse = (p: P) =>
  base(
    p,
    <>
      <rect x="6" y="3" width="12" height="18" rx="6" />
      <path d="M12 7v4" />
    </>,
  );
/** 指针箭头（鼠标菜单：桌面模式） */
export const IconPointer = (p: P) => base(p, <path d="M6 3.5v15l4.2-4.1 2.9 6.4 2.6-1.2-2.9-6.3h5.7z" />);
/** 手柄（鼠标菜单：游戏模式） */
export const IconGamepad = (p: P) =>
  base(
    p,
    <>
      <path d="M7.5 7h9a4.5 4.5 0 0 1 4.4 5.4l-.9 4.3a2.3 2.3 0 0 1-4 1L14.3 16H9.7L8 17.7a2.3 2.3 0 0 1-4-1l-.9-4.3A4.5 4.5 0 0 1 7.5 7z" />
      <path d="M8 10v3M6.5 11.5h3" />
      <path d="M15.5 10.5h.01M17 12.5h.01" />
    </>,
  );
export const IconGrid = (p: P) =>
  base(
    p,
    <>
      <rect x="3.5" y="3.5" width="7" height="7" rx="1.6" />
      <rect x="13.5" y="3.5" width="7" height="7" rx="1.6" />
      <rect x="3.5" y="13.5" width="7" height="7" rx="1.6" />
      <rect x="13.5" y="13.5" width="7" height="7" rx="1.6" />
    </>,
  );
export const IconMonitor = (p: P) =>
  base(
    p,
    <>
      <rect x="2.5" y="3.5" width="19" height="13" rx="2.2" />
      <path d="M8 20.5h8M12 16.5v4" />
    </>,
  );
export const IconClose = (p: P) => base(p, <path d="M6 6l12 12M18 6L6 18" />);
/** 放到单独的窗口里（弹出窗口） */
export const IconPopOut = (p: P) =>
  base(p, <path d="M13.5 4.5h6v6M19.5 4.5L11 13M17.5 14v4a1.5 1.5 0 0 1-1.5 1.5H6A1.5 1.5 0 0 1 4.5 18V8A1.5 1.5 0 0 1 6 6.5h4" />);
/** 放回主窗口 */
export const IconPopIn = (p: P) =>
  base(p, <path d="M19.5 4.5L12 12M12 7v5h5M17.5 14v4a1.5 1.5 0 0 1-1.5 1.5H6A1.5 1.5 0 0 1 4.5 18V8A1.5 1.5 0 0 1 6 6.5h4" />);
export const IconSliders = (p: P) =>
  base(
    p,
    <>
      <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
      <circle cx="16" cy="6" r="2" />
      <circle cx="10" cy="12" r="2" />
      <circle cx="18" cy="18" r="2" />
    </>,
  );
export const IconKeyboard = (p: P) =>
  base(
    p,
    <>
      <rect x="2.5" y="5.5" width="19" height="13" rx="2.2" />
      <path d="M6.5 9.5h.01M10 9.5h.01M13.5 9.5h.01M17 9.5h.01M6.5 12.5h.01M17 12.5h.01M8 15.5h8M10 12.5h4" />
    </>,
  );
export const IconClipboard = (p: P) =>
  base(
    p,
    <>
      <rect x="5.5" y="4.5" width="13" height="16" rx="2" />
      <path d="M9 4.5V3.8c0-.7.5-1.3 1.2-1.3h3.6c.7 0 1.2.6 1.2 1.3v.7M9 10h6M9 14h4" />
    </>,
  );
export const IconVolume = (p: P) =>
  base(
    p,
    <>
      <path d="M4 9.5h3.2L12 5.5v13l-4.8-4H4z" />
      <path d="M15.5 9.2a4 4 0 0 1 0 5.6M18.3 6.6a7.6 7.6 0 0 1 0 10.8" />
    </>,
  );
export const IconVolumeOff = (p: P) =>
  base(
    p,
    <>
      <path d="M4 9.5h3.2L12 5.5v13l-4.8-4H4z" />
      <path d="M16 9.5l5 5M21 9.5l-5 5" />
    </>,
  );
/** 麦克风（把本机的麦克风发给对方） */
export const IconMic = (p: P) =>
  base(
    p,
    <>
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21M9 21h6" />
    </>,
  );
export const IconMicOff = (p: P) =>
  base(
    p,
    <>
      <path d="M15 9.5V6a3 3 0 0 0-5.7-1.3M9 9v2a3 3 0 0 0 4.6 2.5" />
      <path d="M5.5 11a6.5 6.5 0 0 0 10.4 5.2M18.4 12.6c.07-.5.1-1 .1-1.6M12 17.5V21M9 21h6M4 4l16 16" />
    </>,
  );
/** 盾牌里一只闭着的眼睛（防窥模式开着：对方的屏幕看不到） */
export const IconShield = (p: P) =>
  base(
    p,
    <>
      <path d="M12 3l7.5 3v5.5c0 4.6-3.2 8.3-7.5 9.5-4.3-1.2-7.5-4.9-7.5-9.5V6z" />
      <path d="M8.5 11.5c1.9 2 5.1 2 7 0M10 13.6l-.7 1.1M14 13.6l.7 1.1" />
    </>,
  );
/** 空的盾牌（防窥模式关着） */
export const IconShieldOff = (p: P) =>
  base(
    p,
    <>
      <path d="M12 3l7.5 3v5.5c0 4.6-3.2 8.3-7.5 9.5-4.3-1.2-7.5-4.9-7.5-9.5V6z" />
      <path d="M9 12h6" />
    </>,
  );
export const IconExpand = (p: P) => base(p, <path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" />);
export const IconShrink = (p: P) => base(p, <path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5" />);
export const IconPower = (p: P) => base(p, <path d="M12 3v8M6.4 6.6a8 8 0 1 0 11.2 0" />);
export const IconRotatePhone = (p: P) => base(p, <>
  <rect x="7.5" y="3.5" width="9" height="17" rx="2" transform="rotate(-42 12 12)" />
  <path d="M15 2a8 8 0 0 1 7 7m0 0V5m0 4h-4M9 22a8 8 0 0 1-7-7m0 0v4m0-4h4" />
</>);
export const IconDisconnect = (p: P) => base(p,
  <path d="m9 6 2-2a6 6 0 0 1 9 8l-2 2M6 10l-2 2a6 6 0 0 0 9 8l2-2M2 2l20 20" />);
export const IconKey = (p: P) => base(p, <path d="M14 3.5a5.5 5.5 0 1 1-3.8 9.5L7 16.2V19H4v2H2.5v-4l6.6-6.6A5.5 5.5 0 0 1 14 3.5ZM15.5 7.5h.01" />);
export const IconRefresh = (p: P) =>
  base(p, <path d="M20 11a8 8 0 0 0-14.6-4.5M4 4v4h4M4 13a8 8 0 0 0 14.6 4.5M20 20v-4h-4" />);
export const IconChevron = (p: P) => base(p, <path d="M6 9l6 6 6-6" />);
export const IconSwap = (p: P) => base(p, <path d="M7 4L3 8l4 4M3 8h14M17 20l4-4-4-4M21 16H7" />);
export const IconFit = (p: P) =>
  base(
    p,
    <>
      <rect x="3" y="5" width="18" height="14" rx="2" />
      <path d="M8 12h8M8 12l2-2M8 12l2 2M16 12l-2-2M16 12l-2 2" />
    </>,
  );
export const IconBolt = (p: P) => base(p, <path d="M13 2.5L4.5 13.5H12l-1 8 8.5-11H12l1-8z" />);
export const IconCpu = (p: P) =>
  base(
    p,
    <>
      <rect x="6" y="6" width="12" height="12" rx="2" />
      <path d="M9 2.5v3M15 2.5v3M9 18.5v3M15 18.5v3M2.5 9h3M2.5 15h3M18.5 9h3M18.5 15h3" />
    </>,
  );
/** 说明（ⓘ）：鼠标停在上面看详细说明 */
export const IconInfo = (p: P) =>
  base(
    p,
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 11v5.5M12 7.5h.01" />
    </>,
  );
export const IconWarn = (p: P) =>
  base(p, <path d="M12 3.5l9.5 16.5h-19L12 3.5zM12 10v4.5M12 17.5h.01" />);
export const IconHistory = (p: P) =>
  base(p, <path d="M3.5 12a8.5 8.5 0 1 0 2.5-6M3.5 4v4h4M12 7.5V12l3 2" />);
export const IconArrowRight = (p: P) => base(p, <path d="M5 12h14M13 6l6 6-6 6" />);
export const IconPencil = (p: P) => base(p, <path d="M4 20h4L19 9l-4-4L4 16v4zM13.5 6.5l4 4" />);
/** 设置（标签栏右侧的主菜单） */
export const IconSettings = (p: P) =>
  base(
    p,
    <>
      <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
      <circle cx="12" cy="12" r="3" />
    </>,
  );
/** 中转服务器 */
export const IconServer = (p: P) =>
  base(
    p,
    <>
      <rect x="3.5" y="4" width="17" height="6.5" rx="2" />
      <rect x="3.5" y="13.5" width="17" height="6.5" rx="2" />
      <path d="M7.5 7.25h.01M7.5 16.75h.01M11 7.25h5.5M11 16.75h5.5" />
    </>,
  );
export const IconCopy = (p: P) =>
  base(
    p,
    <>
      <rect x="8.5" y="8.5" width="12" height="12" rx="2.2" />
      <path d="M15.5 8.5V5.7c0-1.2-1-2.2-2.2-2.2H5.7c-1.2 0-2.2 1-2.2 2.2v7.6c0 1.2 1 2.2 2.2 2.2h2.8" />
    </>,
  );
export const IconCheck = (p: P) => base(p, <path d="M5 12.5l4.5 4.5L19 7.5" />);
export const IconSearch = (p: P) =>
  base(
    p,
    <>
      <circle cx="11" cy="11" r="6.5" />
      <path d="M16 16l4.5 4.5" />
    </>,
  );
/** 云同步（WebDAV） */
export const IconCloud = (p: P) =>
  base(
    p,
    <>
      <path d="M7 18.5h10a4 4 0 0 0 .6-7.95A5.5 5.5 0 0 0 7 9a4.5 4.5 0 0 0 0 9.5z" />
    </>,
  );
/** 上传到云端（备份） */
export const IconCloudUpload = (p: P) =>
  base(
    p,
    <>
      <path d="M8 18.5H7a4.5 4.5 0 0 1 0-9A5.5 5.5 0 0 1 17.6 10.55a4 4 0 0 1-.6 7.95h-1" />
      <path d="M12 13v7M9.5 15.5L12 13l2.5 2.5" />
    </>,
  );
/** 从云端下载（恢复） */
export const IconCloudDownload = (p: P) =>
  base(
    p,
    <>
      <path d="M8 18.5H7a4.5 4.5 0 0 1 0-9A5.5 5.5 0 0 1 17.6 10.55a4 4 0 0 1-.6 7.95h-1" />
      <path d="M12 12.5v7M9.5 17l2.5 2.5 2.5-2.5" />
    </>,
  );
/** 地球（语言） */
export const IconGlobe = (p: P) =>
  base(
    p,
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M3.5 12h17M12 3a13 13 0 0 1 0 18M12 3a13 13 0 0 0 0 18" />
    </>,
  );
/** 文档（配置文件） */
export const IconFileText = (p: P) =>
  base(
    p,
    <>
      <path d="M7 3.5h7l4.5 4.5v12.5a1.5 1.5 0 0 1-1.5 1.5H7a1.5 1.5 0 0 1-1.5-1.5V5A1.5 1.5 0 0 1 7 3.5z" />
      <path d="M14 3.5V8h4.5M9 12.5h6M9 16h4" />
    </>,
  );
/** 耳机（静音被控端本机，仅在控制端听） */
export const IconHeadphones = (p: P) =>
  base(
    p,
    <>
      <path d="M4 13a8 8 0 0 1 16 0" />
      <rect x="3" y="13" width="4" height="6.5" rx="1.8" />
      <rect x="17" y="13" width="4" height="6.5" rx="1.8" />
    </>,
  );
/** 更新下载 */
export const IconSparkle = (p: P) =>
  base(
    p,
    <>
      <path d="M12 3l2.2 5.8L20 11l-5.8 2.2L12 19l-2.2-5.8L4 11l5.8-2.2z" />
    </>,
  );

/** 二维码 */
export const IconQr = (p: P) =>
  base(
    p,
    <>
      <rect x="3.5" y="3.5" width="6.5" height="6.5" rx="1" />
      <rect x="14" y="3.5" width="6.5" height="6.5" rx="1" />
      <rect x="3.5" y="14" width="6.5" height="6.5" rx="1" />
      <path d="M14 14h2.5v2.5H14zM18 14h2.5v2.5M14 18h2.5v2.5M18 18h2.5v2.5" />
    </>,
  );

/** 文件快传 / ScanDrop */
export const IconDrop = (p: P) =>
  base(
    p,
    <>
      <path d="M12 3.5v11M8 7.5l4-4 4 4" />
      <path d="M4.5 14.5v3a3 3 0 0 0 3 3h9a3 3 0 0 0 3-3v-3" />
    </>,
  );

/** 眼睛（显示/隐藏配对码） */
export const IconEye = (p: P) =>
  base(
    p,
    <>
      <path d="M2.5 12s3.5-6.5 9.5-6.5 9.5 6.5 9.5 6.5-3.5 6.5-9.5 6.5S2.5 12 2.5 12z" />
      <circle cx="12" cy="12" r="2.8" />
    </>,
  );

/** 隐藏密码 */
export const IconEyeOff = (p: P) =>
  base(
    p,
    <>
      <path d="M3 3l18 18" />
      <path d="M10.58 10.58a2.8 2.8 0 0 0 2.84 2.84" />
      <path d="M9.36 5.36A9.8 9.8 0 0 1 12 5c6 0 9.5 7 9.5 7a17.2 17.2 0 0 1-3.17 4.21" />
      <path d="M6.61 6.61A16.8 16.8 0 0 0 2.5 12s3.5 7 9.5 7c1.6 0 3.04-.4 4.3-1.06" />
    </>,
  );

/** 外链 / 打开系统设置 */
export const IconExternal = (p: P) =>
  base(p, <path d="M14 4.5h5.5V10M19.5 4.5L11 13M16.5 13.5v4a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h4" />);

/** 锁（锁屏） */
export const IconLock = (p: P) =>
  base(
    p,
    <>
      <rect x="5" y="11" width="14" height="9.5" rx="2.2" />
      <path d="M8 11V7.5a4 4 0 0 1 8 0V11" />
    </>,
  );

/** 月亮（睡眠） */
export const IconMoon = (p: P) =>
  base(p, <path d="M19.5 14.5A7.5 7.5 0 0 1 9.5 4.5a7.5 7.5 0 1 0 10 10z" />);

/** 三个点（更多操作） */
export const IconMore = (p: P) =>
  base(
    p,
    <>
      <circle cx="12" cy="5.5" r="1.3" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.3" fill="currentColor" stroke="none" />
      <circle cx="12" cy="18.5" r="1.3" fill="currentColor" stroke="none" />
    </>,
  );

/** 文件夹（远端文件浏览器） */
export const IconFolder = (p: P) =>
  base(p, <path d="M3.5 7a2 2 0 0 1 2-2h4.2l2 2.2h6.8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" />);

/** 终端（远端命令行） */
export const IconTerminal = (p: P) =>
  base(
    p,
    <>
      <rect x="3" y="4.5" width="18" height="15" rx="2.2" />
      <path d="M7.5 9.5l3 2.5-3 2.5M12.5 14.5h4" />
    </>,
  );

/** 列表视图 */
export const IconList = (p: P) =>
  base(
    p,
    <>
      <path d="M8 6.5h12M8 12h12M8 17.5h12" />
      <circle cx="4.5" cy="6.5" r="1" fill="currentColor" stroke="none" />
      <circle cx="4.5" cy="12" r="1" fill="currentColor" stroke="none" />
      <circle cx="4.5" cy="17.5" r="1" fill="currentColor" stroke="none" />
    </>,
  );

/** 收藏 / 置顶星标 */
export const IconStar = ({ filled, ...rest }: P & { filled?: boolean }) =>
  base(
    rest,
    <path
      d="M12 3.8l2.5 5.1 5.6.8-4.1 4 1 5.6L12 16.6l-5 2.7 1-5.6-4.1-4 5.6-.8z"
      fill={filled ? "currentColor" : "none"}
    />,
  );

// 窗口按钮：细线图标（10×10），与 Windows 11 的标题栏按钮一致
function win(children: React.ReactNode) {
  return (
    <svg width={10} height={10} viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth={1} aria-hidden>
      {children}
    </svg>
  );
}
export const IconWinMinimize = () => win(<path d="M0 5h10" />);
export const IconWinMaximize = () => win(<rect x="0.5" y="0.5" width="9" height="9" rx="1.2" />);
export const IconWinRestore = () =>
  win(
    <>
      <rect x="0.5" y="2.5" width="7" height="7" rx="1.2" />
      <path d="M2.5 2.5v-.8c0-.66.54-1.2 1.2-1.2h4.6c.66 0 1.2.54 1.2 1.2v4.6c0 .66-.54 1.2-1.2 1.2h-.8" />
    </>,
  );
export const IconWinClose = () => win(<path d="M.5.5l9 9M9.5.5l-9 9" />);
