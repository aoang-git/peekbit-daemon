pub mod alerts;
pub mod autostart;
pub mod bridge;
pub mod collectors;
pub mod compat;
pub mod config;
pub mod device;
pub mod ingress;
pub mod pipelines;
pub mod protocol;
pub mod registry;
pub mod renderer;
pub mod script_engine;
pub mod state;
pub mod tray;
pub mod updater;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};
use tracing::info;

use crate::alerts::{resolve_buzzer_sound, steps_from_config, ReminderRuntimeStatus};
use crate::collectors::{resolve_tag_assignments, TagPreviewResult};
use crate::config::{BuzzerStepConfig, DaemonConfig, OnlineTagFormat, ReminderRuleConfig};
use crate::device::{
    scan_serial_ports, HardwareDisplayPatch, HardwareDisplaySettings, HardwareFaceResources,
    OfflineTagsSettings, SerialPortInfo,
};
use crate::ingress::{
    resolve_connection_file_path, spawn_agent_ingress_loop, AgentIngressSnapshot,
};
use crate::registry::RegistryState;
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
    .title("PeekBit")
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

fn apply_config_side_effects(
    state: &Arc<AppState>,
    prev: &DaemonConfig,
    saved: &DaemonConfig,
) -> Result<(), String> {
    if prev.device.auto_start != saved.device.auto_start {
        autostart::sync_autostart(saved.device.auto_start)?;
    }
    if prev.agent_runtime.enabled != saved.agent_runtime.enabled
        || prev.agent_runtime.runtime_dir != saved.agent_runtime.runtime_dir
    {
        state.ingress.trigger_reconnect();
    }
    state.scripts.trigger_refresh();
    let state_bg = Arc::clone(state);
    let saved_bg = saved.clone();
    // 异步在后台线程同步在线标签，绝不阻塞 UI 输入与配置保存
    std::thread::spawn(move || {
        let sum = state_bg.get_summary();
        if sum.device_connected
            && sum.capabilities.supports_online_tags
            && !state_bg.device.is_offline_preview_hold()
        {
            if saved_bg.collectors.online_tags_enabled {
                let previews = state_bg
                    .collector
                    .collect_all(&saved_bg.collectors.online_tags);
                let assignments =
                    resolve_tag_assignments(&saved_bg.collectors.online_tags, &previews);
                let _ = state_bg.device.push_online_tags(&assignments, true);
            } else {
                let _ = state_bg.device.push_online_tags(&[], false);
            }
        }
    });
    Ok(())
}

#[tauri::command]
fn save_daemon_config(
    state: State<'_, Arc<AppState>>,
    config: DaemonConfig,
) -> Result<DaemonConfig, String> {
    let prev = state.get_config();
    if prev.device.auto_start != config.device.auto_start {
        // 先校验并同步系统开机自启，避免注册表失败但配置已落盘的不一致
        autostart::sync_autostart(config.device.auto_start)?;
    }
    let saved = state.update_config(config).map_err(|e| e.to_string())?;
    // auto_start 已在上方同步，这里把 prev.auto_start 设为相同值避免重复写入
    let mut prev_synced = prev;
    prev_synced.device.auto_start = saved.device.auto_start;
    apply_config_side_effects(state.inner(), &prev_synced, &saved)?;
    Ok(saved)
}

#[tauri::command]
fn export_daemon_config_json(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let cfg = state.get_config();
    serde_json::to_string_pretty(&cfg).map_err(|e| format!("导出配置失败: {e}"))
}

#[tauri::command]
async fn export_daemon_config_to_file(
    state: State<'_, Arc<AppState>>,
) -> Result<Option<String>, String> {
    let cfg = state.get_config();
    let json = serde_json::to_string_pretty(&cfg).map_err(|e| format!("导出配置失败: {e}"))?;
    let default_name = format!(
        "peekbit-daemon-config-{}.json",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    );
    tokio::task::spawn_blocking(move || {
        let Some(path) = rfd::FileDialog::new()
            .set_title("导出 PeekBit 配置备份")
            .set_file_name(&default_name)
            .add_filter("JSON 配置文件", &["json"])
            .save_file()
        else {
            return Ok(None);
        };
        std::fs::write(&path, json.as_bytes()).map_err(|e| format!("写入备份文件失败: {e}"))?;
        Ok(Some(path.to_string_lossy().to_string()))
    })
    .await
    .map_err(|e| format!("导出任务异常: {e}"))?
}

#[tauri::command]
fn import_daemon_config_json(
    state: State<'_, Arc<AppState>>,
    json_text: String,
) -> Result<DaemonConfig, String> {
    let trimmed = json_text.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return Err("导入的配置文件内容为空".to_string());
    }
    let parsed: DaemonConfig =
        serde_json::from_str(trimmed).map_err(|e| format!("配置文件格式无效，请检查文件内容: {e}"))?;
    let prev = state.get_config();
    let saved = state.update_config(parsed).map_err(|e| e.to_string())?;
    apply_config_side_effects(state.inner(), &prev, &saved)?;
    Ok(saved)
}

#[tauri::command]
fn reset_daemon_config(state: State<'_, Arc<AppState>>) -> Result<DaemonConfig, String> {
    let prev = state.get_config();
    let default_cfg = DaemonConfig::default();
    let saved = state.update_config(default_cfg).map_err(|e| e.to_string())?;
    apply_config_side_effects(state.inner(), &prev, &saved)?;
    Ok(saved)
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
async fn get_hardware_face_resources(
    state: State<'_, Arc<AppState>>,
    refresh: Option<bool>,
) -> Result<HardwareFaceResources, String> {
    let state_bg = Arc::clone(state.inner());
    let do_refresh = refresh.unwrap_or(false);
    tokio::task::spawn_blocking(move || state_bg.device.get_hardware_face_resources(do_refresh))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_device_font_charset(
    state: State<'_, Arc<AppState>>,
    refresh: Option<bool>,
) -> Result<device::DeviceFontCharsetInfo, String> {
    let state_bg = Arc::clone(state.inner());
    let do_refresh = refresh.unwrap_or(false);
    tokio::task::spawn_blocking(move || state_bg.device.get_font_charset(do_refresh))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_hardware_font_resources(
    state: State<'_, Arc<AppState>>,
    refresh: Option<bool>,
) -> Result<device::HardwareFontResources, String> {
    let state_bg = Arc::clone(state.inner());
    let do_refresh = refresh.unwrap_or(false);
    tokio::task::spawn_blocking(move || state_bg.device.get_hardware_font_resources(do_refresh))
        .await
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewAgentStatusPayload {
    state_key: String,
    behavior: Option<String>,
    title: String,
    source_label: String,
    source_chip_text: String,
    parallel_chip_text: Option<String>,
    dot_color: String,
    chip_bg_color: Option<String>,
    chip_fg_color: Option<String>,
    bar_color: String,
    text_top_color: Option<String>,
    text_bottom_color: Option<String>,
    face_ids: Vec<u32>,
    lease_ms: Option<u16>,
}

#[tauri::command]
async fn preview_agent_status(
    state: State<'_, Arc<AppState>>,
    payload: PreviewAgentStatusPayload,
) -> Result<(), String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        use crate::protocol::ufw1::{
            hex_to_rgb565, normalize_face_wire_id, StatusChipSpec, StatusSetV2Params,
            FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM,
        };
        let (snap_opt, _) = state_bg.device.snapshot();
        let supports_custom = snap_opt
            .as_ref()
            .and_then(|s| s.caps.as_ref())
            .map(|c| (c.features & FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM) != 0)
            .unwrap_or(false);
        let state_id: u8 = match payload.state_key.as_str() {
            "working" => 1,
            "waiting_confirmation" => 2,
            "completed" => 3,
            "failed" => 4,
            "interrupted" => 5,
            _ => match payload.behavior.as_deref() {
                Some("attention") => 2,
                Some("terminal") => 3,
                Some("terminal_error") => 4,
                _ => 1,
            },
        };
        let action_ids: Vec<u32> = {
            let mapped: Vec<u32> = payload
                .face_ids
                .iter()
                .filter_map(|&raw| normalize_face_wire_id(raw))
                .take(16)
                .collect();
            if mapped.is_empty() {
                vec![0x0000_0000]
            } else {
                mapped
            }
        };
        let dot_rgb565 = Some(hex_to_rgb565(&payload.dot_color));
        let chip_style = match (
            payload.chip_bg_color.as_deref().map(hex_to_rgb565),
            payload.chip_fg_color.as_deref().map(hex_to_rgb565),
        ) {
            (Some(bg), Some(fg)) => Some((bg, fg)),
            _ => None,
        };
        let status_bar = Some((hex_to_rgb565(&payload.bar_color), 0u8, 0u8));
        let status_text = match (
            payload.text_top_color.as_deref().map(hex_to_rgb565),
            payload.text_bottom_color.as_deref().map(hex_to_rgb565),
        ) {
            (Some(top), Some(bottom)) => Some((top, bottom)),
            _ => None,
        };
        let (custom_title, custom_chips) = if supports_custom {
            let (c_bg, c_fg) = chip_style.unwrap_or((0x2124, 0xFFFF));
            let dot_accent = dot_rgb565.unwrap_or_else(|| hex_to_rgb565(&payload.bar_color));
            let clock_accent = if chip_style.is_some() { c_fg } else { 0xA514 };
            let mut chips = vec![
                StatusChipSpec {
                    icon_kind: 1,
                    bg_rgb565: c_bg,
                    fg_rgb565: c_fg,
                    accent_rgb565: dot_accent,
                    text: payload.source_chip_text.clone(),
                },
                StatusChipSpec {
                    icon_kind: 2,
                    bg_rgb565: c_bg,
                    fg_rgb565: c_fg,
                    accent_rgb565: clock_accent,
                    text: "20s".to_string(),
                },
            ];
            if let Some(ref p_text) = payload.parallel_chip_text {
                if !p_text.trim().is_empty() {
                    chips.push(StatusChipSpec {
                        icon_kind: 0,
                        bg_rgb565: c_bg,
                        fg_rgb565: c_fg,
                        accent_rgb565: c_fg,
                        text: p_text.clone(),
                    });
                }
            }
            (Some(payload.title.clone()), Some(chips))
        } else {
            (None, None)
        };
        let inst_id = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u32)
            .unwrap_or(1))
        .max(1);
        let params = StatusSetV2Params {
            source_epoch: 9999,
            status_instance_id: inst_id,
            agent_instance_id: 9999,
            elapsed_sec: 20,
            lease_ms: payload.lease_ms.unwrap_or(10000).clamp(3000, 60000),
            state_id,
            confidence: 100,
            face_repeat: if action_ids.len() > 1 { 1 } else { 0 },
            action_ids,
            source_label: Some(payload.source_label),
            source_dot_rgb565: dot_rgb565,
            chip_style,
            status_bar,
            status_text,
            custom_title,
            custom_chips,
        };
        state_bg
            .device
            .push_agent_status(&params)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn preview_hardware_face(
    state: State<'_, Arc<AppState>>,
    wire_id: u32,
    lease_ms: Option<u16>,
) -> Result<(), String> {
    let state_bg = Arc::clone(state.inner());
    let lease = lease_ms.unwrap_or(8000);
    tokio::task::spawn_blocking(move || state_bg.device.preview_hardware_face(wire_id, lease))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn play_buzzer_steps(
    state: State<'_, Arc<AppState>>,
    repeat: u8,
    steps: Vec<BuzzerStepConfig>,
) -> Result<(), String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let converted = steps_from_config(&steps);
        state_bg
            .device
            .play_buzzer(repeat.clamp(1, 5), &converted)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn stop_buzzer_now(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || state_bg.device.stop_buzzer().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn play_buzzer_preset(
    state: State<'_, Arc<AppState>>,
    sound_id: String,
    repeat: Option<u8>,
) -> Result<(), String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let cfg = state_bg.get_config();
        let Some((rep, steps)) =
            resolve_buzzer_sound(&sound_id, repeat, &cfg.alerts.custom_presets)
        else {
            return Ok(());
        };
        state_bg
            .device
            .play_buzzer(rep, &steps)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn test_reminder_rule(
    state: State<'_, Arc<AppState>>,
    rule: ReminderRuleConfig,
) -> Result<(), String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let cfg = state_bg.get_config();
        let sum = state_bg.get_summary();
        if !sum.device_connected {
            return Err("当前未连接设备".to_string());
        }
        state_bg.alerts.trigger_reminder_now(
            &cfg,
            &state_bg.device,
            sum.capabilities.supports_buzzer,
            &rule,
            true,
        );
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn reset_reminder_timer(
    state: State<'_, Arc<AppState>>,
    rule_id: String,
    interval_minutes: u32,
) {
    state.alerts.reset_timer(&rule_id, interval_minutes);
}

#[tauri::command]
fn get_reminder_runtime_statuses(
    state: State<'_, Arc<AppState>>,
) -> BTreeMap<String, ReminderRuntimeStatus> {
    let cfg = state.get_config();
    state.alerts.runtime_statuses(&cfg.alerts.reminders)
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
fn get_offline_tags_settings(
    state: State<'_, Arc<AppState>>,
    refresh: Option<bool>,
) -> OfflineTagsSettings {
    state
        .device
        .get_offline_tags_settings(refresh.unwrap_or(false))
}

#[tauri::command]
fn preview_offline_tags_now(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state
        .device
        .preview_offline_tags_now()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn save_offline_tags_settings(
    state: State<'_, Arc<AppState>>,
    settings: OfflineTagsSettings,
) -> Result<OfflineTagsSettings, String> {
    state
        .device
        .save_offline_tags_settings(settings)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_online_tag_previews(
    state: State<'_, Arc<AppState>>,
) -> Result<BTreeMap<String, TagPreviewResult>, String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let cfg = state_bg.get_config();
        state_bg
            .collector
            .collect_with_status(&cfg.collectors.online_tags)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn push_online_tags_now(
    state: State<'_, Arc<AppState>>,
) -> Result<BTreeMap<String, TagPreviewResult>, String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        state_bg.device.set_offline_preview_hold(false);
        let cfg = state_bg.get_config();
        let sum = state_bg.get_summary();
        let results = state_bg
            .collector
            .collect_with_status(&cfg.collectors.online_tags);
        if sum.device_connected && sum.capabilities.supports_online_tags {
            let texts: BTreeMap<String, String> = results
                .iter()
                .map(|(k, v)| (k.clone(), v.text.clone()))
                .collect();
            let assignments = resolve_tag_assignments(&cfg.collectors.online_tags, &texts);
            state_bg
                .device
                .push_online_tags(&assignments, cfg.collectors.online_tags_enabled)
                .map_err(|e| e.to_string())?;
        }
        Ok(results)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn test_custom_tag_script(
    state: State<'_, Arc<AppState>>,
    tag_id: Option<String>,
    script_code: String,
    format: Option<OnlineTagFormat>,
    interval_sec: Option<u32>,
) -> Result<TagPreviewResult, String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let preview = state_bg.scripts.test_and_cache(
            tag_id.as_deref(),
            &script_code,
            format.as_ref(),
            interval_sec.unwrap_or(crate::script_engine::DEFAULT_SCRIPT_INTERVAL_SEC),
        );
        let cfg = state_bg.get_config();
        let sum = state_bg.get_summary();
        if sum.device_connected
            && sum.capabilities.supports_online_tags
            && cfg.collectors.online_tags_enabled
            && !state_bg.device.is_offline_preview_hold()
            && !state_bg.alerts.is_tag_takeover_active()
        {
            let previews = state_bg
                .collector
                .collect_all(&cfg.collectors.online_tags);
            let assignments = resolve_tag_assignments(&cfg.collectors.online_tags, &previews);
            let _ = state_bg.device.push_online_tags(&assignments, true);
        }
        preview
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_agent_ingress_status(state: State<'_, Arc<AppState>>) -> AgentIngressSnapshot {
    state.ingress.snapshot()
}

#[tauri::command]
fn simulate_external_agent_report(
    state: State<'_, Arc<AppState>>,
    agent_id: String,
    state_key: String,
    session_id: Option<String>,
    title: Option<String>,
) -> crate::pipelines::ExternalReportOutcome {
    let cfg = state.get_config();
    let req = crate::pipelines::ExternalReportRequest {
        agent: agent_id,
        state: state_key,
        session_id: session_id.or_else(|| Some("ui-test".to_string())),
        step: Some(true),
        title,
        event: Some("ui.test".to_string()),
        label: None,
        fallback: None,
        behavior: None,
        state_label: None,
    };
    let outcome = state.pipeline.ingest_external_report(&cfg, &req);
    let summary = if outcome.accepted {
        format!(
            "界面模拟上报 -> {} [{}]",
            outcome
                .state_label
                .as_deref()
                .unwrap_or(outcome.state.as_str()),
            outcome.state
        )
    } else {
        format!(
            "界面模拟上报未生效 ({}) -> state={}",
            outcome.reason.as_deref().unwrap_or("ignored"),
            outcome.state
        )
    };
    state.ingress.record_external_report(
        &outcome.agent,
        &outcome.state,
        outcome.accepted,
        outcome.active_sessions,
        "ui.test",
        summary,
        None,
        None,
        None,
    );
    outcome
}

#[tauri::command]
fn clear_external_agent_session(
    state: State<'_, Arc<AppState>>,
    agent_id: String,
    session_id: Option<String>,
) -> usize {
    let (cleared, remaining) = state
        .pipeline
        .clear_external_session(&agent_id, session_id.as_deref());
    state
        .ingress
        .record_external_clear(&agent_id, session_id.as_deref(), cleared, remaining);
    cleared
}

#[tauri::command]
async fn reconnect_agent_runtime(
    state: State<'_, Arc<AppState>>,
) -> Result<AgentIngressSnapshot, String> {
    state.ingress.trigger_reconnect();
    tokio::time::sleep(Duration::from_millis(350)).await;
    Ok(state.ingress.snapshot())
}

#[tauri::command]
fn clear_agent_status_logs(state: State<'_, Arc<AppState>>) {
    state.ingress.clear_logs();
}

#[tauri::command]
fn export_agent_status_logs(content: String) -> Result<String, String> {
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let filename = format!("peekbit-agent-logs-{ts}.log");
    let target_dir = directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(|p| p.to_path_buf()))
        .or_else(|| {
            directories::BaseDirs::new()
                .map(|b| b.config_dir().join("PeekBit").join("daemon").join("logs"))
        })
        .ok_or_else(|| "无法解析导出目录".to_string())?;
    std::fs::create_dir_all(&target_dir).map_err(|e| format!("创建导出目录失败: {e}"))?;
    let path = target_dir.join(filename);
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("写入日志文件失败: {e}"))?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn stop_agent_runtime(
    state: State<'_, Arc<AppState>>,
) -> Result<AgentIngressSnapshot, String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let cfg = state_bg.get_config();
        state_bg
            .ingress
            .stop_runtime_service(cfg.agent_runtime.runtime_dir.as_deref())
    })
    .await
    .map_err(|e| e.to_string())??;
    tokio::time::sleep(Duration::from_millis(350)).await;
    Ok(state.ingress.snapshot())
}

#[tauri::command]
async fn restart_agent_runtime(
    state: State<'_, Arc<AppState>>,
) -> Result<AgentIngressSnapshot, String> {
    let state_bg = Arc::clone(state.inner());
    tokio::task::spawn_blocking(move || {
        let cfg = state_bg.get_config();
        state_bg
            .ingress
            .restart_runtime_service(cfg.agent_runtime.runtime_dir.as_deref())
    })
    .await
    .map_err(|e| e.to_string())??;
    tokio::time::sleep(Duration::from_millis(900)).await;
    Ok(state.ingress.snapshot())
}

#[tauri::command]
fn open_agent_runtime_dir(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let cfg = state.get_config();
    let conn_path = resolve_connection_file_path(cfg.agent_runtime.runtime_dir.as_deref());
    let mut target = conn_path.parent().map(|p| p.to_path_buf());
    while let Some(dir) = target {
        if dir.exists() {
            return open::that(&dir).map_err(|e| format!("无法打开目录: {e}"));
        }
        target = dir.parent().map(|p| p.to_path_buf());
    }
    Err("未找到可打开的上级目录".to_string())
}

const CONNECT_REPO_URL: &str = "https://github.com/aoang-git/peekbit-connect";

#[tauri::command]
fn open_studio_url() -> Result<(), String> {
    open::that(STUDIO_URL).map_err(|e| format!("无法打开浏览器: {e}"))
}

#[tauri::command]
fn open_connect_repo_url() -> Result<(), String> {
    open::that(CONNECT_REPO_URL).map_err(|e| format!("无法打开浏览器: {e}"))
}

#[tauri::command]
fn open_studio_upgrade_url(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let summary = state.get_summary();
    let url = if summary.firmware_compatibility.studio_upgrade_url.is_empty() {
        STUDIO_URL.to_string()
    } else {
        summary.firmware_compatibility.studio_upgrade_url
    };
    open::that(&url).map_err(|e| format!("无法打开浏览器: {e}"))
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
fn get_registry_state(state: State<'_, Arc<AppState>>) -> RegistryState {
    state.registry.snapshot()
}

#[tauri::command]
async fn sync_registry(
    state: State<'_, Arc<AppState>>,
    force: Option<bool>,
) -> Result<RegistryState, String> {
    let app_state = Arc::clone(state.inner());
    let force_flag = force.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let cfg = app_state.get_config();
        app_state.registry.sync(&cfg.registry, force_flag)
    })
    .await
    .map_err(|e| format!("规则同步任务异常: {e}"))?
}

#[tauri::command]
async fn check_daemon_update(app: AppHandle) -> Result<updater::DaemonUpdateInfo, String> {
    updater::check_daemon_update(&app).await
}

#[tauri::command]
async fn install_daemon_update(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let app_state = Arc::clone(state.inner());
    updater::install_daemon_update(&app, &app_state).await
}

#[tauri::command]
async fn download_daemon_update(app: AppHandle) -> Result<String, String> {
    updater::download_daemon_update(&app).await
}

#[tauri::command]
async fn apply_downloaded_daemon_update(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    let app_state = Arc::clone(state.inner());
    updater::apply_downloaded_daemon_update(&app, &app_state).await
}

#[tauri::command]
async fn check_runtime_update(
    state: State<'_, Arc<AppState>>,
) -> Result<updater::RuntimeUpdateInfo, String> {
    let app_state = Arc::clone(state.inner());
    updater::check_runtime_update(&app_state).await
}

#[tauri::command]
async fn install_or_update_runtime(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<String, String> {
    let app_state = Arc::clone(state.inner());
    updater::install_or_update_runtime(&app, &app_state).await
}

#[tauri::command]
async fn uninstall_runtime(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> Result<String, String> {
    let app_state = Arc::clone(state.inner());
    updater::uninstall_runtime(&app, &app_state).await
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FooterChipPreviewInput {
    text: String,
    bg_color: String,
    fg_color: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentChipPreviewInput {
    icon_kind: u8,
    bg_color: String,
    fg_color: String,
    accent_color: String,
    text: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentCanvasPreviewInput {
    title: String,
    title_top_color: String,
    title_bottom_color: String,
    bar_color: String,
    card_mode_enabled: Option<bool>,
    chips: Vec<AgentChipPreviewInput>,
}

#[tauri::command]
fn list_system_fonts() -> Vec<renderer::SystemFontItem> {
    renderer::list_available_fonts()
}

/// 生成 1:1 实机 RGB565 量化后的主页底栏预览图（428×42 无损 BMP Data URL）
#[tauri::command]
fn preview_home_canvas_image(chips: Vec<FooterChipPreviewInput>) -> String {
    let specs: Vec<renderer::FooterChipRenderSpec> = chips
        .into_iter()
        .map(|c| renderer::FooterChipRenderSpec {
            text: c.text,
            bg_rgb: renderer::hex_to_rgb8(&c.bg_color),
            fg_rgb: renderer::hex_to_rgb8(&c.fg_color),
        })
        .collect();
    let rgba = renderer::render_home_footer_rgba(&specs);
    renderer::render_quantized_preview_data_url(&rgba, 6144)
}

/// 生成 1:1 实机 RGB565 量化后的 Agent 状态底栏预览图（428×42 无损 BMP Data URL）
#[tauri::command]
fn preview_agent_canvas_image(
    state: State<'_, Arc<AppState>>,
    input: AgentCanvasPreviewInput,
) -> String {
    let card_mode = input.card_mode_enabled.unwrap_or_else(|| {
        state.device.cached_clock_card_enabled()
    });
    let spec = renderer::AgentBottomRenderSpec {
        title: input.title,
        title_top_rgb: renderer::hex_to_rgb8(&input.title_top_color),
        title_bottom_rgb: renderer::hex_to_rgb8(&input.title_bottom_color),
        bar_rgb: renderer::hex_to_rgb8(&input.bar_color),
        card_mode_enabled: card_mode,
        chips: input
            .chips
            .into_iter()
            .map(|c| renderer::AgentChipRenderSpec {
                icon_kind: c.icon_kind,
                bg_rgb: renderer::hex_to_rgb8(&c.bg_color),
                fg_rgb: renderer::hex_to_rgb8(&c.fg_color),
                accent_rgb: renderer::hex_to_rgb8(&c.accent_color),
                text: c.text,
            })
            .collect(),
    };
    let rgba = renderer::render_agent_bottom_rgba(&spec);
    renderer::render_quantized_preview_data_url(&rgba, 6144)
}

#[tauri::command]
fn window_close_destroy(
    state: State<'_, Arc<AppState>>,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    state.device.set_offline_preview_hold(false);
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(shared_state)
        .invoke_handler(tauri::generate_handler![
            get_daemon_config,
            save_daemon_config,
            export_daemon_config_json,
            export_daemon_config_to_file,
            import_daemon_config_json,
            reset_daemon_config,
            get_runtime_summary,
            list_serial_ports,
            connect_serial_port,
            disconnect_device,
            sync_device_time,
            get_hardware_display_settings,
            get_hardware_face_resources,
            get_hardware_font_resources,
            get_device_font_charset,
            preview_agent_status,
            preview_hardware_face,
            play_buzzer_steps,
            stop_buzzer_now,
            play_buzzer_preset,
            test_reminder_rule,
            reset_reminder_timer,
            get_reminder_runtime_statuses,
            preview_hardware_brightness,
            apply_hardware_display_settings,
            get_offline_tags_settings,
            preview_offline_tags_now,
            save_offline_tags_settings,
            get_online_tag_previews,
            push_online_tags_now,
            test_custom_tag_script,
            get_agent_ingress_status,
            simulate_external_agent_report,
            clear_external_agent_session,
            reconnect_agent_runtime,
            clear_agent_status_logs,
            export_agent_status_logs,
            stop_agent_runtime,
            restart_agent_runtime,
            open_agent_runtime_dir,
            get_registry_state,
            sync_registry,
            check_daemon_update,
            install_daemon_update,
            download_daemon_update,
            apply_downloaded_daemon_update,
            check_runtime_update,
            install_or_update_runtime,
            uninstall_runtime,
            open_studio_url,
            open_connect_repo_url,
            open_studio_upgrade_url,
            list_system_fonts,
            preview_home_canvas_image,
            preview_agent_canvas_image,
            window_minimize,
            window_toggle_maximize,
            window_close_destroy,
        ])
        .setup(move |app| {
            tray::setup_tray(app.handle())?;

            // 若用户已开启开机自启，启动时刷新一次注册表路径（兼容更新/移动安装路径）
            if daemon_state.get_config().device.auto_start {
                let _ = autostart::sync_autostart(true);
            }

            // 仅在非 `--silent`（非开机静默自启）模式下自动弹出设置窗
            if !autostart::is_silent_launch() {
                open_or_focus_settings_window(app.handle())?;
            }

            bridge::spawn_local_bridge_server(Arc::clone(&daemon_state));

            // 启动外部 Agent_Status_Runtime v0.3 异步发现与 SSE 消费循环
            spawn_agent_ingress_loop(Arc::clone(&daemon_state));

            // 启动自定义 JS 脚本标签异步定时调度循环
            script_engine::ScriptTagScheduler::spawn_loop(Arc::clone(&daemon_state));

            // 启动后后台异步检查一次云端规则仓库（失败静默使用本地缓存）
            let reg_state = Arc::clone(&daemon_state);
            std::thread::spawn(move || {
                let cfg = reg_state.get_config();
                if cfg.registry.auto_check {
                    let _ = reg_state.registry.sync(&cfg.registry, false);
                }
            });

            // 启动独立的设备守护线程（串口心跳 + 自动扫描连接 + 按 fastRefreshMs 周期推送在线标签）
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut last_device_tick = Instant::now() - Duration::from_secs(10);
                let mut last_tag_push = Instant::now() - Duration::from_secs(10);
                loop {
                    let cfg = daemon_state.get_config();
                    let mut changed = false;
                    if last_device_tick.elapsed() >= Duration::from_millis(1500) {
                        changed = daemon_state.device.daemon_tick(&cfg);
                        last_device_tick = Instant::now();
                    }
                    let (dev_snap, _) = daemon_state.device.snapshot();
                    let sum = daemon_state.get_summary();
                    if changed {
                        if let Some(tray) = handle.tray_by_id("main-tray") {
                            let tip = if let Some(ref port) = sum.port_name {
                                format!("PeekBit · 已连接 ({port})")
                            } else if sum.manual_disconnect_latched {
                                "PeekBit · 已断开连接".to_string()
                            } else {
                                "PeekBit · 等待设备连接".to_string()
                            };
                            let _ = tray.set_tooltip(Some(tip));
                        }
                    }

                    // 多 Agent 裁决与 0x60 STATUS_SET v2 / 0x61 STATUS_CLEAR + Agent 状态蜂鸣联动
                    daemon_state.pipeline.tick_and_push(
                        &cfg,
                        &daemon_state.device,
                        dev_snap.as_ref(),
                        sum.capabilities.supports_agent_status,
                        sum.capabilities.supports_buzzer,
                        &daemon_state.ingress,
                        &daemon_state.alerts,
                    );

                    // 多功能闹钟 / 计时 / 整点提醒调度与临时胶囊到期恢复
                    let alert_outcome = daemon_state.alerts.tick(
                        &cfg,
                        &daemon_state.device,
                        sum.device_connected,
                        sum.capabilities.supports_buzzer,
                    );
                    if !alert_outcome.auto_disable_rule_ids.is_empty() {
                        let mut next_cfg = daemon_state.get_config();
                        let mut modified = false;
                        for rule in &mut next_cfg.alerts.reminders {
                            if alert_outcome.auto_disable_rule_ids.contains(&rule.id) && rule.enabled {
                                rule.enabled = false;
                                modified = true;
                            }
                        }
                        if modified {
                            let _ = daemon_state.update_config(next_cfg);
                        }
                    }
                    if alert_outcome.tag_takeover_just_expired && sum.device_connected {
                        if cfg.collectors.online_tags_enabled && sum.capabilities.supports_online_tags {
                            let previews = daemon_state
                                .collector
                                .collect_all(&cfg.collectors.online_tags);
                            let assignments =
                                resolve_tag_assignments(&cfg.collectors.online_tags, &previews);
                            let _ = daemon_state.device.push_online_tags(&assignments, true);
                        } else {
                            let _ = daemon_state.device.clear_temporary_alert_tag();
                        }
                        last_tag_push = Instant::now();
                    }

                    // 仅在 Clock + Agent 固件在线且已连接、未停留在离线预览页且未被提醒临时接管胶囊时推送在线标签
                    let has_fast_tag = cfg
                        .collectors
                        .online_tags
                        .iter()
                        .any(|t| t.enabled && matches!(t.kind.as_str(), "net" | "sys_load"));
                    let push_interval = if has_fast_tag {
                        Duration::from_millis(cfg.collectors.fast_refresh_ms.clamp(100, 10000) as u64)
                    } else {
                        Duration::from_secs(5)
                    };

                    if sum.device_connected
                        && sum.capabilities.supports_online_tags
                        && !daemon_state.device.is_offline_preview_hold()
                        && !daemon_state.alerts.is_tag_takeover_active()
                        && (changed || last_tag_push.elapsed() >= push_interval)
                    {
                        if cfg.collectors.online_tags_enabled {
                            let previews = daemon_state
                                .collector
                                .collect_all(&cfg.collectors.online_tags);
                            let assignments =
                                resolve_tag_assignments(&cfg.collectors.online_tags, &previews);
                            let _ = daemon_state.device.push_online_tags(&assignments, true);
                        } else {
                            let _ = daemon_state.device.push_online_tags(&[], false);
                        }
                        last_tag_push = Instant::now();
                    }

                    let sleep_ms = if sum.device_connected
                        && cfg.collectors.online_tags_enabled
                        && has_fast_tag
                        && !daemon_state.device.is_offline_preview_hold()
                    {
                        (cfg.collectors.fast_refresh_ms.clamp(100, 10000) as u64).min(250)
                    } else {
                        500
                    };
                    std::thread::sleep(Duration::from_millis(sleep_ms));
                }
            });

            info!("PeekBit Daemon 启动完成");
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("构建 PeekBit Daemon Tauri 应用失败");

    app.run(|_app_handle, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            // 窗口全部销毁时不退出进程（code == None），仅托盘显式调用 app.exit(0) 或更新重启时放行
            if code.is_none() && !updater::is_update_exit_allowed() {
                api.prevent_exit();
            }
        }
    });
}
