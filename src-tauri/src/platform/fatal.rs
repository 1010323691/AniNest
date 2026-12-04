//! 启动失败时的系统级提示。Windows 发布版没有控制台，必须弹出对话框。

pub fn show_fatal(message: &str) {
    eprintln!("AniNest 启动失败：{message}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let text = wide(&format!("AniNest 无法启动：\n\n{message}\n\n详细信息请查看日志目录。"));
        let title = wide("AniNest");
        // SAFETY: 两个指针均指向以 0 结尾、在调用期间有效的 UTF-16 缓冲区
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
}
