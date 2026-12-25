use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use serde::Serialize;

use crate::alerts::AlertsEngine;
use crate::collectors::TagCollectorEngine;
use crate::compat::{evaluate_firmware_compatibility, FirmwareCompatibilityReport};
use crate::config::{default_config_path, load_or_create, save_atomic, ConfigError, DaemonConfig};
use crate::device::{resolve_firmware_capabilities, DeviceManager, FirmwareCapabilities};
use crate::ingress::AgentIngressManager;
use crate::pipelines::AgentArbitratorPipeline;
use crate::registry::RegistryManager;
use crate::script_engine::ScriptTagScheduler;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonRuntimeSummary {
    pub daemon_version: String,
    pub device_connected: bool,
    pub manual_disconnect_latched: bool,
    pub yielded_to_studio: bool,
    pub device_mode: Option<String>,
    pub detected_profile: Option<String>,
    pub effective_profile: String,
    pub capabilities: FirmwareCapabilities,
    pub board_name: String,
    pub board_resolution: String,
    pub port_name: Option<String>,
    pub uid: Option<String>,
    pub firmware_label: Option<String>,
    pub firmware_compatibility: FirmwareCompatibilityReport,
    pub agent_runtime_connected: bool,
    pub agent_runtime_epoch: Option<String>,
    pub active_agent_label: Option<String>,
    pub active_agent_state: Option<String>,
    pub active_agent_elapsed_sec: u32,
    pub workspace_sessions: Vec<crate::pipelines::WorkspaceSessionItem>,
    pub bridge_listening: bool,
    pub bridge_port: u16,
    pub paired_client_count: usize,
}

impl Default for DaemonRuntimeSummary {
    fn default() -> Self {
        Self {
            daemon_version: env!("CARGO_PKG_VERSION").to_string(),
            device_connected: false,
            manual_disconnect_latched: false,
            yielded_to_studio: false,
            device_mode: None,
            detected_profile: None,
            effective_profile: "clock-agent".to_string(),
            capabilities: resolve_firmware_capabilities(None, "auto"),
            board_name: "PeekBit Bar 2.79\"".to_string(),
            board_resolution: "2.79 英寸 428x142".to_string(),
            port_name: None,
            uid: None,
            firmware_label: Some("等待设备连接".to_string()),
            firmware_compatibility: FirmwareCompatibilityReport::default(),
            agent_runtime_connected: false,
            agent_runtime_epoch: None,
            active_agent_label: None,
            active_agent_state: None,
            active_agent_elapsed_sec: 0,
            workspace_sessions: Vec::new(),
            bridge_listening: false,
            bridge_port: 17307,
            paired_client_count: 0,
        }
    }
}

pub struct AppState {
    config_path: PathBuf,
    config: RwLock<DaemonConfig>,
    summary: RwLock<DaemonRuntimeSummary>,
    bridge_listening: AtomicBool,
    pub device: Arc<DeviceManager>,
    pub collector: Arc<TagCollectorEngine>,
    pub scripts: Arc<ScriptTagScheduler>,
    pub ingress: Arc<AgentIngressManager>,
    pub pipeline: Arc<AgentArbitratorPipeline>,
    pub alerts: Arc<AlertsEngine>,
    pub registry: Arc<RegistryManager>,
}

impl AppState {
    pub fn init() -> Arc<Self> {
        let config_path = default_config_path().unwrap_or_else(|_| PathBuf::from("config.json"));
        let cfg = load_or_create(&config_path).unwrap_or_default();
        crate::renderer::set_font_preferences(
            &cfg.bottom_canvas_fonts.cjk_font_family,
            &cfg.bottom_canvas_fonts.ascii_font_family,
            &cfg.bottom_canvas_fonts.agent_title_cjk_font_family,
            &cfg.bottom_canvas_fonts.agent_title_ascii_font_family,
        );
        let scripts = ScriptTagScheduler::new();
        Arc::new(Self {
            config_path,
            config: RwLock::new(cfg),
            summary: RwLock::new(DaemonRuntimeSummary::default()),
            bridge_listening: AtomicBool::new(false),
            device: DeviceManager::new(),
            collector: Arc::new(TagCollectorEngine::new(Arc::clone(&scripts))),
            scripts,
            ingress: AgentIngressManager::new(),
            pipeline: AgentArbitratorPipeline::new(),
            alerts: AlertsEngine::new(),
            registry: RegistryManager::new(),
        })
    }

    pub fn get_config(&self) -> DaemonConfig {
        self.config
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_bridge_listening(&self, listening: bool) {
        self.bridge_listening.store(listening, Ordering::SeqCst);
    }

    pub fn update_config(&self, mut next: DaemonConfig) -> Result<DaemonConfig, ConfigError> {
        next.normalize_profiles();
        save_atomic(&self.config_path, &next)?;
        let fonts_changed = self
            .config
            .read()
            .map(|g| g.bottom_canvas_fonts != next.bottom_canvas_fonts)
            .unwrap_or(true);
        if let Ok(mut guard) = self.config.write() {
            *guard = next.clone();
        }
        crate::renderer::set_font_preferences(
            &next.bottom_canvas_fonts.cjk_font_family,
            &next.bottom_canvas_fonts.ascii_font_family,
            &next.bottom_canvas_fonts.agent_title_cjk_font_family,
            &next.bottom_canvas_fonts.agent_title_ascii_font_family,
        );
        if fonts_changed {
            self.device.invalidate_canvas_cache();
        }
        Ok(next)
    }

    pub fn get_summary(&self) -> DaemonRuntimeSummary {
        let (snap, latched) = self.device.snapshot();
        let cfg = self.get_config();
        let mut s = self
            .summary
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        s.manual_disconnect_latched = latched;
        s.yielded_to_studio = self.device.is_yielded_to_bridge();
        let detected = snap.as_ref().map(|d| d.detected_profile.as_str());
        let caps = resolve_firmware_capabilities(detected, &cfg.device.firmware_profile);
        s.detected_profile = snap.as_ref().map(|d| d.detected_profile.clone());
        s.effective_profile = caps.profile_id.clone();
        s.capabilities = caps;
        s.firmware_compatibility = evaluate_firmware_compatibility(snap.as_ref());
        let ingress_snap = self.ingress.snapshot();
        s.agent_runtime_connected = ingress_snap.status == "connected";
        s.agent_runtime_epoch = ingress_snap.epoch;
        s.bridge_listening = self.bridge_listening.load(Ordering::SeqCst);
        s.bridge_port = cfg.bridge.port;
        s.workspace_sessions = self.pipeline.workspace_sessions(&cfg);
        if let Some(active) = self.pipeline.active_display_summary() {
            s.active_agent_label = Some(active.label);
            s.active_agent_state = Some(active.state);
            s.active_agent_elapsed_sec = active.elapsed_sec;
        } else {
            s.active_agent_label = None;
            s.active_agent_state = None;
            s.active_agent_elapsed_sec = 0;
        }
        if let Some(dev) = snap {
            s.device_connected = true;
            s.device_mode = Some(dev.mode);
            s.board_name = dev.board_name;
            s.board_resolution = dev.board_resolution;
            s.port_name = Some(dev.port_name);
            s.uid = Some(dev.uid_hex);
            s.firmware_label = Some(dev.firmware_label);
        } else {
            s.device_connected = false;
            s.device_mode = None;
            s.port_name = None;
            s.uid = None;
            s.firmware_label = Some(if latched {
                "已手动断开（自动连接已锁存）".to_string()
            } else {
                "等待设备连接".to_string()
            });
        }
        s
    }
}
