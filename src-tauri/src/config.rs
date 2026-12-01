use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("无法解析用户配置目录")]
    MissingBaseDir,
    #[error("配置校验失败: {0}")]
    Validation(String),
    #[error("配置文件读写失败: {0}")]
    Io(#[from] std::io::Error),
    #[error("配置文件 JSON 格式无效: {0}")]
    Json(#[from] serde_json::Error),
}

/// 严格对齐 peekbit-spec/schemas/daemon-config.schema.json (schemaVersion = 1)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DaemonConfig {
    pub schema_version: u32,
    pub device: DeviceConfig,
    pub agent_runtime: AgentRuntimeConfig,
    pub hardware_metrics: HardwareMetricsConfig,
    pub collectors: CollectorsConfig,
    pub alerts: AlertsConfig,
    pub bridge: BridgeConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceConfig {
    pub auto_connect: bool,
    pub auto_start: bool,
    pub auto_time_sync: bool,
    pub preferred_uid: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StateRuleConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_ids: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_display_seconds: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeConfig {
    pub enabled: bool,
    pub runtime_dir: Option<String>,
    pub enabled_agents: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standby_face_ids: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_rules: Option<BTreeMap<String, StateRuleConfig>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareMetricsConfig {
    pub provider: String,
    pub endpoint_url: Option<String>,
    pub poll_interval_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field_mapping: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CollectorsConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_tags: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_ascii_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather_city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fans_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlertsConfig {
    pub enabled: bool,
    pub quiet_start_hour: u8,
    pub quiet_end_hour: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_presets: Option<BTreeMap<String, Option<String>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BridgeConfig {
    pub port: u16,
    pub allowed_origins: Vec<String>,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        let mut state_rules = BTreeMap::new();
        state_rules.insert(
            "completed".to_string(),
            StateRuleConfig {
                face_ids: None,
                max_display_seconds: Some(10),
            },
        );
        state_rules.insert(
            "failed".to_string(),
            StateRuleConfig {
                face_ids: None,
                max_display_seconds: Some(15),
            },
        );
        state_rules.insert(
            "interrupted".to_string(),
            StateRuleConfig {
                face_ids: None,
                max_display_seconds: Some(10),
            },
        );

        let mut event_presets = BTreeMap::new();
        event_presets.insert(
            "waiting_confirmation".to_string(),
            Some("double_beep".to_string()),
        );
        event_presets.insert("completed".to_string(), Some("triad_up".to_string()));
        event_presets.insert("failed".to_string(), Some("low_warn".to_string()));

        Self {
            schema_version: 1,
            device: DeviceConfig {
                auto_connect: true,
                auto_start: true,
                auto_time_sync: true,
                preferred_uid: None,
            },
            agent_runtime: AgentRuntimeConfig {
                enabled: true,
                runtime_dir: None,
                enabled_agents: vec![
                    "codex".into(),
                    "claude".into(),
                    "cursor".into(),
                    "opencode".into(),
                    "deepseek".into(),
                    "pi".into(),
                ],
                standby_face_ids: Some(vec![1]),
                state_rules: Some(state_rules),
            },
            hardware_metrics: HardwareMetricsConfig {
                provider: "none".into(),
                endpoint_url: Some("http://127.0.0.1:8085/data.json".into()),
                poll_interval_ms: 2000,
                field_mapping: None,
            },
            collectors: CollectorsConfig {
                selected_tags: Some(vec![1, 2, 3, 4]),
                custom_ascii_tags: Some(vec![]),
                weather_city: None,
                fans_source: None,
            },
            alerts: AlertsConfig {
                enabled: true,
                quiet_start_hour: 22,
                quiet_end_hour: 8,
                event_presets: Some(event_presets),
            },
            bridge: BridgeConfig {
                port: 17307,
                allowed_origins: vec![
                    "https://peekbit.aoangen.top".into(),
                    "http://localhost:5173".into(),
                    "http://127.0.0.1:5173".into(),
                ],
            },
        }
    }
}

impl DaemonConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.schema_version != 1 {
            return Err(ConfigError::Validation(format!(
                "不支持的 schemaVersion: {}",
                self.schema_version
            )));
        }
        if !matches!(
            self.hardware_metrics.provider.as_str(),
            "none" | "librehardwaremonitor-http" | "aida64-shm" | "custom-json-http"
        ) {
            return Err(ConfigError::Validation(format!(
                "无效的硬件监控源: {}",
                self.hardware_metrics.provider
            )));
        }
        if !(500..=60000).contains(&self.hardware_metrics.poll_interval_ms) {
            return Err(ConfigError::Validation(
                "pollIntervalMs 必须在 500..=60000 毫秒之间".into(),
            ));
        }
        if self.alerts.quiet_start_hour > 23 || self.alerts.quiet_end_hour > 23 {
            return Err(ConfigError::Validation(
                "静音时段小时数必须在 0..=23 之间".into(),
            ));
        }
        if self.bridge.port != 17307 {
            return Err(ConfigError::Validation(
                "Local Bridge 端口必须固定为 17307".into(),
            ));
        }
        Ok(())
    }
}

pub fn default_config_path() -> Result<PathBuf, ConfigError> {
    let base = BaseDirs::new().ok_or(ConfigError::MissingBaseDir)?;
    Ok(base
        .config_dir()
        .join("PeekBit")
        .join("daemon")
        .join("config.json"))
}

pub fn load_or_create(path: &Path) -> Result<DaemonConfig, ConfigError> {
    if !path.exists() {
        let cfg = DaemonConfig::default();
        save_atomic(path, &cfg)?;
        return Ok(cfg);
    }
    let text = fs::read_to_string(path)?;
    let cfg: DaemonConfig = serde_json::from_str(&text)?;
    cfg.validate()?;
    Ok(cfg)
}

pub fn save_atomic(path: &Path, cfg: &DaemonConfig) -> Result<(), ConfigError> {
    cfg.validate()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(cfg)?;
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_validates_and_roundtrips() {
        let cfg = DaemonConfig::default();
        assert!(cfg.validate().is_ok());

        let dir = std::env::temp_dir().join("peekbit-daemon-cfg-test");
        let path = dir.join("config.json");
        let _ = fs::remove_file(&path);

        save_atomic(&path, &cfg).expect("原子写入应成功");
        let loaded = load_or_create(&path).expect("读取应成功");
        assert_eq!(cfg, loaded);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_invalid_bridge_port() {
        let mut cfg = DaemonConfig::default();
        cfg.bridge.port = 8080;
        assert!(cfg.validate().is_err());
    }
}
