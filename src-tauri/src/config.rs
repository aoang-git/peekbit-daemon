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
    #[serde(default)]
    pub registry: RegistryConfig,
    #[serde(default)]
    pub bottom_canvas_fonts: BottomCanvasFontsConfig,
    /// 开启后在界面中显示固件开发/调试工具（如「字库查询」）
    #[serde(default)]
    pub developer_options: bool,
}

fn default_cjk_font_family() -> String {
    "ZCOOL KuaiLe".to_string()
}

fn default_ascii_font_family() -> String {
    "Quantico".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BottomCanvasFontsConfig {
    /// 底栏标签与胶囊：中文及非 ASCII 字符优先选用字体（空串表示直接使用系统默认字体）
    #[serde(default = "default_cjk_font_family")]
    pub cjk_font_family: String,
    /// 底栏标签与胶囊：ASCII（英文、数字与常用半角符号）优先选用字体（空串表示直接使用系统默认字体）
    #[serde(default = "default_ascii_font_family")]
    pub ascii_font_family: String,
    /// Agent 状态大字：中文及非 ASCII 字符优先选用字体（空串表示直接使用系统默认字体）
    #[serde(default = "default_cjk_font_family")]
    pub agent_title_cjk_font_family: String,
    /// Agent 状态大字：ASCII 字符优先选用字体（空串表示直接使用系统默认字体）
    #[serde(default = "default_ascii_font_family")]
    pub agent_title_ascii_font_family: String,
}

impl Default for BottomCanvasFontsConfig {
    fn default() -> Self {
        Self {
            cjk_font_family: default_cjk_font_family(),
            ascii_font_family: default_ascii_font_family(),
            agent_title_cjk_font_family: default_cjk_font_family(),
            agent_title_ascii_font_family: default_ascii_font_family(),
        }
    }
}

fn default_registry_primary_url() -> String {
    crate::registry::DEFAULT_REGISTRY_PRIMARY_URL.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryConfig {
    #[serde(default = "default_registry_primary_url")]
    pub primary_url: String,
    #[serde(default)]
    pub fallback_urls: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_check: bool,
}

impl Default for RegistryConfig {
    fn default() -> Self {
        Self {
            primary_url: default_registry_primary_url(),
            fallback_urls: Vec::new(),
            auto_check: true,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_firmware_profile() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceConfig {
    pub auto_connect: bool,
    pub auto_start: bool,
    pub auto_time_sync: bool,
    #[serde(default = "default_true")]
    pub play_connect_beep: bool,
    #[serde(default = "default_firmware_profile")]
    pub firmware_profile: String,
    pub preferred_uid: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentSourceMode {
    Off,
    File,
    Plugin,
    Hybrid,
}

fn default_agent_source_mode() -> AgentSourceMode {
    AgentSourceMode::File
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentSourceType {
    Local,
    External,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentStateBehavior {
    Active,
    Attention,
    Terminal,
    TerminalError,
}

pub fn is_builtin_local_agent_id(agent_id: &str) -> bool {
    matches!(
        agent_id.trim().to_ascii_lowercase().as_str(),
        "codex" | "claude" | "antigravity" | "deepseek" | "pi"
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentStateOverride {
    /// 该状态是否启用（缺省视为 true；外部来源可独立开关基础状态或扩展自定义状态）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// 状态行为角色（标准 5 态自动推导，外部扩展自定义状态用于决定仲裁优先级与超时/退场策略）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior: Option<AgentStateBehavior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_ids: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_top_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_bottom_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_display_seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_timeout_seconds: Option<u32>,
    /// 自定义状态主标题（UTF-8，如“思考中”/“WORK”，留空使用默认文案）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    /// 该 Agent 此状态的提示音 ID（None/""=关闭，默认关闭；可为预置或自定义音效 ID）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_id: Option<String>,
    /// 提示音播放次数（1..=5，默认 1）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_repeat: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileConfig {
    /// 兼容旧配置字段（已拆分为 sourceType + enabled；保存时保持同步以便向后兼容）
    #[serde(default = "default_agent_source_mode")]
    pub mode: AgentSourceMode,
    /// 来源类型：local（本地监控服务） | external（外部 HTTP 自主上报）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_type: Option<AgentSourceType>,
    /// 是否启用该来源（缺省时由历史 mode 推断）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub label: String,
    pub dot_color: String,
    /// 胶囊圆点是否自动对齐当前状态条颜色（默认开启）
    #[serde(default = "default_true")]
    pub dot_follow_bar_color: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip_bg_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip_fg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer_chip_bg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer_chip_fg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_chip_bg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_chip_fg_color: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub states: BTreeMap<String, AgentStateOverride>,
}

impl AgentProfileConfig {
    pub fn resolved_source_type(&self, agent_id: &str) -> AgentSourceType {
        if let Some(st) = self.source_type {
            return st;
        }
        match self.mode {
            AgentSourceMode::Plugin => AgentSourceType::External,
            AgentSourceMode::File | AgentSourceMode::Hybrid => AgentSourceType::Local,
            AgentSourceMode::Off => {
                if is_builtin_local_agent_id(agent_id) {
                    AgentSourceType::Local
                } else {
                    AgentSourceType::External
                }
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(self.mode != AgentSourceMode::Off)
    }

    /// 规范化 source_type / enabled 与历史 mode 字段，保证新旧配置一致
    pub fn normalize_in_place(&mut self, agent_id: &str) {
        let st = self.resolved_source_type(agent_id);
        let en = self.is_enabled();
        self.source_type = Some(st);
        self.enabled = Some(en);
        self.mode = if !en {
            AgentSourceMode::Off
        } else {
            match st {
                AgentSourceType::Local => AgentSourceMode::File,
                AgentSourceType::External => AgentSourceMode::Plugin,
            }
        };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StateRuleConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_ids: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_display_seconds: Option<u32>,
}

fn default_parallel_switch_mode() -> String {
    "latest_active".to_string()
}

fn default_parallel_switch_seconds() -> u32 {
    10
}

fn default_action_steps_prefix() -> String {
    " [".to_string()
}

fn default_action_steps_suffix() -> String {
    "]".to_string()
}

fn default_parallel_count_prefix() -> String {
    "#".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentGlobalOverrideConfig {
    pub enabled: bool,
    pub dot_color: String,
    /// 胶囊圆点是否自动对齐当前状态条颜色（默认开启）
    #[serde(default = "default_true")]
    pub dot_follow_bar_color: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip_bg_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip_fg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer_chip_bg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer_chip_fg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_chip_bg_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_chip_fg_color: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub states: BTreeMap<String, AgentStateOverride>,
}

impl Default for AgentGlobalOverrideConfig {
    fn default() -> Self {
        let mut states = BTreeMap::new();
        states.insert(
            "working".to_string(),
            AgentStateOverride {
                enabled: Some(true),
                behavior: Some(AgentStateBehavior::Active),
                face_ids: Some(vec![0]),
                bar_color: Some("#38BDF8".to_string()),
                text_top_color: None,
                text_bottom_color: None,
                max_display_seconds: Some(0),
                stale_timeout_seconds: Some(300),
                custom_title: Some("工作中".to_string()),
                sound_id: Some("coin".to_string()),
                sound_repeat: None,
            },
        );
        states.insert(
            "waiting_confirmation".to_string(),
            AgentStateOverride {
                enabled: Some(true),
                behavior: Some(AgentStateBehavior::Attention),
                // 内置图标 0x02000002
                face_ids: Some(vec![0x0200_0002]),
                bar_color: Some("#F5A524".to_string()),
                text_top_color: None,
                text_bottom_color: None,
                max_display_seconds: Some(0),
                stale_timeout_seconds: Some(1800),
                custom_title: None,
                sound_id: Some("boot".to_string()),
                sound_repeat: None,
            },
        );
        states.insert(
            "completed".to_string(),
            AgentStateOverride {
                enabled: Some(true),
                behavior: Some(AgentStateBehavior::Terminal),
                // 内置表情 0x01000020
                face_ids: Some(vec![0x0100_0020]),
                bar_color: Some("#2FBF71".to_string()),
                text_top_color: None,
                text_bottom_color: None,
                max_display_seconds: Some(10),
                stale_timeout_seconds: Some(0),
                custom_title: Some("任务完成".to_string()),
                sound_id: Some("done".to_string()),
                sound_repeat: Some(2),
            },
        );
        states.insert(
            "failed".to_string(),
            AgentStateOverride {
                enabled: Some(true),
                behavior: Some(AgentStateBehavior::TerminalError),
                // 内置表情 0x0100000E
                face_ids: Some(vec![0x0100_000E]),
                bar_color: Some("#EF4444".to_string()),
                text_top_color: None,
                text_bottom_color: None,
                max_display_seconds: Some(15),
                stale_timeout_seconds: Some(0),
                custom_title: None,
                sound_id: Some("error".to_string()),
                sound_repeat: None,
            },
        );
        states.insert(
            "interrupted".to_string(),
            AgentStateOverride {
                enabled: Some(true),
                behavior: Some(AgentStateBehavior::Terminal),
                // 内置表情 0x0100001A
                face_ids: Some(vec![0x0100_001A]),
                bar_color: Some("#A855F7".to_string()),
                text_top_color: None,
                text_bottom_color: None,
                max_display_seconds: Some(10),
                stale_timeout_seconds: Some(0),
                custom_title: None,
                sound_id: Some("alert".to_string()),
                sound_repeat: Some(2),
            },
        );
        Self {
            enabled: false,
            dot_color: "#38BDF8".to_string(),
            dot_follow_bar_color: true,
            chip_bg_color: Some("#2A384C".to_string()),
            chip_fg_color: Some("#F8FAFC".to_string()),
            timer_chip_bg_color: None,
            timer_chip_fg_color: None,
            parallel_chip_bg_color: None,
            parallel_chip_fg_color: None,
            states,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRuntimeConfig {
    pub enabled: bool,
    pub runtime_dir: Option<String>,
    /// 多 Agent 并行同级切换模式："carousel"（固定时间切换）| "latest_active"（最新活跃优先 + 保护时间）
    #[serde(default = "default_parallel_switch_mode")]
    pub parallel_switch_mode: String,
    /// 全局切换间隔 / 活跃保护时间（1..=300 秒，默认 10 秒）
    #[serde(default = "default_parallel_switch_seconds")]
    pub parallel_switch_seconds: u32,
    /// 来源胶囊后是否追加执行步数（默认开启）
    #[serde(default = "default_true")]
    pub show_action_steps: bool,
    /// 执行步数前缀（默认 " ["，可含空格，如 " <" / "("）
    #[serde(default = "default_action_steps_prefix")]
    pub action_steps_prefix: String,
    /// 执行步数后缀（默认 "]"，如 ">" / ")" / "步"）
    #[serde(default = "default_action_steps_suffix")]
    pub action_steps_suffix: String,
    /// 是否显示并行活跃 Agent 数量独立胶囊（默认开启）
    #[serde(default = "default_true")]
    pub show_parallel_count: bool,
    /// 单任务活跃（仅 1 个 Agent）时是否也显示并行数量胶囊（默认关闭，仅 >=2 并行时显示）
    #[serde(default)]
    pub show_parallel_when_single: bool,
    /// 并行数量胶囊前缀（默认 "#"，显示如 "#3"，可自定义 UTF-8）
    #[serde(default = "default_parallel_count_prefix")]
    pub parallel_count_prefix: String,
    /// 并行数量胶囊后缀（默认空，如 "任务" / "]"）
    #[serde(default)]
    pub parallel_count_suffix: String,
    /// 全局统一接管配置（开启后忽略各 Agent 独立样式/时长/提示音/播放列表，保留各 Agent 自身来源名与监测模式）
    #[serde(default)]
    pub global_override: AgentGlobalOverrideConfig,
    /// Agent 卡片自定义展示顺序（规范化存储，替代硬编码 BUILTIN_ORDER）
    #[serde(default)]
    pub agent_order: Vec<String>,
    #[serde(default)]
    pub agent_profiles: BTreeMap<String, AgentProfileConfig>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct OnlineTagFormat {
    /// sys_load: "both" | "cpu" | "ram" | "rotate"; net: "both" | "down" | "up" | "auto"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// sys_load 自动轮换间隔（1..=60 秒，默认 3 秒）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotate_sec: Option<u32>,
    /// sys_load: 是否显示 % 符号
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_percent: Option<bool>,
    /// 是否显示前缀字符（关闭时隐藏 CPU/RAM 或 D/U 前缀）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_prefix: Option<bool>,
    /// sys_load=CPU 前缀（默认 "CPU "）; net=下载前缀（默认 "D"）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primary_prefix: Option<String>,
    /// sys_load=RAM 前缀（默认 "RAM "）; net=上传前缀（默认 "U"）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary_prefix: Option<String>,
    /// 可选自定义后缀（可打印 ASCII，最多 12 字符）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    /// 网速基准："byte"（字节每秒）| "bit"（比特每秒）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_basis: Option<String>,
    /// 网速换算模式："auto" | "k" | "m" | "g"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_scale: Option<String>,
    /// 自定义 K/M/G 单位文本（如 KB/s、MB/s、GB/s 或 Kb、Mb、Gb）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_k: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_m: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_g: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnlineTagItem {
    pub id: String,
    pub kind: String, // date | week | lunar | ip | net | sys_load | weather | bilibili | github | custom
    /// 可选显示名称（供上位机列表辨识，尤其适用于多个自定义/脚本标签）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub enabled: bool,
    pub bg_color: String,
    pub fg_color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<OnlineTagFormat>,
    /// 自定义 JS 脚本源码（仅 kind="custom" 且 format.mode="script" 时生效）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_code: Option<String>,
    /// 自定义 JS 脚本定时刷新间隔（10..=86400 秒，默认 300 秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_interval_sec: Option<u32>,
}

fn default_fast_refresh_ms() -> u32 {
    1000
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CollectorsConfig {
    #[serde(default = "default_true")]
    pub online_tags_enabled: bool,
    /// 网速与硬件性能标签刷新间隔（100..=10000 ms，默认 2000 ms）
    #[serde(default = "default_fast_refresh_ms")]
    pub fast_refresh_ms: u32,
    #[serde(default = "default_online_tags")]
    pub online_tags: Vec<OnlineTagItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_tags: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_ascii_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather_city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fans_source: Option<String>,
}

pub fn default_online_tags() -> Vec<OnlineTagItem> {
    vec![
        OnlineTagItem {
            id: "tag-ip".into(),
            kind: "ip".into(),
            name: None,
            enabled: true,
            bg_color: "#2B4C59".into(),
            fg_color: "#E0F2FE".into(),
            param: None,
            format: Some(OnlineTagFormat {
                mode: Some("compact".into()),
                ..Default::default()
            }),
            script_code: None,
            script_interval_sec: None,
        },
        OnlineTagItem {
            id: "tag-net".into(),
            kind: "net".into(),
            name: None,
            enabled: true,
            bg_color: "#FF6B2B".into(),
            fg_color: "#FFFFFF".into(),
            param: None,
            format: Some(OnlineTagFormat {
                mode: Some("auto".into()),
                primary_prefix: Some("↓ ".into()),
                secondary_prefix: Some("↑ ".into()),
                suffix: Some(String::new()),
                ..Default::default()
            }),
            script_code: None,
            script_interval_sec: None,
        },
        OnlineTagItem {
            id: "tag-sys".into(),
            kind: "sys_load".into(),
            name: None,
            enabled: true,
            bg_color: "#1890FF".into(),
            fg_color: "#FFFFFF".into(),
            param: None,
            format: Some(OnlineTagFormat {
                mode: Some("rotate".into()),
                rotate_sec: Some(5),
                ..Default::default()
            }),
            script_code: None,
            script_interval_sec: None,
        },
    ]
}

fn default_repeat_one() -> u8 {
    1
}

fn default_display_ten() -> u8 {
    10
}

fn default_hourly_start() -> u8 {
    8
}

fn default_hourly_end() -> u8 {
    22
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuzzerStepConfig {
    pub start_hz: u16,
    pub end_hz: u16,
    pub duty_permille: u16,
    pub duration_ms: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CustomBuzzerPreset {
    pub id: String,
    pub name: String,
    #[serde(default = "default_repeat_one")]
    pub repeat: u8,
    pub steps: Vec<BuzzerStepConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReminderRuleConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// "timer_once" | "timer_interval" | "schedule_daily" | "schedule_once" | "hourly"
    pub kind: String,
    /// 计时提醒：倒计时 / 循环间隔分钟数（1..=1440）
    #[serde(default)]
    pub interval_minutes: u32,
    /// 定时提醒：小时 (0..=23) 与 分钟 (0..=59)
    #[serde(default)]
    pub hour: u8,
    #[serde(default)]
    pub minute: u8,
    /// 定时单次提醒：可选日期 YYYY-MM-DD（空则取最近一次未来 HH:MM）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub once_date: Option<String>,
    /// 整点提醒起止小时（含）
    #[serde(default = "default_hourly_start")]
    pub hourly_start_hour: u8,
    #[serde(default = "default_hourly_end")]
    pub hourly_end_hour: u8,
    /// 音效 ID（None/""=无音效，预置如 "done"/"alert"/"coin"/"boot"/"bubble"/"error"，或自定义预设 id）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_id: Option<String>,
    /// 触发提醒播放几次音效 (1..=5)
    #[serde(default = "default_repeat_one")]
    pub sound_repeat: u8,
    /// 触发提醒时播放的表情/图片播放列表（wire_id，最多 16 项；空则不切表情）
    #[serde(default)]
    pub face_ids: Vec<u32>,
    /// 触发提醒视觉展示持续秒数（3..=60，默认 10）
    #[serde(default = "default_display_ten")]
    pub display_seconds: u8,
    /// 触发时临时接管主页胶囊标签文本（1..=40 ASCII；为空则不接管）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_text: Option<String>,
    /// 临时胶囊底色
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_bg_color: Option<String>,
    /// 临时胶囊字色
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_fg_color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlertsConfig {
    pub enabled: bool,
    pub quiet_start_hour: u8,
    pub quiet_end_hour: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_presets: Option<BTreeMap<String, Option<String>>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub event_repeats: BTreeMap<String, u8>,
    #[serde(default)]
    pub reminders: Vec<ReminderRuleConfig>,
    #[serde(default)]
    pub custom_presets: Vec<CustomBuzzerPreset>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BridgeConfig {
    pub port: u16,
    pub allowed_origins: Vec<String>,
}

fn default_agent_profile(
    mode: AgentSourceMode,
    label: &str,
    dot_color: &str,
    chip_bg: &str,
    chip_fg: &str,
) -> AgentProfileConfig {
    let source_type = match mode {
        AgentSourceMode::Plugin => AgentSourceType::External,
        _ => AgentSourceType::Local,
    };
    let enabled = mode != AgentSourceMode::Off;
    let mut states = BTreeMap::new();
    states.insert(
        "working".to_string(),
        AgentStateOverride {
            enabled: Some(true),
            behavior: Some(AgentStateBehavior::Active),
            face_ids: Some(vec![0]),
            bar_color: Some("#38BDF8".to_string()),
            text_top_color: None,
            text_bottom_color: None,
            max_display_seconds: Some(0),
            stale_timeout_seconds: Some(300),
            sound_id: None,
            sound_repeat: None,
            custom_title: None,
        },
    );
    states.insert(
        "waiting_confirmation".to_string(),
        AgentStateOverride {
            enabled: Some(true),
            behavior: Some(AgentStateBehavior::Attention),
            face_ids: Some(vec![0]),
            bar_color: Some("#F5A524".to_string()),
            text_top_color: None,
            text_bottom_color: None,
            max_display_seconds: Some(0),
            stale_timeout_seconds: Some(1800),
            sound_id: None,
            sound_repeat: None,
            custom_title: None,
        },
    );
    states.insert(
        "completed".to_string(),
        AgentStateOverride {
            enabled: Some(true),
            behavior: Some(AgentStateBehavior::Terminal),
            face_ids: Some(vec![0]),
            bar_color: Some("#2FBF71".to_string()),
            text_top_color: None,
            text_bottom_color: None,
            max_display_seconds: Some(10),
            stale_timeout_seconds: Some(0),
            sound_id: None,
            sound_repeat: None,
            custom_title: None,
        },
    );
    states.insert(
        "failed".to_string(),
        AgentStateOverride {
            enabled: Some(true),
            behavior: Some(AgentStateBehavior::TerminalError),
            face_ids: Some(vec![0]),
            bar_color: Some("#EF4444".to_string()),
            text_top_color: None,
            text_bottom_color: None,
            max_display_seconds: Some(15),
            stale_timeout_seconds: Some(0),
            sound_id: None,
            sound_repeat: None,
            custom_title: None,
        },
    );
    states.insert(
        "interrupted".to_string(),
        AgentStateOverride {
            enabled: Some(true),
            behavior: Some(AgentStateBehavior::Terminal),
            face_ids: Some(vec![0]),
            bar_color: Some("#A855F7".to_string()),
            text_top_color: None,
            text_bottom_color: None,
            max_display_seconds: Some(10),
            stale_timeout_seconds: Some(0),
            sound_id: None,
            sound_repeat: None,
            custom_title: None,
        },
    );

    AgentProfileConfig {
        mode,
        source_type: Some(source_type),
        enabled: Some(enabled),
        label: label.to_string(),
        dot_color: dot_color.to_string(),
        dot_follow_bar_color: true,
        chip_bg_color: Some(chip_bg.to_string()),
        chip_fg_color: Some(chip_fg.to_string()),
        timer_chip_bg_color: None,
        timer_chip_fg_color: None,
        parallel_chip_bg_color: None,
        parallel_chip_fg_color: None,
        states,
    }
}

pub fn default_agent_profiles() -> BTreeMap<String, AgentProfileConfig> {
    let mut map = BTreeMap::new();
    map.insert(
        "codex".into(),
        default_agent_profile(AgentSourceMode::File, "Codex", "#0EA5E9", "#132433", "#BAE6FD"),
    );
    map.insert(
        "claude".into(),
        default_agent_profile(AgentSourceMode::File, "Claude", "#0EA5E9", "#132433", "#BAE6FD"),
    );
    map.insert(
        "antigravity".into(),
        default_agent_profile(AgentSourceMode::File, "AGY", "#0EA5E9", "#132433", "#BAE6FD"),
    );
    map.insert(
        "deepseek".into(),
        default_agent_profile(AgentSourceMode::File, "DeepSeek", "#0EA5E9", "#132433", "#BAE6FD"),
    );
    map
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
        event_presets.insert("completed".to_string(), Some("triad_up".to_string()));
        event_presets.insert("failed".to_string(), Some("low_warn".to_string()));
        event_presets.insert(
            "waiting_confirmation".to_string(),
            Some("double_beep".to_string()),
        );

        Self {
            schema_version: 1,
            device: DeviceConfig {
                auto_connect: true,
                auto_start: false,
                auto_time_sync: true,
                play_connect_beep: false,
                firmware_profile: "auto".into(),
                preferred_uid: None,
            },
            agent_runtime: AgentRuntimeConfig {
                enabled: true,
                runtime_dir: None,
                parallel_switch_mode: default_parallel_switch_mode(),
                parallel_switch_seconds: default_parallel_switch_seconds(),
                show_action_steps: true,
                action_steps_prefix: default_action_steps_prefix(),
                action_steps_suffix: default_action_steps_suffix(),
                show_parallel_count: true,
                show_parallel_when_single: false,
                parallel_count_prefix: default_parallel_count_prefix(),
                parallel_count_suffix: String::new(),
                global_override: AgentGlobalOverrideConfig::default(),
                agent_order: vec![
                    "codex".into(),
                    "claude".into(),
                    "antigravity".into(),
                    "deepseek".into(),
                ],
                agent_profiles: default_agent_profiles(),
                standby_face_ids: Some(vec![0]),
                state_rules: Some(state_rules),
            },
            hardware_metrics: HardwareMetricsConfig {
                provider: "none".into(),
                endpoint_url: Some("http://127.0.0.1:8085/data.json".into()),
                poll_interval_ms: 2000,
                field_mapping: None,
            },
            collectors: CollectorsConfig {
                online_tags_enabled: true,
                fast_refresh_ms: 1000,
                online_tags: default_online_tags(),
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
                event_repeats: BTreeMap::new(),
                reminders: Vec::new(),
                custom_presets: Vec::new(),
            },
            bridge: BridgeConfig {
                port: 17307,
                allowed_origins: vec![
                    "https://peekbit.aoangen.top".into(),
                    "http://localhost:5173".into(),
                    "http://127.0.0.1:5173".into(),
                ],
            },
            registry: RegistryConfig::default(),
            bottom_canvas_fonts: BottomCanvasFontsConfig::default(),
            developer_options: false,
        }
    }
}

fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7
        && bytes[0] == b'#'
        && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_utf8_label(label: &str, max_bytes: usize) -> bool {
    let bytes = label.as_bytes();
    if bytes.is_empty() || bytes.len() > max_bytes {
        return false;
    }
    let mut has_visible = false;
    for ch in label.chars() {
        let cp = ch as u32;
        // 允许全部可打印 ASCII 与合法非控制 Unicode（含中文、日韩文、扩展符号与全平面 Emoji）
        let ok = (0x20..=0x7E).contains(&cp) || cp >= 0x00A0;
        if !ok {
            return false;
        }
        if ch != ' ' {
            has_visible = true;
        }
    }
    has_visible
}

fn is_valid_ascii_affix(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() > 32 {
        return false;
    }
    value.chars().all(|ch| {
        let cp = ch as u32;
        (0x20..=0x7E).contains(&cp) || cp >= 0x00A0
    })
}

impl DaemonConfig {
    pub fn normalize_profiles(&mut self) {
        for (agent_id, profile) in &mut self.agent_runtime.agent_profiles {
            profile.normalize_in_place(agent_id);
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.schema_version != 1 {
            return Err(ConfigError::Validation(format!(
                "不支持的配置文件版本: {}",
                self.schema_version
            )));
        }
        if !matches!(
            self.device.firmware_profile.as_str(),
            "auto" | "clock-agent" | "hw-monitor"
        ) {
            return Err(ConfigError::Validation(format!(
                "无效的固件功能模式: {}",
                self.device.firmware_profile
            )));
        }
        if !matches!(
            self.agent_runtime.parallel_switch_mode.as_str(),
            "carousel" | "latest_active"
        ) {
            return Err(ConfigError::Validation(format!(
                "无效的多 Agent 并行切换模式: {}",
                self.agent_runtime.parallel_switch_mode
            )));
        }
        if !(1..=300).contains(&self.agent_runtime.parallel_switch_seconds) {
            return Err(ConfigError::Validation(
                "多 Agent 并行切换/保护时间必须在 1 至 300 秒之间".into(),
            ));
        }
        let go = &self.agent_runtime.global_override;
        if !is_hex_color(&go.dot_color) {
            return Err(ConfigError::Validation("全局配置的圆点色格式无效".into()));
        }
        if let Some(bg) = &go.chip_bg_color {
            if !is_hex_color(bg) {
                return Err(ConfigError::Validation("全局配置的胶囊底色格式无效".into()));
            }
        }
        if let Some(fg) = &go.chip_fg_color {
            if !is_hex_color(fg) {
                return Err(ConfigError::Validation("全局配置的胶囊字色格式无效".into()));
            }
        }
        for (state_key, rule) in &go.states {
            if let Some(faces) = &rule.face_ids {
                if faces.len() > 16
                    || faces
                        .iter()
                        .any(|&id| crate::protocol::ufw1::normalize_face_wire_id(id).is_none())
                {
                    return Err(ConfigError::Validation(format!(
                        "全局配置.{state_key} 的表情/图片播放列表包含无效项或超过 16 项"
                    )));
                }
            }
        }
        for (agent_id, profile) in &self.agent_runtime.agent_profiles {
            if agent_id.is_empty() || agent_id.len() > 64 {
                return Err(ConfigError::Validation(format!(
                    "无效的 Agent ID: {agent_id}"
                )));
            }
            if !is_valid_utf8_label(&profile.label, 64) {
                return Err(ConfigError::Validation(format!(
                    "Agent [{agent_id}] 的显示名称不能为空且不能超过 64 字节"
                )));
            }
            if !is_hex_color(&profile.dot_color) {
                return Err(ConfigError::Validation(format!(
                    "Agent [{agent_id}] 的圆点色格式无效"
                )));
            }
            if let Some(bg) = &profile.chip_bg_color {
                if !is_hex_color(bg) {
                    return Err(ConfigError::Validation(format!(
                        "Agent [{agent_id}] 的胶囊底色格式无效"
                    )));
                }
            }
            if let Some(fg) = &profile.chip_fg_color {
                if !is_hex_color(fg) {
                    return Err(ConfigError::Validation(format!(
                        "Agent [{agent_id}] 的胶囊字色格式无效"
                    )));
                }
            }
            for (state_key, rule) in &profile.states {
                let valid_key = !state_key.is_empty()
                    && state_key.len() <= 48
                    && state_key != "idle"
                    && state_key
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
                if !valid_key {
                    return Err(ConfigError::Validation(format!(
                        "Agent [{agent_id}] 的状态标识 [{state_key}] 无效（仅支持 1..48 位小写字母、数字、下划线或连字符，且不能为 idle）"
                    )));
                }
                if let Some(faces) = &rule.face_ids {
                    if faces.len() > 16
                        || faces
                            .iter()
                            .any(|&id| crate::protocol::ufw1::normalize_face_wire_id(id).is_none())
                    {
                        return Err(ConfigError::Validation(format!(
                            "Agent [{agent_id}].{state_key} 的表情/图片播放列表包含无效项或超过 16 项"
                        )));
                    }
                }
                if let Some(bar) = &rule.bar_color {
                    if !is_hex_color(bar) {
                        return Err(ConfigError::Validation(format!(
                            "Agent [{agent_id}].{state_key} 的状态条颜色格式无效"
                        )));
                    }
                }
                if let Some(sec) = rule.max_display_seconds {
                    if sec > 3600 {
                        return Err(ConfigError::Validation(format!(
                            "Agent [{agent_id}].{state_key} 的最长显示时长不能超过 3600 秒"
                        )));
                    }
                }
                if let Some(sec) = rule.stale_timeout_seconds {
                    if sec > 86400 {
                        return Err(ConfigError::Validation(format!(
                            "Agent [{agent_id}].{state_key} 的超时时长不能超过 86400 秒"
                        )));
                    }
                }
            }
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
                "硬件监控刷新间隔必须在 500 至 60000 毫秒之间".into(),
            ));
        }
        if !(100..=10000).contains(&self.collectors.fast_refresh_ms) {
            return Err(ConfigError::Validation(
                "网速与硬件性能刷新率必须在 100 至 10000 毫秒之间".into(),
            ));
        }
        if self.collectors.online_tags.len() > 5 {
            return Err(ConfigError::Validation(
                "在线标签数量最多为 5 个".into(),
            ));
        }
        for item in &self.collectors.online_tags {
            if !matches!(
                item.kind.as_str(),
                "date"
                    | "week"
                    | "lunar"
                    | "ip"
                    | "net"
                    | "sys_load"
                    | "weather"
                    | "bilibili"
                    | "github"
                    | "custom"
            ) {
                return Err(ConfigError::Validation(format!(
                    "无效的在线标签类型: {}",
                    item.kind
                )));
            }
            if !is_hex_color(&item.bg_color) || !is_hex_color(&item.fg_color) {
                return Err(ConfigError::Validation(format!(
                    "在线标签 [{}] 颜色格式无效",
                    item.id
                )));
            }
            if let Some(ref fmt) = item.format {
                for (_field, val) in [
                    ("primaryPrefix", fmt.primary_prefix.as_deref()),
                    ("secondaryPrefix", fmt.secondary_prefix.as_deref()),
                    ("suffix", fmt.suffix.as_deref()),
                    ("unitK", fmt.unit_k.as_deref()),
                    ("unitM", fmt.unit_m.as_deref()),
                    ("unitG", fmt.unit_g.as_deref()),
                ] {
                    if let Some(s) = val {
                        if !is_valid_ascii_affix(s) {
                            return Err(ConfigError::Validation(format!(
                                "在线标签 [{}] 的前后缀或单位格式无效，或长度超过 18 字节",
                                item.id
                            )));
                        }
                    }
                }
            }
            if let Some(ref code) = item.script_code {
                if code.len() > crate::script_engine::MAX_SCRIPT_BYTES {
                    return Err(ConfigError::Validation(format!(
                        "在线标签 [{}] 的脚本大小不能超过 32 KB",
                        item.id
                    )));
                }
            }
            if let Some(sec) = item.script_interval_sec {
                if !(crate::script_engine::MIN_SCRIPT_INTERVAL_SEC
                    ..=crate::script_engine::MAX_SCRIPT_INTERVAL_SEC)
                    .contains(&sec)
                {
                    return Err(ConfigError::Validation(format!(
                        "在线标签 [{}] 的脚本刷新间隔必须在 10 至 86400 秒之间",
                        item.id
                    )));
                }
            }
        }
        if self.alerts.quiet_start_hour > 23 || self.alerts.quiet_end_hour > 23 {
            return Err(ConfigError::Validation(
                "静音时段小时数必须在 0 至 23 之间".into(),
            ));
        }
        for preset in &self.alerts.custom_presets {
            if preset.id.trim().is_empty() || preset.name.trim().is_empty() {
                return Err(ConfigError::Validation("自定义蜂鸣音效缺少 ID 或名称".into()));
            }
            if !(1..=5).contains(&preset.repeat) {
                return Err(ConfigError::Validation(format!(
                    "自定义音效 [{}] 的循环次数必须在 1 至 5 之间",
                    preset.name
                )));
            }
            if preset.steps.is_empty() || preset.steps.len() > 16 {
                return Err(ConfigError::Validation(format!(
                    "自定义音效 [{}] 的步骤数必须在 1 至 16 之间",
                    preset.name
                )));
            }
        }
        for rule in &self.alerts.reminders {
            if !matches!(
                rule.kind.as_str(),
                "timer_once" | "timer_interval" | "schedule_daily" | "schedule_once" | "hourly"
            ) {
                return Err(ConfigError::Validation(format!(
                    "提醒 [{}] 的类型无效: {}",
                    rule.name, rule.kind
                )));
            }
            if rule.hour > 23 || rule.minute > 59 {
                return Err(ConfigError::Validation(format!(
                    "提醒 [{}] 的定时时间越界",
                    rule.name
                )));
            }
            if rule.hourly_start_hour > 23 || rule.hourly_end_hour > 23 {
                return Err(ConfigError::Validation(format!(
                    "提醒 [{}] 的整点时段越界",
                    rule.name
                )));
            }
            if rule.face_ids.len() > 16
                || rule
                    .face_ids
                    .iter()
                    .any(|&id| crate::protocol::ufw1::normalize_face_wire_id(id).is_none())
            {
                return Err(ConfigError::Validation(format!(
                    "提醒 [{}] 的表情播放列表包含无效项或超过 16 项",
                    rule.name
                )));
            }
            if let Some(bg) = &rule.tag_bg_color {
                if !is_hex_color(bg) {
                    return Err(ConfigError::Validation(format!(
                        "提醒 [{}] 的胶囊底色无效",
                        rule.name
                    )));
                }
            }
            if let Some(fg) = &rule.tag_fg_color {
                if !is_hex_color(fg) {
                    return Err(ConfigError::Validation(format!(
                        "提醒 [{}] 的胶囊字色无效",
                        rule.name
                    )));
                }
            }
        }
        if self.bridge.port != 17307 {
            return Err(ConfigError::Validation(
                "本地通信端口必须固定为 17307".into(),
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
    let mut cfg: DaemonConfig = serde_json::from_str(&text)?;
    if cfg.agent_runtime.agent_profiles.is_empty() {
        cfg.agent_runtime.agent_profiles = default_agent_profiles();
    }
    cfg.normalize_profiles();
    cfg.validate()?;
    Ok(cfg)
}

pub fn save_atomic(path: &Path, cfg: &DaemonConfig) -> Result<(), ConfigError> {
    let mut normalized = cfg.clone();
    normalized.normalize_profiles();
    normalized.validate()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(&normalized)?;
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
        assert!(cfg.agent_runtime.agent_profiles.contains_key("codex"));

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

    #[test]
    fn validates_utf8_and_rejects_invalid_agent_label() {
        let mut cfg = DaemonConfig::default();
        if let Some(p) = cfg.agent_runtime.agent_profiles.get_mut("claude") {
            p.label = "🚀 日本語テスト".to_string(); // 支持全平面 Unicode 与 Emoji
        }
        assert!(cfg.validate().is_ok());

        if let Some(p) = cfg.agent_runtime.agent_profiles.get_mut("claude") {
            p.label = "超".repeat(25); // 75 B > 64 B
        }
        assert!(cfg.validate().is_err());

        if let Some(p) = cfg.agent_runtime.agent_profiles.get_mut("claude") {
            p.label = "A\nB".to_string(); // control char
        }
        assert!(cfg.validate().is_err());
    }
}
