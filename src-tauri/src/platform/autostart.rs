use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;

use crate::core::{AppError, AppResult};

/// 开机自启时附带的参数：启动后直接进入托盘，不弹出主窗口。
pub const MINIMIZED_ARG: &str = "--minimized";

pub fn set_enabled(app: &AppHandle, enabled: bool) -> AppResult<()> {
    let manager = app.autolaunch();
    let result = if enabled { manager.enable() } else { manager.disable() };
    result.map_err(|e| AppError::Platform(format!("设置开机启动失败：{e}")))
}

pub fn launched_minimized() -> bool {
    std::env::args().any(|a| a == MINIMIZED_ARG)
}

pub fn is_enabled(app: &AppHandle) -> Option<bool> {
    app.autolaunch().is_enabled().ok()
}
