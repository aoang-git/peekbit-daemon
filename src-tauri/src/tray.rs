use std::sync::Arc;

use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager,
};

use crate::open_or_focus_settings_window;
use crate::state::AppState;

pub const STUDIO_URL: &str = "https://peekbit.aoangen.top";

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let status_item = MenuItem::with_id(
        app,
        "status",
        "PeekBit Daemon · 等待设备连接",
        false,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let open_item = MenuItem::with_id(app, "open", "打开控制面板", true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, "sync_time", "立即校时", true, None::<&str>)?;
    let studio_item =
        MenuItem::with_id(app, "studio", "打开 PeekBit Studio ↗", true, None::<&str>)?;
    let update_item = MenuItem::with_id(app, "check_update", "检查更新", true, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 PeekBit Daemon", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &status_item,
            &sep1,
            &open_item,
            &sync_item,
            &studio_item,
            &update_item,
            &sep2,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("PeekBit Daemon")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                let _ = open_or_focus_settings_window(app);
            }
            "sync_time" => {
                let state = app.state::<Arc<AppState>>();
                let _ = state.device.sync_time_now();
            }
            "studio" => {
                let _ = open::that(STUDIO_URL);
            }
            "check_update" => {
                let _ = open_or_focus_settings_window(app);
                let _ = app.emit("tray-check-update", ());
            }
            "quit" => {
                let state = app.state::<Arc<AppState>>();
                state.device.manual_disconnect();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = open_or_focus_settings_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}
