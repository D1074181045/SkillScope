//! 最小化或關閉視窗時，改為縮到系統匣（macOS 為選單列）。

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use tauri::{
    AppHandle, Manager, State, Window, WindowEvent,
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

const ID: &str = "main";

/// 選擇和主題一樣存在畫面的 localStorage，開啟時由畫面傳入。
/// 不放資料庫：套用或備份占用資料庫時，按關閉會卡住視窗。
#[derive(Default)]
pub struct Hide {
    minimize: AtomicBool,
    close: AtomicBool,
}

/// 刻意不用 `async`：系統匣圖示必須在主執行緒建立。
#[tauri::command]
pub fn set_tray(
    app: AppHandle,
    hide: State<'_, Hide>,
    minimize: bool,
    close: bool,
) -> Result<(), String> {
    let needed = minimize || close;
    match app.tray_by_id(ID) {
        Some(tray) => tray.set_visible(needed),
        None if needed => build(&app),
        None => Ok(()),
    }
    .map_err(|error| format!("無法使用系統匣：{error}"))?;
    // 圖示確定存在才改，否則視窗藏起來後就叫不回來。
    hide.minimize.store(minimize, Relaxed);
    hide.close.store(close, Relaxed);
    Ok(())
}

fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItemBuilder::with_id("open", "開啟 SkillScope").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "結束").build(app)?;
    let menu = MenuBuilder::new(app).items(&[&open, &quit]).build()?;
    let mut tray = TrayIconBuilder::with_id(ID)
        .tooltip("SkillScope")
        .menu(&menu)
        // macOS 的習慣是按一下就開選單。
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app),
            "quit" => close(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && !cfg!(target_os = "macos")
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// 關掉視窗而不是直接結束程式，localStorage 才會寫入磁碟。
fn close(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(window) if window.destroy().is_ok() => {}
        _ => app.exit(0),
    }
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let hide = window.state::<Hide>();
    match event {
        WindowEvent::CloseRequested { api, .. }
            if hide.close.load(Relaxed) && window.hide().is_ok() =>
        {
            api.prevent_close();
        }
        WindowEvent::Resized(_)
            if hide.minimize.load(Relaxed) && window.is_minimized().unwrap_or(false) =>
        {
            let _ = window.hide();
        }
        _ => {}
    }
}
