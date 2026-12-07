//! 桌面版（Tauri）专属：窗口、托盘、开机启动、系统对话框、自动更新。服务端版不编译这些模块。

pub mod autostart;
pub mod desktop;
pub mod fatal;
#[cfg(windows)]
pub mod icon;
pub mod remote;
pub mod tray;
pub mod updater;
pub mod window;
