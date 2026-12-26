//! 外部 Agent_Status_Runtime v0.3 连接发现、/v3/info 校验与 /v3/events SSE 实时订阅客户端
//!
//! 安全与隐私约束（遵循 peekbit-spec/contracts/AGENT_INGRESS_SPEC.md）：
//! - 仅接受本机回环 http://127.0.0.1 / http://[::1] 地址；
//! - 严禁将 token 写入日志、URL 或返回给前端 UI；
//! - 严禁存储或转发用户 Prompt、项目路径、工具入参或思考正文。

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

use directories::BaseDirs;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::pipelines::AgentArbitratorPipeline;
use crate::state::AppState;

const MAX_CONNECTION_FILE_BYTES: u64 = 16 * 1024;
const SSE_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_STATUS_LOGS: usize = 120;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatusLogEntry {
    pub id: u64,
    pub timestamp_ms: u64,
    /// "ingress"（监控服务传入） | "push"（后续实际推送到设备） | "system"（连接与生命周期）
    pub channel: String,
    /// "info" | "warn" | "error"
    pub level: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub event_type: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_preview: Option<String>,
}

pub const MAX_DISCOVERED_STATES_PER_AGENT: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredAgentState {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// "active" | "attention" | "terminal" | "terminal_error"
    pub behavior: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_display_seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_timeout_seconds: Option<u32>,
    /// "register"（插件主动声明） | "report"（上报时被动发现）
    pub origin: String,
    pub last_seen_at_ms: u64,
}

/// 常见推荐扩展状态的内置语义词典：(建议中文显示名, 默认行为角色, 建议色条)
pub fn known_extended_state_defaults(key: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match key {
        "thinking" => Some(("思考中", "active", "#38BDF8")),
        "responding" => Some(("输出回复", "active", "#22D3EE")),
        "tool_running" => Some(("执行工具", "active", "#6366F1")),
        "plan_review" => Some(("待审方案", "attention", "#F5A524")),
        "asking" => Some(("等待回复", "attention", "#EC4899")),
        "retrying" => Some(("重试中", "active", "#FB923C")),
        "compacting" => Some(("整理上下文", "active", "#94A3B8")),
        _ => None,
    }
}

/// 校验并判断某个 state key 是否为可自动发现的外部扩展状态（排除 5 基础态与 idle 别名）
pub fn is_valid_extended_state_key(key: &str) -> bool {
    if key.is_empty() || key.len() > 48 {
        return false;
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return false;
    }
    !matches!(
        key,
        "working"
            | "waiting_confirmation"
            | "completed"
            | "failed"
            | "interrupted"
            | "idle"
            | "standby"
            | "clear"
            | "ready"
    )
}

/// 规范化行为角色字符串，缺失或非法时回落到内置词典或 "active"
pub fn normalize_behavior_str(raw: Option<&str>, key: &str) -> String {
    if let Some(b) = raw.map(str::trim).map(str::to_ascii_lowercase) {
        if matches!(
            b.as_str(),
            "active" | "attention" | "terminal" | "terminal_error"
        ) {
            return b;
        }
    }
    known_extended_state_defaults(key)
        .map(|(_, b, _)| b.to_string())
        .unwrap_or_else(|| "active".to_string())
}

/// 严格校验 #RRGGBB 颜色串
pub fn sanitize_hex_color(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s.to_ascii_uppercase())
    } else {
        None
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLiveStatus {
    pub agent_id: String,
    /// "working" | "waiting_confirmation" | "completed" | "failed" | "interrupted" | "idle" | "unknown" | 自定义状态 key
    pub live_state: String,
    /// "healthy" | "degraded" | "unavailable" | "unknown"
    pub health: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health_detail: Option<String>,
    pub active_sessions: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_fact_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_updated_at_ms: Option<u64>,
    /// "local" | "external"（区分本地监控服务发现与外部 HTTP 上报，避免本地服务断线清空外部状态）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_origin: Option<String>,
    /// 外部上报携带的建议显示名（供未建卡片时的自动发现一键添加使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_label: Option<String>,
    /// 外部插件通过 /v1/agent/register 主动声明或上报期间被动发现的扩展状态清单
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub discovered_states: BTreeMap<String, DiscoveredAgentState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilityItem {
    pub agent: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub surfaces: Vec<String>,
    #[serde(default)]
    pub facts: Vec<String>,
    #[serde(default)]
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIngressSnapshot {
    /// "disabled" | "not_installed" | "service_offline" | "connecting" | "connected" | "auth_error" | "schema_mismatch" | "config_error" | "error"
    pub status: String,
    pub status_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub connection_file_path: String,
    pub connection_file_exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_exe_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_event_at_ms: Option<u64>,
    pub fact_count: u64,
    pub agents: BTreeMap<String, AgentLiveStatus>,
    pub capabilities: Vec<RuntimeCapabilityItem>,
    pub recent_logs: Vec<AgentStatusLogEntry>,
}

impl Default for AgentIngressSnapshot {
    fn default() -> Self {
        let default_path = resolve_connection_file_path(None);
        Self {
            status: "not_installed".to_string(),
            status_label: "未检测到服务".to_string(),
            detail: None,
            connection_file_path: default_path.to_string_lossy().to_string(),
            connection_file_exists: false,
            endpoint_url: None,
            runtime_pid: None,
            runtime_exe_path: None,
            runtime_version: None,
            epoch: None,
            last_event_at_ms: None,
            fact_count: 0,
            agents: BTreeMap::new(),
            capabilities: Vec::new(),
            recent_logs: Vec::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ConnectionFile {
    url: String,
    token: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    epoch: Option<Value>,
}

struct AgentTracker {
    sessions: BTreeMap<String, HashSet<String>>,
}

impl AgentTracker {
    fn new() -> Self {
        Self {
            sessions: BTreeMap::new(),
        }
    }

    fn clear_sessions(&mut self) {
        self.sessions.clear();
    }
}

#[derive(Debug, Clone)]
struct RuntimeLaunchSpec {
    exe_path: String,
    args: Vec<String>,
}

pub struct AgentIngressManager {
    snapshot: RwLock<AgentIngressSnapshot>,
    tracker: RwLock<AgentTracker>,
    logs: RwLock<VecDeque<AgentStatusLogEntry>>,
    log_seq: AtomicU64,
    last_system_sig: RwLock<Option<String>>,
    last_launch_spec: RwLock<Option<RuntimeLaunchSpec>>,
    wake_notify: Notify,
    wake_gen: AtomicU64,
}

impl AgentIngressManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            snapshot: RwLock::new(AgentIngressSnapshot::default()),
            tracker: RwLock::new(AgentTracker::new()),
            logs: RwLock::new(VecDeque::with_capacity(MAX_STATUS_LOGS)),
            log_seq: AtomicU64::new(1),
            last_system_sig: RwLock::new(None),
            last_launch_spec: RwLock::new(None),
            wake_notify: Notify::new(),
            wake_gen: AtomicU64::new(0),
        })
    }

    pub fn snapshot(&self) -> AgentIngressSnapshot {
        let mut snap = self
            .snapshot
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        if snap.runtime_exe_path.is_none() {
            if let Ok(spec) = self.last_launch_spec.read() {
                snap.runtime_exe_path = spec.as_ref().map(|s| s.exe_path.clone());
            }
        }
        if let Ok(logs) = self.logs.read() {
            snap.recent_logs = logs.iter().cloned().collect();
        }
        snap
    }

    pub fn clear_logs(&self) {
        if let Ok(mut logs) = self.logs.write() {
            logs.clear();
        }
        if let Ok(mut sig) = self.last_system_sig.write() {
            *sig = None;
        }
    }

    /// 通用日志写入入口（供监控服务传入、系统状态变更与后续实际推送管线共用）
    pub fn push_log(
        &self,
        channel: &str,
        level: &str,
        agent_id: Option<String>,
        event_type: &str,
        summary: String,
        data_preview: Option<String>,
    ) {
        let id = self.log_seq.fetch_add(1, Ordering::Relaxed);
        let entry = AgentStatusLogEntry {
            id,
            timestamp_ms: now_ms(),
            channel: channel.to_string(),
            level: level.to_string(),
            agent_id,
            event_type: event_type.to_string(),
            summary,
            data_preview,
        };
        if let Ok(mut logs) = self.logs.write() {
            if logs.len() >= MAX_STATUS_LOGS {
                logs.pop_front();
            }
            logs.push_back(entry);
        }
    }

    /// 供后续裁决与设备推送管线记录实际下发的显示内容
    pub fn record_push_log(
        &self,
        agent_id: Option<String>,
        event_type: &str,
        summary: String,
        data_preview: Option<String>,
    ) {
        self.push_log("push", "info", agent_id, event_type, summary, data_preview);
    }

    /// 将裁决管线的真实会话状态与活跃会话数同步回各 Agent 卡片视图
    pub fn sync_agent_live_states(&self, states: &BTreeMap<String, (String, u32)>) {
        self.update_snapshot(|s| {
            for (agent_id, (live_state, active_sessions)) in states {
                if let Some(entry) = s.agents.get_mut(agent_id) {
                    entry.live_state = live_state.clone();
                    entry.active_sessions = *active_sessions;
                }
            }
        });
    }

    /// 记录来自 POST /v1/agent/register 的插件能力与扩展状态声明（不改写用户已保存配置）
    pub fn record_external_register(
        &self,
        agent_id: &str,
        suggested_label: Option<&str>,
        states: Vec<DiscoveredAgentState>,
        plugin_version: Option<&str>,
    ) -> usize {
        let now = now_ms();
        let clean_id = agent_id.trim().to_ascii_lowercase();
        let clean_suggested = suggested_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(24).collect::<String>());
        let mut stored_count = 0usize;

        self.update_snapshot(|s| {
            s.last_event_at_ms = Some(now);
            let entry = s
                .agents
                .entry(clean_id.clone())
                .or_insert_with(|| AgentLiveStatus {
                    agent_id: clean_id.clone(),
                    live_state: "idle".to_string(),
                    health: "healthy".to_string(),
                    health_detail: None,
                    active_sessions: 0,
                    last_fact_kind: Some("http.register".to_string()),
                    last_updated_at_ms: Some(now),
                    source_origin: Some("external".to_string()),
                    suggested_label: clean_suggested.clone(),
                    discovered_states: BTreeMap::new(),
                });
            entry.health = "healthy".to_string();
            entry.last_fact_kind = Some("http.register".to_string());
            entry.last_updated_at_ms = Some(now);
            entry.source_origin = Some("external".to_string());
            if clean_suggested.is_some() {
                entry.suggested_label = clean_suggested;
            }
            for mut item in states {
                if !is_valid_extended_state_key(&item.key) {
                    continue;
                }
                if !entry.discovered_states.contains_key(&item.key)
                    && entry.discovered_states.len() >= MAX_DISCOVERED_STATES_PER_AGENT
                {
                    break;
                }
                item.origin = "register".to_string();
                item.last_seen_at_ms = now;
                entry.discovered_states.insert(item.key.clone(), item);
                stored_count += 1;
            }
        });

        let ver_part = plugin_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|v| format!(" v{v}"))
            .unwrap_or_default();
        self.push_log(
            "ingress",
            "info",
            Some(clean_id),
            "http.register",
            format!("外部插件能力注册{ver_part}（声明 {stored_count} 个扩展状态）"),
            None,
        );
        stored_count
    }

    /// 记录来自 127.0.0.1:17307 外部 HTTP 接口的状态上报（独立于本地 Runtime 连接状态）
    #[allow(clippy::too_many_arguments)]
    pub fn record_external_report(
        &self,
        agent_id: &str,
        state_key: &str,
        accepted: bool,
        active_sessions: u32,
        event_label: &str,
        summary: String,
        data_preview: Option<String>,
        suggested_label: Option<&str>,
        discovered_state: Option<DiscoveredAgentState>,
    ) {
        let now = now_ms();
        let clean_id = agent_id.trim().to_ascii_lowercase();
        let clean_suggested = suggested_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());

        self.update_snapshot(|s| {
            s.last_event_at_ms = Some(now);
            s.fact_count = s.fact_count.saturating_add(1);
            let entry = s
                .agents
                .entry(clean_id.clone())
                .or_insert_with(|| AgentLiveStatus {
                    agent_id: clean_id.clone(),
                    live_state: "idle".to_string(),
                    health: "healthy".to_string(),
                    health_detail: None,
                    active_sessions: 0,
                    last_fact_kind: None,
                    last_updated_at_ms: Some(now),
                    source_origin: Some("external".to_string()),
                    suggested_label: clean_suggested.clone(),
                    discovered_states: BTreeMap::new(),
                });
            if accepted {
                entry.live_state = state_key.to_string();
                entry.active_sessions = active_sessions;
            }
            entry.health = "healthy".to_string();
            entry.last_fact_kind = Some(event_label.to_string());
            entry.last_updated_at_ms = Some(now);
            entry.source_origin = Some("external".to_string());
            if clean_suggested.is_some() {
                entry.suggested_label = clean_suggested;
            }
            if let Some(mut ds) = discovered_state {
                if is_valid_extended_state_key(&ds.key) {
                    ds.last_seen_at_ms = now;
                    match entry.discovered_states.get_mut(&ds.key) {
                        Some(existing) if existing.origin == "register" => {
                            // 保留插件主动 register 提供的完整元数据，仅刷新最近活跃时间
                            existing.last_seen_at_ms = now;
                        }
                        Some(existing) => {
                            existing.last_seen_at_ms = now;
                            if existing.label.is_none() && ds.label.is_some() {
                                existing.label = ds.label;
                            }
                            if existing.bar_color.is_none() && ds.bar_color.is_some() {
                                existing.bar_color = ds.bar_color;
                            }
                            if ds.behavior != "active" && existing.behavior == "active" {
                                existing.behavior = ds.behavior;
                            }
                        }
                        None => {
                            if entry.discovered_states.len() < MAX_DISCOVERED_STATES_PER_AGENT {
                                entry.discovered_states.insert(ds.key.clone(), ds);
                            }
                        }
                    }
                }
            }
        });

        let level = if accepted { "info" } else { "warn" };
        self.push_log(
            "ingress",
            level,
            Some(clean_id),
            event_label,
            summary,
            data_preview,
        );
    }

    /// 记录外部 HTTP 接口显式清空会话
    pub fn record_external_clear(
        &self,
        agent_id: &str,
        session_id: Option<&str>,
        cleared_count: usize,
        remaining_active: u32,
    ) {
        let now = now_ms();
        let clean_id = agent_id.trim().to_ascii_lowercase();
        self.update_snapshot(|s| {
            if let Some(entry) = s.agents.get_mut(&clean_id) {
                entry.active_sessions = remaining_active;
                if remaining_active == 0 {
                    entry.live_state = "idle".to_string();
                }
                entry.last_fact_kind = Some("http.clear".to_string());
                entry.last_updated_at_ms = Some(now);
            }
        });
        let target = match session_id {
            Some(sid) => format!("会话 {sid}"),
            None => "全部会话".to_string(),
        };
        self.push_log(
            "ingress",
            "info",
            Some(clean_id),
            "http.clear",
            format!("外部接口清空{target}（已清除 {cleared_count} 条）"),
            None,
        );
    }

    pub fn cache_launch_spec_from_pid(&self, pid: u32) -> Option<String> {
        let spec = inspect_runtime_process(pid)?;
        let exe = spec.exe_path.clone();
        if let Ok(mut guard) = self.last_launch_spec.write() {
            *guard = Some(spec);
        }
        self.update_snapshot(|s| {
            s.runtime_exe_path = Some(exe.clone());
        });
        Some(exe)
    }

    pub fn stop_runtime_service(&self, runtime_dir: Option<&str>) -> Result<String, String> {
        // 默认安装优先走官方维护命令 `agent-statusd.exe stop`（同步禁用计划任务补启动）
        let is_default_dir = runtime_dir.map(|s| s.trim().is_empty()).unwrap_or(true);
        if is_default_dir {
            if let Some(exe) = default_installed_runtime_exe() {
                run_runtime_maintenance_cmd(&exe, "stop")?;
                let exe_str = exe.to_string_lossy().to_string();
                self.update_snapshot(|s| {
                    s.runtime_exe_path = Some(exe_str.clone());
                });
                self.push_log(
                    "system",
                    "warn",
                    None,
                    "service_stop",
                    "已停止 Agent_Status_Runtime 服务并暂停计划任务补启动".to_string(),
                    Some(exe_str),
                );
                self.trigger_reconnect();
                return Ok("已停止 Agent_Status_Runtime 服务".to_string());
            }
        }

        let pid = self
            .resolve_current_pid(runtime_dir)
            .ok_or_else(|| "未检测到正在运行的 Agent_Status_Runtime 进程 PID".to_string())?;

        let spec = inspect_runtime_process(pid).ok_or_else(|| {
            format!("未找到 PID={pid} 对应的 Agent_Status_Runtime 进程（可能已退出）")
        })?;
        if let Ok(mut guard) = self.last_launch_spec.write() {
            *guard = Some(spec.clone());
        }
        self.update_snapshot(|s| {
            s.runtime_exe_path = Some(spec.exe_path.clone());
        });

        terminate_process_by_pid(pid)?;
        self.push_log(
            "system",
            "warn",
            None,
            "service_stop",
            format!("已停止 Agent_Status_Runtime 服务（PID {pid}）"),
            Some(spec.exe_path),
        );
        self.trigger_reconnect();
        Ok(format!("已停止 Agent_Status_Runtime（PID {pid}）"))
    }

    pub fn restart_runtime_service(&self, runtime_dir: Option<&str>) -> Result<String, String> {
        // 默认安装优先走官方维护命令 `agent-statusd.exe restart`（自动重新启用并拉起计划任务）
        let is_default_dir = runtime_dir.map(|s| s.trim().is_empty()).unwrap_or(true);
        if is_default_dir {
            if let Some(exe) = default_installed_runtime_exe() {
                run_runtime_maintenance_cmd(&exe, "restart")?;
                let exe_str = exe.to_string_lossy().to_string();
                self.update_snapshot(|s| {
                    s.runtime_exe_path = Some(exe_str.clone());
                });
                self.push_log(
                    "system",
                    "info",
                    None,
                    "service_restart",
                    "已静默重启 Agent_Status_Runtime 服务，等待重新握手…".to_string(),
                    Some(exe_str),
                );
                self.trigger_reconnect();
                return Ok("已重启 Agent_Status_Runtime 服务".to_string());
            }
        }

        let mut launch_spec: Option<RuntimeLaunchSpec> = None;

        if let Some(pid) = self.resolve_current_pid(runtime_dir) {
            if let Some(spec) = inspect_runtime_process(pid) {
                launch_spec = Some(spec.clone());
                if let Ok(mut guard) = self.last_launch_spec.write() {
                    *guard = Some(spec.clone());
                }
                self.update_snapshot(|s| {
                    s.runtime_exe_path = Some(spec.exe_path.clone());
                });
                terminate_process_by_pid(pid)?;
                std::thread::sleep(Duration::from_millis(400));
            }
        }

        if launch_spec.is_none() {
            if let Ok(guard) = self.last_launch_spec.read() {
                launch_spec = guard.clone();
            }
        }
        if launch_spec.is_none() {
            launch_spec = discover_installed_runtime_exe();
            if let Some(ref spec) = launch_spec {
                if let Ok(mut guard) = self.last_launch_spec.write() {
                    *guard = Some(spec.clone());
                }
                self.update_snapshot(|s| {
                    s.runtime_exe_path = Some(spec.exe_path.clone());
                });
            }
        }

        let spec = launch_spec.ok_or_else(|| {
            "未能自动定位 Agent_Status_Runtime 可执行文件路径；请先手动启动一次服务，之后即可在此一键重启"
                .to_string()
        })?;

        spawn_runtime_detached(&spec)?;
        self.push_log(
            "system",
            "info",
            None,
            "service_restart",
            "已静默重启 Agent_Status_Runtime 服务，等待重新握手…".to_string(),
            Some(spec.exe_path.clone()),
        );
        self.trigger_reconnect();
        Ok("已重启 Agent_Status_Runtime 服务".to_string())
    }

    fn resolve_current_pid(&self, runtime_dir: Option<&str>) -> Option<u32> {
        if let Some(pid) = self.snapshot().runtime_pid {
            return Some(pid);
        }
        let path = resolve_connection_file_path(runtime_dir);
        read_connection_file(&path).ok().and_then(|c| c.pid)
    }

    fn push_system_log_dedup(&self, level: &str, event_type: &str, summary: String) {
        let sig = format!("{level}:{event_type}:{summary}");
        if let Ok(mut guard) = self.last_system_sig.write() {
            if guard.as_deref() == Some(sig.as_str()) {
                return;
            }
            *guard = Some(sig);
        }
        self.push_log("system", level, None, event_type, summary, None);
    }

    /// 触发后台 SSE 循环立即重新检测配置并重连
    pub fn trigger_reconnect(&self) {
        self.wake_gen.fetch_add(1, Ordering::SeqCst);
        self.wake_notify.notify_waiters();
    }

    fn current_wake_gen(&self) -> u64 {
        self.wake_gen.load(Ordering::SeqCst)
    }

    async fn sleep_or_wake(&self, duration: Duration, seen_gen: u64) -> bool {
        if self.current_wake_gen() != seen_gen {
            return true;
        }
        let _ = tokio::time::timeout(duration, self.wake_notify.notified()).await;
        self.current_wake_gen() != seen_gen
    }

    fn update_snapshot(&self, f: impl FnOnce(&mut AgentIngressSnapshot)) {
        if let Ok(mut guard) = self.snapshot.write() {
            f(&mut guard);
        }
    }

    fn set_disconnected_state(
        &self,
        status: &str,
        status_label: &str,
        detail: Option<String>,
        path: &Path,
        exists: bool,
        endpoint_url: Option<String>,
        runtime_pid: Option<u32>,
    ) {
        if let Ok(mut tracker) = self.tracker.write() {
            tracker.clear_sessions();
        }
        let log_level = match status {
            "disabled" => "info",
            "not_installed" | "service_offline" => "warn",
            _ => "error",
        };
        let log_msg = match &detail {
            Some(d) => format!("{status_label}：{d}"),
            None => status_label.to_string(),
        };
        self.push_system_log_dedup(log_level, status, log_msg);
        self.update_snapshot(|s| {
            s.status = status.to_string();
            s.status_label = status_label.to_string();
            s.detail = detail;
            s.connection_file_path = path.to_string_lossy().to_string();
            s.connection_file_exists = exists;
            s.endpoint_url = endpoint_url;
            s.runtime_pid = runtime_pid;
            s.runtime_version = None;
            s.epoch = None;
            // 仅清理本地监控服务的瞬态卡片状态，保留外部 HTTP 自主上报来源的实时状态与自动发现记录
            s.agents
                .retain(|_, a| a.source_origin.as_deref() == Some("external"));
        });
    }

    fn apply_info_metadata(&self, info: &Value, fallback_epoch: Option<String>) -> Result<Option<String>, String> {
        if let Some(schema) = info.get("schema").and_then(|v| v.as_u64()) {
            if schema != 3 {
                return Err(format!(
                    "检测到协议版本 schema={schema}，当前仅支持 Agent_Status_Runtime v0.3 (schema=3)"
                ));
            }
        }

        let epoch = extract_stringish(info.get("epoch")).or(fallback_epoch);
        let version = info
            .get("version")
            .or_else(|| info.get("runtimeVersion"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let now = now_ms();
        self.update_snapshot(|s| {
            s.runtime_version = version;
            s.epoch = epoch.clone();
            s.last_event_at_ms = Some(now);
            if let Some(sources) = info.get("sources").or_else(|| info.get("collectors")) {
                seed_agents_from_value(sources, &mut s.agents, now);
            }
        });

        Ok(epoch)
    }

    fn handle_sse_event(
        &self,
        event_name: &str,
        data: &str,
        pipeline: Option<&AgentArbitratorPipeline>,
    ) {
        let now = now_ms();
        match event_name {
            "ready" => {
                let parsed = serde_json::from_str::<Value>(data).ok();
                let preview = parsed.as_ref().and_then(sanitize_fact_preview);
                let ep = parsed
                    .as_ref()
                    .and_then(|v| extract_stringish(v.get("epoch")));
                self.push_log(
                    "ingress",
                    "info",
                    None,
                    "ready",
                    match ep {
                        Some(ref e) => format!("SSE 就绪，建立事件边界（Epoch {e}）"),
                        None => "SSE 就绪，建立事件边界".to_string(),
                    },
                    preview,
                );
                self.update_snapshot(|s| {
                    s.status = "connected".to_string();
                    s.status_label = "已连接".to_string();
                    s.detail = None;
                    s.last_event_at_ms = Some(now);
                    if let Some(ref val) = parsed {
                        if let Some(ep) = extract_stringish(val.get("epoch")) {
                            s.epoch = Some(ep);
                        }
                        if let Some(sources) = val.get("sources").or_else(|| val.get("collectors")) {
                            seed_agents_from_value(sources, &mut s.agents, now);
                        }
                    }
                });
            }
            "gap" => {
                if let Some(pipe) = pipeline {
                    pipe.reset_sessions();
                }
                self.push_log(
                    "ingress",
                    "warn",
                    None,
                    "gap",
                    "服务端事件缓冲溢出（gap），已清空本地活跃会话并等待新活动".to_string(),
                    None,
                );
                if let Ok(mut tracker) = self.tracker.write() {
                    tracker.clear_sessions();
                }
                self.update_snapshot(|s| {
                    s.last_event_at_ms = Some(now);
                    for agent in s.agents.values_mut() {
                        agent.active_sessions = 0;
                        if matches!(
                            agent.live_state.as_str(),
                            "working" | "waiting_confirmation"
                        ) {
                            agent.live_state = "idle".to_string();
                        }
                    }
                });
            }
            "fact" | "message" | "" => {
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    return;
                };
                self.apply_fact(&val, now, pipeline);
            }
            _ => {
                self.update_snapshot(|s| {
                    s.last_event_at_ms = Some(now);
                });
            }
        }
    }

    fn apply_fact(
        &self,
        val: &Value,
        now: u64,
        pipeline: Option<&AgentArbitratorPipeline>,
    ) {
        let kind = val
            .get("kind")
            .or_else(|| val.get("type"))
            .or_else(|| val.get("factType"))
            .or_else(|| val.get("event"))
            .and_then(|v| v.as_str())
            .unwrap_or("fact")
            .to_string();

        let payload = val.get("payload").or_else(|| val.get("data")).unwrap_or(val);
        let preview = sanitize_fact_preview(val);

        let Some(agent_id) = extract_agent_id(val, payload) else {
            self.push_log(
                "ingress",
                "info",
                None,
                &kind,
                format!("收到未归属来源事件 {kind}"),
                preview,
            );
            self.update_snapshot(|s| {
                s.last_event_at_ms = Some(now);
                s.fact_count = s.fact_count.saturating_add(1);
            });
            return;
        };

        let session_id = extract_session_id(val, payload);
        let top_origin = val
            .get("origin")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        if let Some(pipe) = pipeline {
            pipe.ingest_fact(
                &kind,
                &agent_id,
                session_id.as_deref(),
                top_origin.as_deref(),
                payload,
            );
        }

        let active_sessions = if let Ok(mut tracker) = self.tracker.write() {
            let set = tracker.sessions.entry(agent_id.clone()).or_default();
            if let Some(ref sid) = session_id {
                let is_terminal = is_terminal_fact(&kind, payload);
                if is_terminal {
                    set.remove(sid);
                } else {
                    set.insert(sid.clone());
                }
            }
            set.len() as u32
        } else {
            0
        };

        self.update_snapshot(|s| {
            s.last_event_at_ms = Some(now);
            s.fact_count = s.fact_count.saturating_add(1);

            let entry = s
                .agents
                .entry(agent_id.clone())
                .or_insert_with(|| AgentLiveStatus {
                    agent_id: agent_id.clone(),
                    live_state: "unknown".to_string(),
                    health: "unknown".to_string(),
                    health_detail: None,
                    active_sessions: 0,
                    last_fact_kind: None,
                    last_updated_at_ms: Some(now),
                    source_origin: Some(
                        if top_origin.as_deref() == Some("external") {
                            "external".to_string()
                        } else {
                            "local".to_string()
                        },
                    ),
                    suggested_label: None,
                    discovered_states: BTreeMap::new(),
                });

            entry.last_fact_kind = Some(kind.clone());
            entry.last_updated_at_ms = Some(now);
            entry.active_sessions = active_sessions;

            if kind == "source.health" {
                let (health, detail) = parse_source_health(payload);
                entry.health = health;
                entry.health_detail = detail;
                if entry.live_state == "unknown" && entry.health == "healthy" {
                    entry.live_state = "idle".to_string();
                }
            } else {
                if entry.health == "unknown" {
                    entry.health = "healthy".to_string();
                }
                if let Some(next_state) = infer_live_state(&kind, payload) {
                    entry.live_state = next_state.to_string();
                } else if entry.live_state == "unknown" {
                    entry.live_state = "idle".to_string();
                }
            }
        });

        let (level, summary) = if kind == "source.health" {
            let (health, detail) = parse_source_health(payload);
            let lvl = match health.as_str() {
                "unavailable" => "error",
                "degraded" => "warn",
                _ => "info",
            };
            let msg = match detail {
                Some(d) => format!("来源健康度 -> {health}（{d}）"),
                None => format!("来源健康度 -> {health}"),
            };
            (lvl, msg)
        } else if let Some(next_state) = infer_live_state(&kind, payload) {
            let sess_info = if active_sessions > 0 {
                format!("（活跃会话 {active_sessions}）")
            } else {
                String::new()
            };
            (
                if next_state == "failed" { "warn" } else { "info" },
                format!("状态 -> {next_state}{sess_info}"),
            )
        } else {
            ("info", format!("收到事件 {kind}"))
        };

        self.push_log("ingress", level, Some(agent_id), &kind, summary, preview);
    }
}

/// 解析 `connection.json` 路径；支持自定义 runtimeDir 覆盖
pub fn resolve_connection_file_path(runtime_dir: Option<&str>) -> PathBuf {
    if let Some(raw) = runtime_dir.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("connection.json"))
            .unwrap_or(false)
        {
            return p;
        }
        let nested = p.join("private").join("connection.json");
        if nested.exists() {
            return nested;
        }
        let direct = p.join("connection.json");
        if direct.exists() {
            return direct;
        }
        return nested;
    }

    if let Some(base) = BaseDirs::new() {
        return base
            .config_dir()
            .join("AgentStatusRuntime")
            .join("private")
            .join("connection.json");
    }

    PathBuf::from(r"%APPDATA%\AgentStatusRuntime\private\connection.json")
}

/// 严格校验仅允许本机回环 HTTP URL（http://127.0.0.1[:port] 或 http://[::1][:port]）
pub fn validate_loopback_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| "仅允许 http:// 本机回环地址".to_string())?;
    if rest.contains('@') || rest.contains('?') || rest.contains('#') {
        return Err("发现文件中的 URL 包含不允许的凭据或查询参数".to_string());
    }
    let host_port = rest.split('/').next().unwrap_or("");
    let valid_host = if let Some(after_ipv6) = host_port.strip_prefix("[::1]") {
        after_ipv6.is_empty()
            || after_ipv6
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .is_some()
    } else if let Some(after_ipv4) = host_port.strip_prefix("127.0.0.1") {
        after_ipv4.is_empty()
            || after_ipv4
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .is_some()
    } else {
        false
    };

    if !valid_host {
        return Err("仅接受 http://127.0.0.1 或 http://[::1] 本机回环地址".to_string());
    }

    Ok(format!("http://{host_port}"))
}

fn read_connection_file(path: &Path) -> Result<ConnectionFile, (String, String)> {
    let meta = fs::metadata(path).map_err(|e| {
        (
            "config_error".to_string(),
            format!("无法读取发现文件元数据: {e}"),
        )
    })?;
    if meta.len() > MAX_CONNECTION_FILE_BYTES {
        return Err((
            "config_error".to_string(),
            format!(
                "connection.json 体积超过 16 KiB 安全上限（{} B）",
                meta.len()
            ),
        ));
    }
    let raw = fs::read_to_string(path).map_err(|e| {
        (
            "config_error".to_string(),
            format!("读取 connection.json 失败: {e}"),
        )
    })?;
    let parsed: ConnectionFile = serde_json::from_str(&raw).map_err(|e| {
        (
            "config_error".to_string(),
            format!("connection.json JSON 格式无效: {e}"),
        )
    })?;
    if parsed.token.trim().is_empty() {
        return Err((
            "config_error".to_string(),
            "connection.json 缺少有效的鉴权令牌".to_string(),
        ));
    }
    Ok(parsed)
}

/// 启动后台异步 Agent_Status_Runtime 发现与 SSE 消费循环
pub fn spawn_agent_ingress_loop(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
        let info_client = Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| Client::new());

        let sse_client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| Client::new());

        let mut backoff_secs: u64 = 2;

        loop {
            let loop_gen = state.ingress.current_wake_gen();
            let cfg = state.get_config();
            let conn_path = resolve_connection_file_path(cfg.agent_runtime.runtime_dir.as_deref());

            if !cfg.agent_runtime.enabled {
                state.ingress.set_disconnected_state(
                    "disabled",
                    "已关闭",
                    Some("Agent 联动总开关已关闭".to_string()),
                    &conn_path,
                    conn_path.exists(),
                    None,
                    None,
                );
                backoff_secs = 2;
                state
                    .ingress
                    .sleep_or_wake(Duration::from_secs(2), loop_gen)
                    .await;
                continue;
            }

            if !conn_path.exists() {
                state.ingress.set_disconnected_state(
                    "not_installed",
                    "未检测到服务",
                    Some("未找到 Agent_Status_Runtime 的 connection.json，请确认服务已安装并启动".to_string()),
                    &conn_path,
                    false,
                    None,
                    None,
                );
                backoff_secs = 2;
                state
                    .ingress
                    .sleep_or_wake(Duration::from_secs(3), loop_gen)
                    .await;
                continue;
            }

            let conn_file = match read_connection_file(&conn_path) {
                Ok(c) => c,
                Err((code, msg)) => {
                    state.ingress.set_disconnected_state(
                        &code,
                        "配置异常",
                        Some(msg),
                        &conn_path,
                        true,
                        None,
                        None,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
            };

            let base_url = match validate_loopback_url(&conn_file.url) {
                Ok(u) => u,
                Err(msg) => {
                    state.ingress.set_disconnected_state(
                        "config_error",
                        "地址校验失败",
                        Some(msg),
                        &conn_path,
                        true,
                        None,
                        conn_file.pid,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
            };

            let fallback_epoch = extract_stringish(conn_file.epoch.as_ref());

            state.ingress.update_snapshot(|s| {
                s.status = "connecting".to_string();
                s.status_label = "正在连接…".to_string();
                s.detail = None;
                s.connection_file_path = conn_path.to_string_lossy().to_string();
                s.connection_file_exists = true;
                s.endpoint_url = Some(base_url.clone());
                s.runtime_pid = conn_file.pid;
            });

            // 1. 校验 GET /v3/info
            let info_url = format!("{base_url}/v3/info");
            let info_res = info_client
                .get(&info_url)
                .bearer_auth(&conn_file.token)
                .send()
                .await;

            let info_resp = match info_res {
                Ok(r) => r,
                Err(e) => {
                    let msg = if e.is_connect() || e.is_timeout() {
                        "发现 connection.json 但服务端口无响应，Agent_Status_Runtime 可能未启动或已退出"
                            .to_string()
                    } else {
                        format!("连接 /v3/info 失败: {e}")
                    };
                    state.ingress.set_disconnected_state(
                        "service_offline",
                        "服务未运行",
                        Some(msg),
                        &conn_path,
                        true,
                        Some(base_url),
                        conn_file.pid,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
            };

            let status_code = info_resp.status();
            if status_code.as_u16() == 401 || status_code.as_u16() == 403 {
                state.ingress.set_disconnected_state(
                    "auth_error",
                    "鉴权失败",
                    Some("访问令牌已被服务拒绝（HTTP 401/403），可能服务已重启，请尝试重新检测".to_string()),
                    &conn_path,
                    true,
                    Some(base_url),
                    conn_file.pid,
                );
                if state
                    .ingress
                    .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                    .await
                {
                    backoff_secs = 2;
                } else {
                    backoff_secs = (backoff_secs * 2).min(10);
                }
                continue;
            }
            if !status_code.is_success() {
                state.ingress.set_disconnected_state(
                    "error",
                    "连接异常",
                    Some(format!("GET /v3/info 返回异常状态码 HTTP {}", status_code.as_u16())),
                    &conn_path,
                    true,
                    Some(base_url),
                    conn_file.pid,
                );
                if state
                    .ingress
                    .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                    .await
                {
                    backoff_secs = 2;
                } else {
                    backoff_secs = (backoff_secs * 2).min(10);
                }
                continue;
            }

            let info_json = match info_resp.json::<Value>().await {
                Ok(v) => v,
                Err(e) => {
                    state.ingress.set_disconnected_state(
                        "error",
                        "连接异常",
                        Some(format!("解析 /v3/info 响应失败: {e}")),
                        &conn_path,
                        true,
                        Some(base_url),
                        conn_file.pid,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
            };

            if let Err(mismatch_msg) = state.ingress.apply_info_metadata(&info_json, fallback_epoch) {
                state.ingress.set_disconnected_state(
                    "schema_mismatch",
                    "协议不兼容",
                    Some(mismatch_msg),
                    &conn_path,
                    true,
                    Some(base_url),
                    conn_file.pid,
                );
                state
                    .ingress
                    .sleep_or_wake(Duration::from_secs(5), loop_gen)
                    .await;
                continue;
            }

            // 1.5 动态拉取 GET /v3/capabilities（宣告当前 Runtime 支持的本地文件监测来源）
            let caps_url = format!("{base_url}/v3/capabilities");
            if let Ok(caps_resp) = info_client
                .get(&caps_url)
                .bearer_auth(&conn_file.token)
                .send()
                .await
            {
                if caps_resp.status().is_success() {
                    if let Ok(caps) = caps_resp.json::<Vec<RuntimeCapabilityItem>>().await {
                        state.ingress.update_snapshot(|s| {
                            s.capabilities = caps;
                        });
                    }
                }
            }

            // 2. 建立 GET /v3/events SSE 长连接
            let events_url = format!("{base_url}/v3/events");
            let events_res = sse_client
                .get(&events_url)
                .bearer_auth(&conn_file.token)
                .header("Accept", "text/event-stream")
                .send()
                .await;

            let mut resp = match events_res {
                Ok(r) if r.status().is_success() => r,
                Ok(r) if r.status().as_u16() == 401 || r.status().as_u16() == 403 => {
                    state.ingress.set_disconnected_state(
                        "auth_error",
                        "鉴权失败",
                        Some("SSE 订阅鉴权失败（HTTP 401/403），正在准备重连".to_string()),
                        &conn_path,
                        true,
                        Some(base_url),
                        conn_file.pid,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
                Ok(r) => {
                    state.ingress.set_disconnected_state(
                        "error",
                        "连接异常",
                        Some(format!("GET /v3/events 返回 HTTP {}", r.status().as_u16())),
                        &conn_path,
                        true,
                        Some(base_url),
                        conn_file.pid,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
                Err(e) => {
                    state.ingress.set_disconnected_state(
                        "service_offline",
                        "服务未运行",
                        Some(format!("建立 SSE 长连接失败: {e}")),
                        &conn_path,
                        true,
                        Some(base_url),
                        conn_file.pid,
                    );
                    if state
                        .ingress
                        .sleep_or_wake(Duration::from_secs(backoff_secs), loop_gen)
                        .await
                    {
                        backoff_secs = 2;
                    } else {
                        backoff_secs = (backoff_secs * 2).min(10);
                    }
                    continue;
                }
            };

            info!("已建立 Agent_Status_Runtime SSE 连接: {}", base_url);
            backoff_secs = 2;
            if let Some(pid) = conn_file.pid {
                let ingress_ref = Arc::clone(&state.ingress);
                tokio::task::spawn_blocking(move || {
                    ingress_ref.cache_launch_spec_from_pid(pid);
                });
            }
            state.ingress.push_system_log_dedup(
                "info",
                "connected",
                format!("已连接 Agent_Status_Runtime（{base_url}）"),
            );
            state.ingress.update_snapshot(|s| {
                s.status = "connected".to_string();
                s.status_label = "已连接".to_string();
                s.detail = None;
                s.last_event_at_ms = Some(now_ms());
            });

            let mut line_buf = String::new();
            let mut cur_event = String::new();
            let mut cur_data = String::new();
            let mut disconnect_reason: Option<String> = None;
            let mut last_activity = Instant::now();

            loop {
                if state.ingress.current_wake_gen() != loop_gen {
                    break;
                }
                match tokio::time::timeout(Duration::from_millis(350), resp.chunk()).await {
                    Ok(Ok(Some(bytes))) => {
                        last_activity = Instant::now();
                        let text = String::from_utf8_lossy(&bytes);
                        line_buf.push_str(&text);
                        while let Some(idx) = line_buf.find('\n') {
                            let raw_line = line_buf[..idx].trim_end_matches('\r').to_string();
                            line_buf.drain(..=idx);
                            process_sse_line(
                                &raw_line,
                                &mut cur_event,
                                &mut cur_data,
                                &state.ingress,
                                Some(&state.pipeline),
                            );
                        }
                    }
                    Ok(Ok(None)) => {
                        disconnect_reason =
                            Some("SSE 事件流已由服务端关闭，正在自动重连".to_string());
                        break;
                    }
                    Ok(Err(e)) => {
                        disconnect_reason = Some(format!("SSE 读取中断: {e}"));
                        break;
                    }
                    Err(_) => {
                        if last_activity.elapsed() >= SSE_HEARTBEAT_TIMEOUT {
                            disconnect_reason =
                                Some("超过 45 秒未收到心跳或事件，正在重新连接".to_string());
                            break;
                        }
                    }
                }
            }

            if let Some(reason) = disconnect_reason {
                warn!("Agent_Status_Runtime SSE 断开: {}", reason);
                state.pipeline.reset_sessions();
                state.ingress.set_disconnected_state(
                    "service_offline",
                    "连接已断开",
                    Some(reason),
                    &conn_path,
                    conn_path.exists(),
                    Some(base_url),
                    conn_file.pid,
                );
                state
                    .ingress
                    .sleep_or_wake(Duration::from_secs(2), loop_gen)
                    .await;
            }
        }
    });
}

fn process_sse_line(
    line: &str,
    cur_event: &mut String,
    cur_data: &mut String,
    manager: &AgentIngressManager,
    pipeline: Option<&AgentArbitratorPipeline>,
) {
    if line.is_empty() {
        if !cur_event.is_empty() || !cur_data.is_empty() {
            let ev = if cur_event.is_empty() {
                "message".to_string()
            } else {
                std::mem::take(cur_event)
            };
            let data = std::mem::take(cur_data);
            manager.handle_sse_event(&ev, &data, pipeline);
        }
        return;
    }
    if line.starts_with(':') {
        // 心跳注释帧
        manager.update_snapshot(|s| {
            s.last_event_at_ms = Some(now_ms());
        });
        return;
    }
    if let Some(rest) = line.strip_prefix("event:") {
        *cur_event = rest.trim().to_string();
    } else if let Some(rest) = line.strip_prefix("data:") {
        let piece = rest.strip_prefix(' ').unwrap_or(rest);
        if !cur_data.is_empty() {
            cur_data.push('\n');
        }
        cur_data.push_str(piece);
    }
}

fn extract_stringish(val: Option<&Value>) -> Option<String> {
    match val? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn extract_agent_id(root: &Value, payload: &Value) -> Option<String> {
    let candidates = [
        root.get("agent"),
        root.get("sourceId"),
        root.get("source_id"),
        root.get("source"),
        root.get("provider"),
        payload.get("agent"),
        payload.get("sourceId"),
        payload.get("source_id"),
        payload.get("source"),
        payload.get("provider"),
        payload.get("session").and_then(|s| s.get("agent")),
        payload.get("session").and_then(|s| s.get("sourceId")),
    ];
    for cand in candidates.into_iter().flatten() {
        if let Some(s) = cand.as_str() {
            let cleaned = s.trim().to_lowercase();
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

fn extract_session_id(root: &Value, payload: &Value) -> Option<String> {
    let candidates = [
        root.get("sessionId"),
        root.get("session_id"),
        payload.get("sessionId"),
        payload.get("session_id"),
        payload.get("session").and_then(|s| s.get("id")),
    ];
    for cand in candidates.into_iter().flatten() {
        if let Some(s) = extract_stringish(Some(cand)) {
            return Some(s);
        }
    }
    None
}

fn is_terminal_fact(kind: &str, payload: &Value) -> bool {
    if let Some(st) = infer_live_state(kind, payload) {
        return matches!(st, "completed" | "failed" | "interrupted" | "idle");
    }
    false
}

fn normalize_state_str(raw: &str) -> Option<&'static str> {
    match raw.trim().to_lowercase().as_str() {
        "working" | "tool_activity" | "running" | "busy" | "thinking" | "streaming"
        | "executing" | "started" | "in_progress" => Some("working"),
        "waiting_confirmation" | "waiting_approval" | "needs_approval" | "approval"
        | "awaiting_approval" | "confirm" | "confirmation" => Some("waiting_confirmation"),
        "completed" | "complete" | "done" | "finished" | "success" | "succeeded" => {
            Some("completed")
        }
        "failed" | "fail" | "error" | "errored" | "crashed" => Some("failed"),
        "interrupted" | "cancelled" | "canceled" | "aborted" | "stopped" => Some("interrupted"),
        "idle" | "waiting" | "standby" | "ready" => Some("idle"),
        _ => None,
    }
}

fn infer_live_state(kind: &str, payload: &Value) -> Option<&'static str> {
    // 单次工具调用结束不代表整个 Agent 回合完成，统一保持 working
    if kind == "tool.observed" || kind == "input.observed" {
        return Some("working");
    }
    if kind == "approval.observed" {
        return if payload
            .get("resolved")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            Some("working")
        } else {
            Some("waiting_confirmation")
        };
    }
    if kind == "message.observed" {
        let is_final = payload
            .get("final")
            .or_else(|| payload.get("isFinal"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if is_final {
            return Some("completed");
        }
        if let Some(outcome) = payload.get("outcome").and_then(|v| v.as_str()) {
            if let Some(st) = normalize_state_str(outcome) {
                if matches!(st, "completed" | "failed" | "interrupted") {
                    return Some(st);
                }
            }
        }
        if let Some(reason) = payload
            .get("stopReason")
            .or_else(|| payload.get("stop_reason"))
            .or_else(|| payload.get("finishReason"))
            .or_else(|| payload.get("finish_reason"))
            .and_then(|v| v.as_str())
        {
            match reason.trim().to_lowercase().as_str() {
                "stop" | "end_turn" | "completed" | "done" | "length" => return Some("completed"),
                "aborted" | "cancelled" | "canceled" | "interrupted" => return Some("interrupted"),
                "error" | "failed" => return Some("failed"),
                _ => {}
            }
        }
        return Some("working");
    }

    // lifecycle.observed / state.reported 等检查显式 state / status / phase
    for key in ["state", "status", "phase", "lifecycle", "outcome"] {
        if let Some(raw) = payload.get(key).and_then(|v| v.as_str()) {
            if let Some(norm) = normalize_state_str(raw) {
                return Some(norm);
            }
        }
    }

    match kind {
        "session.observed" => Some("idle"),
        _ => None,
    }
}

fn parse_source_health(payload: &Value) -> (String, Option<String>) {
    let detail = payload
        .get("detail")
        .or_else(|| payload.get("reason"))
        .or_else(|| payload.get("message"))
        .or_else(|| payload.get("error"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(ok) = payload
        .get("healthy")
        .or_else(|| payload.get("ok"))
        .or_else(|| payload.get("available"))
        .and_then(|v| v.as_bool())
    {
        return (
            if ok {
                "healthy".to_string()
            } else {
                "unavailable".to_string()
            },
            detail,
        );
    }

    if let Some(status) = payload
        .get("status")
        .or_else(|| payload.get("health"))
        .or_else(|| payload.get("state"))
        .and_then(|v| v.as_str())
    {
        let norm = match status.trim().to_lowercase().as_str() {
            "healthy" | "ok" | "ready" | "active" | "watching" | "online" => "healthy",
            "degraded" | "warn" | "warning" | "stale" => "degraded",
            "unavailable" | "error" | "failed" | "offline" | "disabled" => "unavailable",
            _ => "unknown",
        };
        return (norm.to_string(), detail);
    }

    ("unknown".to_string(), detail)
}

fn seed_agents_from_value(sources: &Value, agents: &mut BTreeMap<String, AgentLiveStatus>, now: u64) {
    match sources {
        Value::Array(items) => {
            for item in items {
                if let Some(id) = item
                    .as_str()
                    .map(|s| s.trim().to_lowercase())
                    .or_else(|| extract_agent_id(item, item))
                {
                    if id.is_empty() {
                        continue;
                    }
                    let (health, detail) = if item.is_object() {
                        parse_source_health(item)
                    } else {
                        ("healthy".to_string(), None)
                    };
                    agents
                        .entry(id.clone())
                        .and_modify(|e| {
                            if health != "unknown" {
                                e.health = health.clone();
                            }
                            if detail.is_some() {
                                e.health_detail = detail.clone();
                            }
                            e.last_updated_at_ms = Some(now);
                        })
                        .or_insert_with(|| AgentLiveStatus {
                            agent_id: id,
                            live_state: if health == "healthy" {
                                "idle".to_string()
                            } else {
                                "unknown".to_string()
                            },
                            health,
                            health_detail: detail,
                            active_sessions: 0,
                            last_fact_kind: None,
                            last_updated_at_ms: Some(now),
                            source_origin: Some("local".to_string()),
                            suggested_label: None,
                            discovered_states: BTreeMap::new(),
                        });
                }
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                let id = k.trim().to_lowercase();
                if id.is_empty() {
                    continue;
                }
                let (health, detail) = parse_source_health(v);
                agents
                    .entry(id.clone())
                    .and_modify(|e| {
                        if health != "unknown" {
                            e.health = health.clone();
                        }
                        if detail.is_some() {
                            e.health_detail = detail.clone();
                        }
                        e.last_updated_at_ms = Some(now);
                    })
                    .or_insert_with(|| AgentLiveStatus {
                        agent_id: id,
                        live_state: if health == "healthy" {
                            "idle".to_string()
                        } else {
                            "unknown".to_string()
                        },
                        health,
                        health_detail: detail,
                        active_sessions: 0,
                        last_fact_kind: None,
                        last_updated_at_ms: Some(now),
                        source_origin: Some("local".to_string()),
                        suggested_label: None,
                        discovered_states: BTreeMap::new(),
                    });
            }
        }
        _ => {}
    }
}

/// 仅提取白名单安全元数据字段用于状态日志展示，严禁透出 prompt / 路径 / 工具入参 / token 等敏感内容
fn sanitize_fact_preview(val: &Value) -> Option<String> {
    const SAFE_KEYS: &[&str] = &[
        "kind",
        "type",
        "factType",
        "event",
        "agent",
        "sourceId",
        "source_id",
        "source",
        "provider",
        "sessionId",
        "session_id",
        "turnId",
        "state",
        "status",
        "phase",
        "lifecycle",
        "outcome",
        "health",
        "healthy",
        "ok",
        "available",
        "mode",
        "channel",
        "resolved",
        "final",
        "isFinal",
        "stopReason",
        "stop_reason",
        "finishReason",
        "finish_reason",
        "has_tools",
        "hasTools",
        "epoch",
        "schema",
        "version",
        "seq",
        "role",
        "reason",
    ];

    fn collect_safe(src: &Value, dst: &mut Map<String, Value>, depth: u8) {
        let Some(obj) = src.as_object() else {
            return;
        };
        for (k, v) in obj {
            if SAFE_KEYS.contains(&k.as_str()) {
                match v {
                    Value::String(s) => {
                        let trimmed: String = s.chars().take(64).collect();
                        dst.entry(k.clone()).or_insert(Value::String(trimmed));
                    }
                    Value::Number(_) | Value::Bool(_) => {
                        dst.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    _ => {}
                }
            } else if depth == 0 && matches!(k.as_str(), "payload" | "data" | "session") {
                collect_safe(v, dst, 1);
            }
        }
    }

    let mut out = Map::new();
    collect_safe(val, &mut out, 0);
    if out.is_empty() {
        return None;
    }
    let text = serde_json::to_string(&Value::Object(out)).ok()?;
    if text.chars().count() > 240 {
        let truncated: String = text.chars().take(237).collect();
        Some(format!("{truncated}..."))
    } else {
        Some(text)
    }
}

fn parse_windows_args_after_exe(command_line: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = command_line.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    if tokens.len() <= 1 {
        Vec::new()
    } else {
        tokens.into_iter().skip(1).collect()
    }
}

#[cfg(target_os = "windows")]
fn inspect_runtime_process(pid: u32) -> Option<RuntimeLaunchSpec> {
    let script = format!(
        "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' -ErrorAction SilentlyContinue; if ($p) {{ $p | Select-Object ExecutablePath, CommandLine | ConvertTo-Json -Compress }}"
    );
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return None;
    }
    let val: Value = serde_json::from_str(&text).ok()?;
    let exe_path = val
        .get("ExecutablePath")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let cmd_line = val
        .get("CommandLine")
        .and_then(|v| v.as_str())
        .unwrap_or(&exe_path);

    // 安全校验：确认进程确实属于 Agent_Status_Runtime，防止 PID 复用误杀无关进程
    let lower_combined = format!("{} {}", exe_path.to_lowercase(), cmd_line.to_lowercase());
    let looks_like_runtime = lower_combined.contains("agent-statusd")
        || lower_combined.contains("agentstatusruntime")
        || lower_combined.contains("agent_status_runtime")
        || lower_combined.contains("agent-status-runtime")
        || (lower_combined.contains("agent") && lower_combined.contains("runtime"));
    if !looks_like_runtime {
        return None;
    }

    let args = parse_windows_args_after_exe(cmd_line);
    Some(RuntimeLaunchSpec { exe_path, args })
}

#[cfg(not(target_os = "windows"))]
fn inspect_runtime_process(_pid: u32) -> Option<RuntimeLaunchSpec> {
    None
}

#[cfg(target_os = "windows")]
fn terminate_process_by_pid(pid: u32) -> Result<(), String> {
    let status = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("执行 taskkill 失败: {e}"))?;
    if !status.success() {
        return Err(format!("结束进程 PID={pid} 失败（可能已退出或权限不足）"));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn terminate_process_by_pid(_pid: u32) -> Result<(), String> {
    Err("当前平台暂不支持进程控制".to_string())
}

/// 定位 Windows 默认安装的 Agent_Status_Runtime 核心程序：
/// `%LOCALAPPDATA%\Programs\AgentStatusRuntime\agent-statusd.exe`
#[cfg(target_os = "windows")]
pub fn default_installed_runtime_exe() -> Option<PathBuf> {
    let local_app = std::env::var("LOCALAPPDATA").ok()?;
    let candidate = PathBuf::from(local_app)
        .join("Programs")
        .join("AgentStatusRuntime")
        .join("agent-statusd.exe");
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

#[cfg(not(target_os = "windows"))]
pub fn default_installed_runtime_exe() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "windows")]
fn run_runtime_maintenance_cmd(exe: &Path, subcmd: &str) -> Result<(), String> {
    let output = Command::new(exe)
        .arg(subcmd)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("执行 agent-statusd.exe {subcmd} 失败: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("退出码 {:?}", output.status.code())
        };
        return Err(format!("agent-statusd.exe {subcmd} 失败: {detail}"));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn run_runtime_maintenance_cmd(_exe: &Path, _subcmd: &str) -> Result<(), String> {
    Err("当前平台暂不支持服务维护命令".to_string())
}

#[cfg(target_os = "windows")]
fn discover_installed_runtime_exe() -> Option<RuntimeLaunchSpec> {
    if let Some(exe) = default_installed_runtime_exe() {
        return Some(RuntimeLaunchSpec {
            exe_path: exe.to_string_lossy().to_string(),
            args: vec!["start".to_string()],
        });
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(&local_app);
        candidates.push(base.join("AgentStatusRuntime").join("agent-statusd.exe"));
        candidates.push(base.join("AgentStatusRuntime").join("AgentStatusRuntime.exe"));
        candidates.push(base.join("AgentStatusRuntime").join("agent-status-runtime.exe"));
        candidates.push(
            base.join("Programs")
                .join("AgentStatusRuntime")
                .join("AgentStatusRuntime.exe"),
        );
    }
    if let Ok(prog) = std::env::var("PROGRAMFILES") {
        let base = PathBuf::from(&prog);
        candidates.push(base.join("AgentStatusRuntime").join("AgentStatusRuntime.exe"));
        candidates.push(base.join("AgentStatusRuntime").join("agent-status-runtime.exe"));
    }
    if let Ok(roaming) = std::env::var("APPDATA") {
        let base = PathBuf::from(&roaming);
        candidates.push(base.join("AgentStatusRuntime").join("AgentStatusRuntime.exe"));
    }

    for path in candidates {
        if path.is_file() {
            return Some(RuntimeLaunchSpec {
                exe_path: path.to_string_lossy().to_string(),
                args: Vec::new(),
            });
        }
    }

    for bin_name in ["AgentStatusRuntime.exe", "agent-status-runtime.exe"] {
        if let Ok(out) = Command::new("where")
            .arg(bin_name)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if out.status.success() {
                if let Some(first_line) = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                {
                    return Some(RuntimeLaunchSpec {
                        exe_path: first_line.to_string(),
                        args: Vec::new(),
                    });
                }
            }
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn discover_installed_runtime_exe() -> Option<RuntimeLaunchSpec> {
    None
}

#[cfg(target_os = "windows")]
fn spawn_runtime_detached(spec: &RuntimeLaunchSpec) -> Result<(), String> {
    let mut cmd = Command::new(&spec.exe_path);
    if !spec.args.is_empty() {
        cmd.args(&spec.args);
    }
    if let Some(parent) = Path::new(&spec.exe_path).parent() {
        cmd.current_dir(parent);
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("启动 Agent_Status_Runtime 失败: {e}"))
}

#[cfg(not(target_os = "windows"))]
fn spawn_runtime_detached(_spec: &RuntimeLaunchSpec) -> Result<(), String> {
    Err("当前平台暂不支持进程启动".to_string())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_url_validation_accepts_only_local_http() {
        assert_eq!(
            validate_loopback_url("http://127.0.0.1:43123/").unwrap(),
            "http://127.0.0.1:43123"
        );
        assert_eq!(
            validate_loopback_url("http://[::1]:43123").unwrap(),
            "http://[::1]:43123"
        );
        assert!(validate_loopback_url("https://127.0.0.1:43123").is_err());
        assert!(validate_loopback_url("http://192.168.1.10:43123").is_err());
        assert!(validate_loopback_url("http://example.com").is_err());
        assert!(validate_loopback_url("http://user:pass@127.0.0.1:43123").is_err());
    }

    #[test]
    fn sse_fact_updates_agent_live_status() {
        let mgr = AgentIngressManager::new();
        mgr.handle_sse_event("ready", r#"{"epoch":"ep-42"}"#, None);
        mgr.handle_sse_event(
            "fact",
            r#"{"kind":"tool.observed","agent":"Codex","sessionId":"s1"}"#,
            None,
        );
        let snap = mgr.snapshot();
        assert_eq!(snap.status, "connected");
        assert_eq!(snap.epoch.as_deref(), Some("ep-42"));
        let codex = snap.agents.get("codex").expect("codex should be tracked");
        assert_eq!(codex.live_state, "working");
        assert_eq!(codex.active_sessions, 1);

        mgr.handle_sse_event(
            "fact",
            r#"{"kind":"approval.observed","agent":"codex","sessionId":"s1"}"#,
            None,
        );
        let snap2 = mgr.snapshot();
        assert_eq!(
            snap2.agents.get("codex").unwrap().live_state,
            "waiting_confirmation"
        );

        mgr.handle_sse_event(
            "fact",
            r#"{"kind":"lifecycle.observed","agent":"codex","sessionId":"s1","payload":{"state":"completed"}}"#,
            None,
        );
        let snap3 = mgr.snapshot();
        let codex3 = snap3.agents.get("codex").unwrap();
        assert_eq!(codex3.live_state, "completed");
        assert_eq!(codex3.active_sessions, 0);
        assert!(snap3.recent_logs.len() >= 4);
    }

    #[test]
    fn sanitize_fact_preview_strips_sensitive_fields() {
        let raw: Value = serde_json::from_str(
            r#"{"kind":"tool.observed","agent":"codex","sessionId":"s9","payload":{"state":"working","prompt":"secret prompt","cwd":"C:\\secret","args":{"cmd":"rm -rf"}}}"#,
        )
        .unwrap();
        let preview = sanitize_fact_preview(&raw).expect("should keep safe metadata");
        assert!(preview.contains("tool.observed"));
        assert!(preview.contains("codex"));
        assert!(preview.contains("working"));
        assert!(!preview.contains("secret prompt"));
        assert!(!preview.contains("rm -rf"));
    }

    #[test]
    fn external_register_and_passive_report_discovery_work_together() {
        let mgr = AgentIngressManager::new();
        let count = mgr.record_external_register(
            "dsh-plugin",
            Some("DSH"),
            vec![
                DiscoveredAgentState {
                    key: "working".to_string(), // 基础态应被忽略
                    label: Some("工作中".to_string()),
                    behavior: "active".to_string(),
                    bar_color: None,
                    max_display_seconds: None,
                    stale_timeout_seconds: None,
                    origin: "register".to_string(),
                    last_seen_at_ms: 0,
                },
                DiscoveredAgentState {
                    key: "asking".to_string(),
                    label: Some("等待回复".to_string()),
                    behavior: "attention".to_string(),
                    bar_color: Some("#EC4899".to_string()),
                    max_display_seconds: None,
                    stale_timeout_seconds: None,
                    origin: "register".to_string(),
                    last_seen_at_ms: 0,
                },
            ],
            Some("0.3.0"),
        );
        assert_eq!(count, 1);

        // 上报相同 key 时不应覆盖 register 提供的完整元数据，上报新 key 应被动发现
        mgr.record_external_report(
            "dsh-plugin",
            "waiting_confirmation",
            true,
            1,
            "http:tool/ask_user",
            "fallback".to_string(),
            None,
            Some("DSH"),
            Some(DiscoveredAgentState {
                key: "asking".to_string(),
                label: None,
                behavior: "active".to_string(),
                bar_color: None,
                max_display_seconds: None,
                stale_timeout_seconds: None,
                origin: "report".to_string(),
                last_seen_at_ms: 0,
            }),
        );
        mgr.record_external_report(
            "dsh-plugin",
            "working",
            true,
            1,
            "http:tool/call",
            "fallback".to_string(),
            None,
            Some("DSH"),
            Some(DiscoveredAgentState {
                key: "tool_running".to_string(),
                label: Some("执行工具".to_string()),
                behavior: "active".to_string(),
                bar_color: Some("#6366F1".to_string()),
                max_display_seconds: None,
                stale_timeout_seconds: None,
                origin: "report".to_string(),
                last_seen_at_ms: 0,
            }),
        );

        let snap = mgr.snapshot();
        let dsh = snap.agents.get("dsh-plugin").expect("dsh-plugin should exist");
        assert_eq!(dsh.suggested_label.as_deref(), Some("DSH"));
        let asking = dsh.discovered_states.get("asking").expect("asking discovered");
        assert_eq!(asking.origin, "register");
        assert_eq!(asking.behavior, "attention");
        assert_eq!(asking.bar_color.as_deref(), Some("#EC4899"));
        let tool = dsh
            .discovered_states
            .get("tool_running")
            .expect("tool_running discovered");
        assert_eq!(tool.origin, "report");
        assert_eq!(tool.label.as_deref(), Some("执行工具"));
    }
}
