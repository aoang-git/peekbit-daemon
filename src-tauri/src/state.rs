use std::path::PathBuf;
use std::sync::RwLock;

use serde::Serialize;

use crate::config::{default_config_path, load_or_create, save_atomic, ConfigError, DaemonConfig};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonRuntimeSummary {
    pub daemon_version: String,
    pub device_connected: bool,
    pub board_name: String,
    pub board_resolution: String,
    pub port_name: Option<String>,
    pub uid: Option<String>,
    pub firmware_label: Option<String>,
    pub agent_runtime_connected: bool,
    pub agent_runtime_epoch: Option<String>,
    pub active_agent_label: Option<String>,
    pub active_agent_state: Option<String>,
    pub active_agent_elapsed_sec: u32,
    pub bridge_listening: bool,
    pub bridge_port: u16,
    pub paired_client_count: usize,
}

impl Default for DaemonRuntimeSummary {
    fn default() -> Self {
        Self {
            daemon_version: env!("CARGO_PKG_VERSION").to_string(),
            device_connected: false,
            board_name: "PeekBit Bar 2.79\"".to_string(),
            board_resolution: "2.79 英寸 428x142".to_string(),
            port_name: None,
            uid: None,
            firmware_label: Some("等待设备连接".to_string()),
            agent_runtime_connected: false,
            agent_runtime_epoch: None,
            active_agent_label: None,
            active_agent_state: None,
            active_agent_elapsed_sec: 0,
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
}

impl AppState {
    pub fn init() -> Self {
        let config_path = default_config_path().unwrap_or_else(|_| PathBuf::from("config.json"));
        let cfg = load_or_create(&config_path).unwrap_or_default();
        Self {
            config_path,
            config: RwLock::new(cfg),
            summary: RwLock::new(DaemonRuntimeSummary::default()),
        }
    }

    pub fn get_config(&self) -> DaemonConfig {
        self.config
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update_config(&self, next: DaemonConfig) -> Result<DaemonConfig, ConfigError> {
        save_atomic(&self.config_path, &next)?;
        if let Ok(mut guard) = self.config.write() {
            *guard = next.clone();
        }
        Ok(next)
    }

    pub fn get_summary(&self) -> DaemonRuntimeSummary {
        self.summary
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}
