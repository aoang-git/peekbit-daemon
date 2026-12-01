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

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};
use tracing::info;

use crate::collectors::resolve_tag_assignments;
use crate::config::DaemonConfig;
use crate::device::{
    scan_serial_ports, HardwareDisplayPatch, HardwareDisplaySettings, SerialPortInfo,
};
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
fn get_daemon_config(state: State<'_, Arc<AppState>>) -> DaemonConfig {
    state.get_config()
}

#[tauri::command]
fn save_daemon_config(
    state: State<'_, Arc<AppState>>,
    config: DaemonConfig,
) -> Result<DaemonConfig, String> {
    state.update_config(config).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_runtime_summary(state: State<'_, Arc<AppState>>) -> DaemonRuntimeSummary {
    state.get_summary()
}

#[tauri::command]
fn list_serial_ports() -> Vec<SerialPortInfo> {
    scan_serial_ports()
}

#[tauri::command]
fn connect_serial_port(
    state: State<'_, Arc<AppState>>,
    port_name: String,
) -> Result<DaemonRuntimeSummary, String> {
    let cfg = state.get_config();
    state
        .device
        .manual_connect(&port_name, &cfg)
        .map_err(|e| e.to_string())?;
    Ok(state.get_summary())
}

#[tauri::command]
fn disconnect_device(state: State<'_, Arc<AppState>>) -> DaemonRuntimeSummary {
    state.device.manual_disconnect();
    state.get_summary()
}

#[tauri::command]
fn sync_device_time(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.device.sync_time_now().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_hardware_display_settings(
    state: State<'_, Arc<AppState>>,
    refresh: Option<bool>,
) -> HardwareDisplaySettings {
    state
        .device
        .get_hardware_display_settings(refresh.unwrap_or(false))
}

#[tauri::command]
fn preview_hardware_brightness(
    state: State<'_, Arc<AppState>>,
    percent: u8,
    enabled: bool,
) -> Result<(), String> {
    state
        .device
        .preview_brightness(percent, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn apply_hardware_display_settings(
    state: State<'_, Arc<AppState>>,
    patch: HardwareDisplayPatch,
) -> Result<HardwareDisplaySettings, String> {
    state
        .device
        .apply_hardware_display_settings(patch)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_online_tag_previews(state: State<'_, Arc<AppState>>) -> BTreeMap<String, String> {
    let cfg = state.get_config();
    state.collector.collect_all(&cfg.collectors.online_tags)
}

#[tauri::command]
fn push_online_tags_now(state: State<'_, Arc<AppState>>) -> Result<BTreeMap<String, String>, String> {
    let cfg = state.get_config();
    let sum = state.get_summary();
    let previews = state.collector.collect_all(&cfg.collectors.online_tags);
    if sum.device_connected && sum.capabilities.supports_online_tags {
        let assignments = resolve_tag_assignments(&cfg.collectors.online_tags, &previews);
        state
            .device
            .push_online_tags(&assignments, cfg.collectors.online_tags_enabled)
            .map_err(|e| e.to_string())?;
    }
    Ok(previews)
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

    let shared_state = AppState::init();
    let daemon_state = Arc::clone(&shared_state);

    let app = tauri::Builder::default()
        .manage(shared_state)
        .invoke_handler(tauri::generate_handler![
            get_daemon_config,
            save_daemon_config,
            get_runtime_summary,
            list_serial_ports,
            connect_serial_port,
            disconnect_device,
            sync_device_time,
            get_hardware_display_settings,
            preview_hardware_brightness,
            apply_hardware_display_settings,
            get_online_tag_previews,
            push_online_tags_now,
            open_studio_url,
            window_minimize,
            window_toggle_maximize,
            window_close_destroy,
        ])
        .setup(move |app| {
            tray::setup_tray(app.handle())?;
            open_or_focus_settings_window(app.handle())?;

            // 启动独立的设备守护线程（串口心跳 + 自动扫描连接 + 5s 在线标签接管推送）
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut last_tag_push = Instant::now() - Duration::from_secs(10);
                loop {
                    let cfg = daemon_state.get_config();
                    let changed = daemon_state.device.daemon_tick(&cfg);
                    let sum = daemon_state.get_summary();
                    if changed {
                        if let Some(tray) = handle.tray_by_id("main-tray") {
                            let tip = if let Some(ref port) = sum.port_name {
                                format!("PeekBit Daemon · 已连接 ({port})")
                            } else if sum.manual_disconnect_latched {
                                "PeekBit Daemon · 已手动断开".to_string()
                            } else {
                                "PeekBit Daemon · 等待设备连接".to_string()
                            };
                            let _ = tray.set_tooltip(Some(tip));
                        }
                    }

                    // 仅在 Clock + Agent 固件在线且已连接时执行 5s 周期在线标签接管推送
                    if sum.device_connected
                        && sum.capabilities.supports_online_tags
                        && (changed || last_tag_push.elapsed() >= Duration::from_secs(5))
                    {
                        let previews = daemon_state
                            .collector
                            .collect_all(&cfg.collectors.online_tags);
                        let assignments =
                            resolve_tag_assignments(&cfg.collectors.online_tags, &previews);
                        let _ = daemon_state
                            .device
                            .push_online_tags(&assignments, cfg.collectors.online_tags_enabled);
                        last_tag_push = Instant::now();
                    }

                    std::thread::sleep(Duration::from_millis(1500));
                }
            });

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
