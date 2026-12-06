use tauri::AppHandle;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

use super::window::show_main;
use crate::config::Language;
use crate::core::AppResult;

pub const TRAY_ID: &str = "main";

/// 托盘菜单文案：（打开、退出、悬停提示）
fn labels(language: Language) -> (&'static str, &'static str, &'static str) {
    match language {
        Language::ZhCn => ("打开 AniNest", "退出", "AniNest 番栖"),
        Language::EnUs => ("Open AniNest", "Quit", "AniNest"),
    }
}

fn menu(app: &AppHandle, language: Language) -> AppResult<Menu<tauri::Wry>> {
    let (show, quit, _) = labels(language);
    let show = MenuItem::with_id(app, "show", show, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit, true, None::<&str>)?;
    Ok(Menu::with_items(app, &[&show, &quit])?)
}

/// 切换界面语言后重建托盘菜单
pub fn set_language(app: &AppHandle, language: Language) -> AppResult<()> {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        tray.set_menu(Some(menu(app, language)?))?;
        tray.set_tooltip(Some(labels(language).2))?;
    }
    Ok(())
}

pub fn install(app: &AppHandle, language: Language) -> AppResult<()> {
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(labels(language).2)
        .menu(&menu(app, language)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    // macOS 菜单栏用单色模板图（黑色线稿 + 透明底，18pt @2x），系统按浅色/深色菜单栏自动着色，与其他菜单栏图标一致
    #[cfg(target_os = "macos")]
    {
        builder = builder.icon(tauri::include_image!("icons/tray-template.png")).icon_as_template(true);
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    // 默认图标只有一种尺寸，Windows 上换成按 DPI 取的清晰版本
    #[cfg(windows)]
    super::icon::apply_to_tray(app);
    Ok(())
}
