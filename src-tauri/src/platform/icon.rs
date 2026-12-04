//! Windows 上的窗口与托盘图标：按当前 DPI 从 exe 内嵌的多尺寸图标里取最合适的一张。
//!
//! Tauri 只用 `icon.ico` 的第一项生成一张位图，同时用作窗口图标和托盘图标，
//! 任务栏、Alt+Tab 与托盘都要由系统缩放，在高缩放比例下发虚。
//! tauri-build 已把完整的 `icon.ico` 以资源 ID 32512 嵌入 exe，这里按需要的尺寸重新加载。

use std::sync::Mutex;

use tauri::{AppHandle, Runtime};
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, HICON, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON, SendMessageW, WM_SETICON,
};

use super::tray::TRAY_ID;

/// tauri-build 嵌入应用图标所用的资源 ID
const ICON_RESOURCE_ID: u16 = 32512;

/// 上一次设置给窗口的图标（大、小），替换后销毁，避免 DPI 变化时泄漏句柄
static WINDOW_ICONS: Mutex<Vec<(isize, usize)>> = Mutex::new(Vec::new());

fn load_icon(size: i32) -> HICON {
    // 资源 ID 以 MAKEINTRESOURCE 形式传入：整数值直接作为指针
    unsafe {
        LoadImageW(
            GetModuleHandleW(std::ptr::null()),
            ICON_RESOURCE_ID as usize as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        ) as HICON
    }
}

/// 给窗口设置与其所在显示器 DPI 匹配的大、小图标；`hwnd` 取自 `Window::hwnd()` / `WebviewWindow::hwnd()`
pub fn apply_to_window(hwnd: *mut std::ffi::c_void) {
    let hwnd = hwnd as HWND;
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let mut created = Vec::new();
    for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        let icon = load_icon(unsafe { GetSystemMetricsForDpi(metric, dpi) });
        if icon.is_null() {
            continue;
        }
        unsafe { SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize) };
        created.push((hwnd as isize, icon as usize));
    }
    let mut prev = WINDOW_ICONS.lock().unwrap_or_else(|e| e.into_inner());
    // 只销毁同一窗口上被替换掉的、由这里创建的图标
    let (stale, keep): (Vec<_>, Vec<_>) = prev.drain(..).partition(|(h, _)| *h == hwnd as isize);
    *prev = keep;
    prev.extend(created);
    drop(prev);
    for (_, icon) in stale {
        unsafe { DestroyIcon(icon as HICON) };
    }
}

/// 主显示器当前的 DPI。`GetDpiForSystem` 在进程启动时就固定了，运行中改缩放比例后取不到新值
fn primary_monitor_dpi() -> u32 {
    let (mut x, mut y) = (0u32, 0u32);
    let ok = unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y)
    };
    if ok == 0 && x > 0 { x } else { unsafe { GetDpiForSystem() } }
}

/// 托盘图标按主显示器（任务栏所在）的当前 DPI 取小图标尺寸（100% 为 16px，150% 为 24px）
pub fn apply_to_tray<R: Runtime>(app: &AppHandle<R>) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, primary_monitor_dpi()) }.max(16) as u32;
    let _ = tray.with_inner_tray_icon(move |inner| match tray_icon::Icon::from_resource(ICON_RESOURCE_ID, Some((size, size))) {
        Ok(icon) => {
            if let Err(e) = inner.set_icon(Some(icon)) {
                tracing::warn!(error = %e, "设置托盘图标失败");
            }
        }
        Err(e) => tracing::warn!(error = %e, "加载托盘图标失败"),
    });
}
