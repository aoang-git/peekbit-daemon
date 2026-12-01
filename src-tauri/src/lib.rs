pub mod alerts;
pub mod bridge;
pub mod collectors;
pub mod config;
pub mod device;
pub mod ingress;
pub mod pipelines;
pub mod protocol;
pub mod state;
pub mod tray;

use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};
use tracing::info;

use crate::config::DaemonConfig;
use crate::state::{AppState, DaemonRuntimeSummary};
use crate::tray::STUDIO_URL;

pub const SETTINGS_WINDOW_LABEL: &str = "settings";

/// 按需创建或聚焦设置窗；关闭窗口后 WebView2 实例会被销毁以释放内存。
pub fn open_or_focus_settings_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(existing) = app.get_webview_window(SETTINGS_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }

    let window = WebviewWindowBuilder::new(
        app,
        SETTINGS_WINDOW_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("PeekBit Daemon")
    .inner_size(900.0, 580.0)
    .min_inner_size(780.0, 520.0)
    .center()
    .decorations(false)
    .transparent(true)
    .resizable(true)
    .build()?;

    #[cfg(target_os = "windows")]
    {
        // Windows 11 优先开启浅色 Mica 云母材质，Win10 自动回退 Acrylic
        if window_vibrancy::apply_mica(&window, Some(false)).is_err() {
            let _ = window_vibrancy::apply_acrylic(&window, Some((245, 244, 240, 210)));
        }
    }

    Ok(())
}

#[tauri::command]
fn get_daemon_config(state: State<'_, AppState>) -> DaemonConfig {
    state.get_config()
}

#[tauri::command]
fn save_daemon_config(
    state: State<'_, AppState>,
    config: DaemonConfig,
) -> Result<DaemonConfig, String> {
    state.update_config(config).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_runtime_summary(state: State<'_, AppState>) -> DaemonRuntimeSummary {
    state.get_summary()
}

#[tauri::command]
fn open_studio_url() -> Result<(), String> {
    open::that(STUDIO_URL).map_err(|e| format!("无法打开浏览器: {e}"))
}

#[tauri::command]
fn window_minimize(window: tauri::WebviewWindow) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

#[tauri::command]
fn window_toggle_maximize(window: tauri::WebviewWindow) -> Result<(), String> {
    let is_max = window.is_maximized().map_err(|e| e.to_string())?;
    if is_max {
        window.unmaximize().map_err(|e| e.to_string())
    } else {
        window.maximize().map_err(|e| e.to_string())
    }
}

#[tauri::command]
fn window_close_destroy(window: tauri::WebviewWindow) -> Result<(), String> {
    // 真正销毁设置窗以释放 WebView2 渲染进程，后台纯 Rust 继续常驻托盘
    window.destroy().map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "peekbit_daemon_lib=info".into()),
        )
        .try_init();

    let app = tauri::Builder::default()
        .manage(AppState::init())
        .invoke_handler(tauri::generate_handler![
            get_daemon_config,
            save_daemon_config,
            get_runtime_summary,
            open_studio_url,
            window_minimize,
            window_toggle_maximize,
            window_close_destroy,
        ])
        .setup(|app| {
            tray::setup_tray(app.handle())?;
            // 首次启动展示设置窗，关闭后自动销毁缩回系统托盘
            open_or_focus_settings_window(app.handle())?;
            info!("PeekBit Daemon 启动完成");
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("构建 PeekBit Daemon Tauri 应用失败");

    app.run(|_app_handle, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            // 窗口全部销毁时不退出进程（code == None），仅托盘显式调用 app.exit(0) 时退出
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
