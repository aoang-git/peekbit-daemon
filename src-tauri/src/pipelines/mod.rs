//! 多会话状态机、多 Agent 动态优先级仲裁与 0x60 STATUS_SET v2 设备推送管线
//!
//! 设计要点：
//! 1. 按 (agent_id, session_id) 独立维护回合状态与连续计时；单次 tool.observed 结束保持 working，不误判为回合完成。
//! 2. 5 级动态优先级：P0 waiting_confirmation > P1 突发 failed > P2 突发 completed/interrupted > P3 working > P4 空闲回时钟。
//! 3. 同级多并行采用防抖驻留 + 慢速轮播（waiting_confirmation 6s / working 10s），多任务并行时在来源名后自动追加 " [N]"（严守 1..16 B ASCII 上限）。
//! 4. 长稳防僵尸：working 静默 5 分钟自动退场，waiting_confirmation 静默 30 分钟自动退场。

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::alerts::{AlertsEngine, BuzzerTriggerResult};
use crate::config::{AgentProfileConfig, AgentSourceType, AgentStateBehavior, DaemonConfig};
use crate::device::{ConnectedDeviceSnapshot, DeviceManager, HardwareFaceResources};
use crate::ingress::AgentIngressManager;
use crate::protocol::ufw1::{
    hex_to_rgb565, normalize_face_wire_id, StatusChipSpec, StatusSetV2Params,
    FEATURE_BOTTOM_CANVAS, FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM,
};

const WORKING_STALE_TIMEOUT: Duration = Duration::from_secs(300);
const APPROVAL_STALE_TIMEOUT: Duration = Duration::from_secs(1800);
const ASSISTANT_SILENCE_COMPLETE_DELAY: Duration = Duration::from_secs(3);
/// 同会话同级 active 子状态切换的最小驻留防抖（不拦截 attention/终态零延迟抢占）
const ACTIVE_SUBSTATE_MIN_DWELL: Duration = Duration::from_millis(1000);

pub const STANDARD_STATE_KEYS: [&str; 5] = [
    "working",
    "waiting_confirmation",
    "completed",
    "failed",
    "interrupted",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateBehavior {
    Active,
    Attention,
    Terminal,
    TerminalError,
    Idle,
}

impl From<AgentStateBehavior> for StateBehavior {
    fn from(value: AgentStateBehavior) -> Self {
        match value {
            AgentStateBehavior::Active => Self::Active,
            AgentStateBehavior::Attention => Self::Attention,
            AgentStateBehavior::Terminal => Self::Terminal,
            AgentStateBehavior::TerminalError => Self::TerminalError,
        }
    }
}

impl StateBehavior {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Attention => "attention",
            Self::Terminal => "terminal",
            Self::TerminalError => "terminal_error",
            Self::Idle => "idle",
        }
    }

    fn priority_tier(self) -> u8 {
        match self {
            Self::Attention => 4,
            Self::TerminalError => 3,
            Self::Terminal => 2,
            Self::Active => 1,
            Self::Idle => 0,
        }
    }

    fn is_active_parallel(self) -> bool {
        matches!(self, Self::Active | Self::Attention)
    }

    fn is_terminal(self) -> bool {
        matches!(self, Self::Terminal | Self::TerminalError)
    }

    fn default_max_display_sec(self) -> u32 {
        match self {
            Self::Terminal => 10,
            Self::TerminalError => 15,
            _ => 0,
        }
    }

    fn default_stale_timeout_sec(self) -> u32 {
        match self {
            Self::Active => WORKING_STALE_TIMEOUT.as_secs() as u32,
            Self::Attention => APPROVAL_STALE_TIMEOUT.as_secs() as u32,
            _ => 0,
        }
    }

    fn default_bar_hex(self, state_key: &str) -> &'static str {
        match state_key {
            "working" => "#38BDF8",
            "waiting_confirmation" => "#F5A524",
            "completed" => "#2FBF71",
            "failed" => "#EF4444",
            "interrupted" => "#A855F7",
            _ => match self {
                Self::Active => "#38BDF8",
                Self::Attention => "#F5A524",
                Self::Terminal => "#2FBF71",
                Self::TerminalError => "#EF4444",
                Self::Idle => "#38BDF8",
            },
        }
    }

    /// 固件 0x60 STATUS_SET v2 状态枚举映射（用于 AUTO 表情与老固件兜底）
    pub fn to_firmware_state_id(self, state_key: &str) -> u8 {
        match state_key {
            "working" => 1,
            "waiting_confirmation" => 2,
            "completed" => 3,
            "failed" => 4,
            "interrupted" => 5,
            "idle" => 9,
            _ => match self {
                Self::Active => 1,
                Self::Attention => 2,
                Self::Terminal => 3,
                Self::TerminalError => 4,
                Self::Idle => 9,
            },
        }
    }
}

pub fn default_behavior_for_key(state_key: &str) -> StateBehavior {
    match state_key {
        "working" => StateBehavior::Active,
        "waiting_confirmation" => StateBehavior::Attention,
        "completed" | "interrupted" => StateBehavior::Terminal,
        "failed" => StateBehavior::TerminalError,
        "idle" => StateBehavior::Idle,
        _ => StateBehavior::Active,
    }
}

pub fn default_zh_label_for_key(state_key: &str) -> String {
    match state_key {
        "working" => "工作中".to_string(),
        "waiting_confirmation" => "等待确认".to_string(),
        "completed" => "已完成".to_string(),
        "failed" => "执行失败".to_string(),
        "interrupted" => "已中断".to_string(),
        "idle" => "空闲".to_string(),
        other => other.to_string(),
    }
}

pub fn resolve_state_label(
    profile: Option<&AgentProfileConfig>,
    state_key: &str,
    temp_title: Option<&str>,
) -> String {
    if let Some(t) = temp_title.map(str::trim).filter(|s| !s.is_empty()) {
        return t.to_string();
    }
    if let Some(p) = profile {
        if let Some(rule) = p.states.get(state_key) {
            if let Some(custom) = rule.custom_title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                return custom.to_string();
            }
        }
    }
    default_zh_label_for_key(state_key)
}

#[derive(Debug, Clone)]
pub struct ExternalReportRequest {
    pub agent: String,
    pub state: String,
    pub session_id: Option<String>,
    pub step: Option<bool>,
    pub title: Option<String>,
    pub event: Option<String>,
    pub label: Option<String>,
    pub fallback: Option<String>,
    pub behavior: Option<String>,
    pub state_label: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalReportOutcome {
    pub accepted: bool,
    pub agent: String,
    pub session_id: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_state: Option<String>,
    #[serde(default)]
    pub fallback_used: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behavior: Option<String>,
    pub active_sessions: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_states: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone)]
struct SessionRecord {
    turn_id: u64,
    agent_id: String,
    session_id: String,
    source_channel: Option<String>,
    state_key: String,
    behavior: StateBehavior,
    temp_title_override: Option<String>,
    turn_started_at: Instant,
    state_entered_at: Instant,
    last_activity_at: Instant,
    frozen_elapsed_sec: Option<u32>,
    /// 本轮累计动作步数
    action_steps: u32,
    /// 当前会话在途工具调用计数（requested +1 / finished -1）
    in_flight_tools: u32,
    /// 若最近一条事件是无在途工具的 assistant 回复，则记录时间以支持文件消息静默推断完成
    pending_assistant_silence_at: Option<Instant>,
}

impl SessionRecord {
    fn elapsed_sec(&self, now: Instant) -> u32 {
        if let Some(frozen) = self.frozen_elapsed_sec {
            return frozen;
        }
        now.saturating_duration_since(self.turn_started_at)
            .as_secs()
            .min(u32::MAX as u64) as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveDisplayKey {
    agent_id: String,
    session_id: String,
    state_key: String,
    base_label: String,
    formatted_label: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompletedTurnRecord {
    turn_id: u64,
    agent_id: String,
    state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state_label: Option<String>,
    action_steps: u32,
    elapsed_sec: u32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedWorkspaceHistory {
    next_turn_id: u64,
    completed_turns: Vec<CompletedTurnRecord>,
}

const MAX_WORKSPACE_HISTORY: usize = 20;

fn workspace_history_path() -> Option<std::path::PathBuf> {
    directories::BaseDirs::new().map(|base| {
        base.config_dir()
            .join("PeekBit")
            .join("daemon")
            .join("workspace_history.json")
    })
}

fn load_workspace_history() -> (u64, VecDeque<CompletedTurnRecord>) {
    let Some(path) = workspace_history_path() else {
        return (1, VecDeque::new());
    };
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return (1, VecDeque::new());
    };
    let Ok(mut parsed) = serde_json::from_str::<PersistedWorkspaceHistory>(&raw) else {
        return (1, VecDeque::new());
    };
    parsed.completed_turns.truncate(MAX_WORKSPACE_HISTORY);
    let max_tid = parsed
        .completed_turns
        .iter()
        .map(|r| r.turn_id)
        .max()
        .unwrap_or(0);
    let next_turn_id = parsed.next_turn_id.max(max_tid.saturating_add(1)).max(1);
    (next_turn_id, VecDeque::from(parsed.completed_turns))
}

fn save_workspace_history(snapshot: &PersistedWorkspaceHistory) {
    let Some(path) = workspace_history_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(snapshot) {
        let tmp_path = path.with_extension("json.tmp");
        if std::fs::write(&tmp_path, &json).is_ok() {
            if std::fs::rename(&tmp_path, &path).is_err() {
                let _ = std::fs::write(&path, &json);
                let _ = std::fs::remove_file(&tmp_path);
            }
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSessionItem {
    pub turn_id: u64,
    pub agent_id: String,
    pub label: String,
    pub state: String,
    pub state_label: String,
    pub active: bool,
    pub action_steps: u32,
    pub elapsed_sec: u32,
    pub palette_seed: u32,
}

#[derive(Debug, Clone)]
pub struct ActiveDisplaySummary {
    pub label: String,
    pub state: String,
    pub elapsed_sec: u32,
}

struct PipelineInner {
    next_turn_id: u64,
    completed_turns: VecDeque<CompletedTurnRecord>,
    sessions: BTreeMap<(String, String), SessionRecord>,
    current_winner: Option<ActiveDisplayKey>,
    current_winner_since: Option<Instant>,
    last_pushed_sig: Option<String>,
    last_pushed_elapsed_label: Option<String>,
    last_pushed_target: Option<(String, String, StateBehavior)>,
    last_active_substate_push_at: Option<Instant>,
    last_buzzer_state: Option<(String, String, String)>,
    /// 记录同会话当前轮次内已触发过蜂鸣器的 active 子状态，防止高频切态连响
    buzzed_active_turn_states: BTreeMap<(String, String), (u64, BTreeSet<String>)>,
    last_push_at: Option<Instant>,
    source_epoch: u32,
    status_instance_id: u32,
    device_has_active_status: bool,
}

impl PipelineInner {
    fn new() -> Self {
        let (next_turn_id, completed_turns) = load_workspace_history();
        Self {
            next_turn_id,
            completed_turns,
            sessions: BTreeMap::new(),
            current_winner: None,
            current_winner_since: None,
            last_pushed_sig: None,
            last_pushed_elapsed_label: None,
            last_pushed_target: None,
            last_active_substate_push_at: None,
            last_buzzer_state: None,
            buzzed_active_turn_states: BTreeMap::new(),
            last_push_at: None,
            source_epoch: 1,
            status_instance_id: 0,
            device_has_active_status: false,
        }
    }
}

pub struct AgentArbitratorPipeline {
    inner: RwLock<PipelineInner>,
}

impl AgentArbitratorPipeline {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: RwLock::new(PipelineInner::new()),
        })
    }

    /// SSE 收到 `gap` 或断开时仅清空来自本地 Runtime 的瞬态会话，保留外部 HTTP 自主上报会话
    pub fn reset_sessions(&self) {
        if let Ok(mut inner) = self.inner.write() {
            inner
                .sessions
                .retain(|_, rec| rec.source_channel.as_deref() == Some("plugin"));
            if let Some(ref win) = inner.current_winner {
                if !inner
                    .sessions
                    .contains_key(&(win.agent_id.clone(), win.session_id.clone()))
                {
                    inner.current_winner = None;
                    inner.current_winner_since = None;
                }
            }
        }
    }

    /// 消费一条来自 Agent_Status_Runtime 的标准事实并更新单会话回合状态机
    pub fn ingest_fact(
        &self,
        kind: &str,
        agent_id: &str,
        session_id: Option<&str>,
        origin: Option<&str>,
        payload: &Value,
    ) {
        let now = Instant::now();
        let agent = agent_id.trim().to_lowercase();
        if agent.is_empty() || kind == "source.health" {
            return;
        }
        let sid = session_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();

        let channel = origin
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                payload
                    .get("channel")
                    .or_else(|| payload.get("sourceChannel"))
                    .or_else(|| payload.get("mode"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_lowercase())
            });

        let Some((next_key, next_behavior)) = classify_turn_state(kind, payload) else {
            return;
        };

        let tool_phase = if kind == "tool.observed" {
            payload
                .get("phase")
                .or_else(|| payload.get("status"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_lowercase())
        } else {
            None
        };
        let has_tools_flag = payload
            .get("has_tools")
            .or_else(|| payload.get("hasTools"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let is_assistant_non_final_msg = kind == "message.observed"
            && next_behavior == StateBehavior::Active
            && !has_tools_flag
            && payload
                .get("role")
                .and_then(|v| v.as_str())
                .map(|r| matches!(r.trim().to_lowercase().as_str(), "assistant" | "model"))
                .unwrap_or(false);

        let mut persist_snapshot: Option<PersistedWorkspaceHistory> = None;
        if let Ok(mut inner) = self.inner.write() {
            let key = (agent.clone(), sid.clone());
            let mut allocated_turn_id: Option<u64> = None;
            let mut archived_turn: Option<CompletedTurnRecord> = None;
            let candidate_turn_id = inner.next_turn_id.saturating_add(1);
            match inner.sessions.get_mut(&key) {
                Some(rec) => {
                    let prev_behavior = rec.behavior;
                    let prev_key = rec.state_key.clone();
                    rec.last_activity_at = now;
                    rec.temp_title_override = None;
                    if channel.is_some() {
                        rec.source_channel = channel;
                    }

                    // 更新在途工具计数、动作步数与静默推断标记
                    match kind {
                        "tool.observed" => {
                            rec.pending_assistant_silence_at = None;
                            match tool_phase.as_deref() {
                                Some("requested" | "started" | "running" | "in_progress") => {
                                    rec.in_flight_tools = rec.in_flight_tools.saturating_add(1);
                                    rec.action_steps = rec.action_steps.saturating_add(1);
                                }
                                Some("finished" | "completed" | "failed" | "cancelled" | "aborted") => {
                                    rec.in_flight_tools = rec.in_flight_tools.saturating_sub(1);
                                }
                                _ => {
                                    rec.action_steps = rec.action_steps.saturating_add(1);
                                }
                            }
                        }
                        "input.observed" | "approval.observed" => {
                            rec.pending_assistant_silence_at = None;
                            rec.action_steps = rec.action_steps.saturating_add(1);
                        }
                        "message.observed" => {
                            rec.action_steps = rec.action_steps.saturating_add(1);
                            if is_assistant_non_final_msg && rec.in_flight_tools == 0 {
                                rec.pending_assistant_silence_at = Some(now);
                            } else {
                                rec.pending_assistant_silence_at = None;
                            }
                        }
                        _ => {
                            if next_behavior.is_terminal() || next_behavior == StateBehavior::Idle {
                                rec.in_flight_tools = 0;
                                rec.pending_assistant_silence_at = None;
                            }
                        }
                    }

                    // 从空闲/终态重新进入工作或等待确认时，开启新回合计时与新轮次 ID
                    if next_behavior.is_active_parallel() && !prev_behavior.is_active_parallel() {
                        rec.turn_id = candidate_turn_id;
                        allocated_turn_id = Some(candidate_turn_id);
                        rec.turn_started_at = now;
                        rec.frozen_elapsed_sec = None;
                        rec.action_steps = 1;
                    }

                    if next_key != prev_key || next_behavior != prev_behavior {
                        // 从活跃态退出到非活跃态时，归档本回合为独立历史记录
                        if prev_behavior.is_active_parallel() && !next_behavior.is_active_parallel()
                        {
                            let final_key = if next_behavior == StateBehavior::Idle {
                                "completed".to_string()
                            } else {
                                next_key.to_string()
                            };
                            archived_turn = Some(CompletedTurnRecord {
                                turn_id: rec.turn_id,
                                agent_id: rec.agent_id.clone(),
                                state_label: Some(default_zh_label_for_key(&final_key)),
                                state: final_key,
                                action_steps: rec.action_steps.max(1),
                                elapsed_sec: rec.elapsed_sec(now),
                            });
                        }
                        if next_behavior.is_terminal() {
                            rec.frozen_elapsed_sec = Some(rec.elapsed_sec(now));
                        } else if next_behavior == StateBehavior::Idle {
                            rec.frozen_elapsed_sec = None;
                        }
                        rec.state_key = next_key.to_string();
                        rec.behavior = next_behavior;
                        rec.state_entered_at = now;
                    }
                }
                None => {
                    let frozen = if next_behavior.is_terminal() {
                        Some(0)
                    } else {
                        None
                    };
                    let in_flight_tools = if kind == "tool.observed"
                        && matches!(
                            tool_phase.as_deref(),
                            Some("requested" | "started" | "running" | "in_progress")
                        ) {
                        1
                    } else {
                        0
                    };
                    let pending_assistant_silence_at =
                        if is_assistant_non_final_msg && in_flight_tools == 0 {
                            Some(now)
                        } else {
                            None
                        };
                    inner.next_turn_id = inner.next_turn_id.saturating_add(1);
                    let turn_id = inner.next_turn_id;
                    inner.sessions.insert(
                        key,
                        SessionRecord {
                            turn_id,
                            agent_id: agent,
                            session_id: sid,
                            source_channel: channel,
                            state_key: next_key.to_string(),
                            behavior: next_behavior,
                            temp_title_override: None,
                            turn_started_at: now,
                            state_entered_at: now,
                            last_activity_at: now,
                            frozen_elapsed_sec: frozen,
                            action_steps: 1,
                            in_flight_tools,
                            pending_assistant_silence_at,
                        },
                    );
                }
            }
            if let Some(tid) = allocated_turn_id {
                inner.next_turn_id = tid;
            }
            if let Some(done) = archived_turn {
                inner.completed_turns.push_front(done);
                while inner.completed_turns.len() > MAX_WORKSPACE_HISTORY {
                    inner.completed_turns.pop_back();
                }
                persist_snapshot = Some(PersistedWorkspaceHistory {
                    next_turn_id: inner.next_turn_id,
                    completed_turns: inner.completed_turns.iter().cloned().collect(),
                });
            }
        }
        if let Some(snapshot) = persist_snapshot {
            save_workspace_history(&snapshot);
        }
    }

    /// 消费来自 127.0.0.1:17307 极简本地 HTTP 接口的外部自主状态上报
    pub fn ingest_external_report(
        &self,
        cfg: &DaemonConfig,
        req: &ExternalReportRequest,
    ) -> ExternalReportOutcome {
        let now = Instant::now();
        let agent = req.agent.trim().to_ascii_lowercase();
        let sid = req
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();
        let raw_state = req.state.trim().to_ascii_lowercase();
        let temp_title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(24).collect::<String>());

        let Some(profile) = cfg.agent_runtime.agent_profiles.get(&agent) else {
            return ExternalReportOutcome {
                accepted: false,
                agent,
                session_id: sid,
                state: raw_state,
                requested_state: None,
                fallback_used: false,
                state_label: None,
                behavior: None,
                active_sessions: 0,
                reason: Some("agent_not_configured".to_string()),
                allowed_states: None,
                hint: Some(
                    "PeekBit 上位机中尚未创建该外部来源，请在「AI状态 → 管理来源」新增后生效"
                        .to_string(),
                ),
            };
        };

        if profile.resolved_source_type(&agent) == AgentSourceType::Local {
            return ExternalReportOutcome {
                accepted: false,
                agent,
                session_id: sid,
                state: raw_state,
                requested_state: None,
                fallback_used: false,
                state_label: None,
                behavior: None,
                active_sessions: 0,
                reason: Some("source_is_local".to_string()),
                allowed_states: None,
                hint: Some(
                    "该 ID 当前属于本地监测来源，不接收外部 HTTP 上报；请改用独立外部来源 ID"
                        .to_string(),
                ),
            };
        }

        if !profile.is_enabled() {
            return ExternalReportOutcome {
                accepted: false,
                agent,
                session_id: sid,
                state: raw_state,
                requested_state: None,
                fallback_used: false,
                state_label: None,
                behavior: None,
                active_sessions: 0,
                reason: Some("agent_disabled".to_string()),
                allowed_states: None,
                hint: Some("该外部来源当前在 PeekBit 上位机中处于关闭状态".to_string()),
            };
        }

        let allowed_states = enabled_states_for_profile(profile);

        let explicitly_configured = profile.states.contains_key(&raw_state);
        let fallback_clean = req
            .fallback
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .filter(|s| !s.is_empty());

        let (resolved_key, resolved_behavior, fallback_used, requested_state) =
            if matches!(raw_state.as_str(), "idle" | "standby" | "clear" | "ready") {
                ("idle".to_string(), StateBehavior::Idle, false, None)
            } else if let Some((k, b)) = resolve_external_state(profile, &raw_state) {
                (k, b, false, None)
            } else if !explicitly_configured {
                if let Some(fb_resolved) = fallback_clean
                    .as_deref()
                    .and_then(|fb| resolve_external_state(profile, fb))
                {
                    (fb_resolved.0, fb_resolved.1, true, Some(raw_state.clone()))
                } else {
                    let active_sessions = self.active_session_count_for(&agent);
                    return ExternalReportOutcome {
                        accepted: false,
                        agent,
                        session_id: sid,
                        state: raw_state,
                        requested_state: None,
                        fallback_used: false,
                        state_label: None,
                        behavior: None,
                        active_sessions,
                        reason: Some("state_not_configured".to_string()),
                        allowed_states: Some(allowed_states),
                        hint: Some(
                            "该状态未在该来源配置中启用或定义，请对照 allowedStates 或在上位机一键添加该扩展状态"
                                .to_string(),
                        ),
                    };
                }
            } else {
                let active_sessions = self.active_session_count_for(&agent);
                return ExternalReportOutcome {
                    accepted: false,
                    agent,
                    session_id: sid,
                    state: raw_state,
                    requested_state: None,
                    fallback_used: false,
                    state_label: None,
                    behavior: None,
                    active_sessions,
                    reason: Some("state_not_configured".to_string()),
                    allowed_states: Some(allowed_states),
                    hint: Some(
                        "该状态已在上位机中被禁用，请重新启用后再上报".to_string(),
                    ),
                };
            };

        // 发生 fallback 降级且未显式传入本次动态 title 时，优先用 stateLabel 或内置中文名保留语义区分（如 asking -> 等待回复）
        let effective_temp_title = if temp_title.is_some() {
            temp_title.clone()
        } else if fallback_used {
            req.state_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(24).collect::<String>())
                .or_else(|| {
                    crate::ingress::known_extended_state_defaults(&raw_state)
                        .map(|(lbl, _, _)| lbl.to_string())
                })
        } else {
            None
        };

        let state_label = resolve_state_label(
            Some(profile),
            &resolved_key,
            effective_temp_title.as_deref(),
        );
        let increment_step = req.step.unwrap_or(true);

        let mut persist_snapshot: Option<PersistedWorkspaceHistory> = None;
        let active_sessions = if let Ok(mut inner) = self.inner.write() {
            let key = (agent.clone(), sid.clone());
            let mut allocated_turn_id: Option<u64> = None;
            let mut archived_turn: Option<CompletedTurnRecord> = None;
            let candidate_turn_id = inner.next_turn_id.saturating_add(1);

            match inner.sessions.get_mut(&key) {
                Some(rec) => {
                    let prev_behavior = rec.behavior;
                    let prev_key = rec.state_key.clone();
                    rec.last_activity_at = now;
                    rec.source_channel = Some("plugin".to_string());
                    rec.temp_title_override = effective_temp_title.clone();
                    rec.in_flight_tools = 0;
                    rec.pending_assistant_silence_at = None;

                    if resolved_behavior.is_active_parallel() && !prev_behavior.is_active_parallel()
                    {
                        rec.turn_id = candidate_turn_id;
                        allocated_turn_id = Some(candidate_turn_id);
                        rec.turn_started_at = now;
                        rec.frozen_elapsed_sec = None;
                        rec.action_steps = if increment_step { 1 } else { 0 };
                    } else if resolved_behavior.is_active_parallel() && increment_step {
                        rec.action_steps = rec.action_steps.saturating_add(1);
                    }

                    if resolved_key != prev_key || resolved_behavior != prev_behavior {
                        if prev_behavior.is_active_parallel()
                            && !resolved_behavior.is_active_parallel()
                        {
                            let final_key = if resolved_behavior == StateBehavior::Idle {
                                "completed".to_string()
                            } else {
                                resolved_key.clone()
                            };
                            let final_label = if resolved_behavior == StateBehavior::Idle {
                                resolve_state_label(Some(profile), "completed", None)
                            } else {
                                state_label.clone()
                            };
                            archived_turn = Some(CompletedTurnRecord {
                                turn_id: rec.turn_id,
                                agent_id: rec.agent_id.clone(),
                                state: final_key,
                                state_label: Some(final_label),
                                action_steps: rec.action_steps.max(1),
                                elapsed_sec: rec.elapsed_sec(now),
                            });
                        }
                        if resolved_behavior.is_terminal() {
                            rec.frozen_elapsed_sec = Some(rec.elapsed_sec(now));
                        } else if resolved_behavior == StateBehavior::Idle {
                            rec.frozen_elapsed_sec = None;
                        }
                        rec.state_key = resolved_key.clone();
                        rec.behavior = resolved_behavior;
                        rec.state_entered_at = now;
                    }
                }
                None => {
                    let frozen = if resolved_behavior.is_terminal() {
                        Some(0)
                    } else {
                        None
                    };
                    inner.next_turn_id = inner.next_turn_id.saturating_add(1);
                    let turn_id = inner.next_turn_id;
                    inner.sessions.insert(
                        key,
                        SessionRecord {
                            turn_id,
                            agent_id: agent.clone(),
                            session_id: sid.clone(),
                            source_channel: Some("plugin".to_string()),
                            state_key: resolved_key.clone(),
                            behavior: resolved_behavior,
                            temp_title_override: effective_temp_title.clone(),
                            turn_started_at: now,
                            state_entered_at: now,
                            last_activity_at: now,
                            frozen_elapsed_sec: frozen,
                            action_steps: if resolved_behavior.is_active_parallel() && !increment_step {
                                0
                            } else {
                                1
                            },
                            in_flight_tools: 0,
                            pending_assistant_silence_at: None,
                        },
                    );
                }
            }

            if let Some(tid) = allocated_turn_id {
                inner.next_turn_id = tid;
            }
            if let Some(done) = archived_turn {
                inner.completed_turns.push_front(done);
                while inner.completed_turns.len() > MAX_WORKSPACE_HISTORY {
                    inner.completed_turns.pop_back();
                }
                persist_snapshot = Some(PersistedWorkspaceHistory {
                    next_turn_id: inner.next_turn_id,
                    completed_turns: inner.completed_turns.iter().cloned().collect(),
                });
            }

            inner
                .sessions
                .values()
                .filter(|r| r.agent_id == agent && r.behavior.is_active_parallel())
                .count() as u32
        } else {
            0
        };

        if let Some(snapshot) = persist_snapshot {
            save_workspace_history(&snapshot);
        }

        ExternalReportOutcome {
            accepted: true,
            agent,
            session_id: sid,
            state: resolved_key,
            requested_state,
            fallback_used,
            state_label: Some(state_label),
            behavior: Some(resolved_behavior.as_str().to_string()),
            active_sessions,
            reason: None,
            allowed_states: None,
            hint: None,
        }
    }

    /// 显式清空外部来源的单个或全部会话，返回 (清除条目数, 剩余活跃数)
    pub fn clear_external_session(
        &self,
        agent_id: &str,
        session_id: Option<&str>,
    ) -> (usize, u32) {
        let now = Instant::now();
        let agent = agent_id.trim().to_ascii_lowercase();
        let sid_filter = session_id.map(str::trim).filter(|s| !s.is_empty());
        let Ok(mut inner) = self.inner.write() else {
            return (0, 0);
        };
        let mut cleared = 0usize;
        for rec in inner.sessions.values_mut() {
            if rec.agent_id != agent {
                continue;
            }
            if let Some(target_sid) = sid_filter {
                if rec.session_id != target_sid {
                    continue;
                }
            }
            if rec.behavior != StateBehavior::Idle {
                rec.state_key = "idle".to_string();
                rec.behavior = StateBehavior::Idle;
                rec.temp_title_override = None;
                rec.frozen_elapsed_sec = None;
                rec.state_entered_at = now;
                rec.last_activity_at = now;
                cleared += 1;
            }
        }
        let remaining = inner
            .sessions
            .values()
            .filter(|r| r.agent_id == agent && r.behavior.is_active_parallel())
            .count() as u32;
        (cleared, remaining)
    }

    fn active_session_count_for(&self, agent_id: &str) -> u32 {
        self.inner
            .read()
            .map(|inner| {
                inner
                    .sessions
                    .values()
                    .filter(|r| r.agent_id == agent_id && r.behavior.is_active_parallel())
                    .count() as u32
            })
            .unwrap_or(0)
    }

    /// 返回工作区看板回合列表：当前活跃回合（彩色）置顶 + 已结束历史回合（灰色）紧随其后，最多 8 条
    pub fn workspace_sessions(&self, config: &DaemonConfig) -> Vec<WorkspaceSessionItem> {
        let Ok(inner) = self.inner.read() else {
            return Vec::new();
        };
        let now = Instant::now();
        let resolve_label = |agent_id: &str| -> String {
            config
                .agent_runtime
                .agent_profiles
                .get(agent_id)
                .map(|p| p.label.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| agent_id.to_string())
        };

        let mut active_records: Vec<&SessionRecord> = inner
            .sessions
            .values()
            .filter(|rec| rec.behavior.is_active_parallel())
            .collect();
        active_records.sort_by(|a, b| b.last_activity_at.cmp(&a.last_activity_at));

        let mut out: Vec<WorkspaceSessionItem> = Vec::with_capacity(20);
        for rec in active_records.into_iter().take(20) {
            let prof = config.agent_runtime.agent_profiles.get(&rec.agent_id);
            out.push(WorkspaceSessionItem {
                turn_id: rec.turn_id,
                agent_id: rec.agent_id.clone(),
                label: resolve_label(&rec.agent_id),
                state: rec.state_key.clone(),
                state_label: resolve_state_label(
                    prof,
                    &rec.state_key,
                    rec.temp_title_override.as_deref(),
                ),
                active: true,
                action_steps: rec.action_steps.max(1),
                elapsed_sec: rec.elapsed_sec(now),
                // 按 turn_id 严格顺序轮换，保证相邻活跃回合绝不撞色
                palette_seed: rec.turn_id as u32,
            });
        }

        for done in inner.completed_turns.iter() {
            if out.len() >= 20 {
                break;
            }
            let prof = config.agent_runtime.agent_profiles.get(&done.agent_id);
            let label_text = done
                .state_label
                .clone()
                .unwrap_or_else(|| resolve_state_label(prof, &done.state, None));
            out.push(WorkspaceSessionItem {
                turn_id: done.turn_id,
                agent_id: done.agent_id.clone(),
                label: resolve_label(&done.agent_id),
                state: done.state.clone(),
                state_label: label_text,
                active: false,
                action_steps: done.action_steps,
                elapsed_sec: done.elapsed_sec,
                palette_seed: done.turn_id as u32,
            });
        }

        out
    }

    pub fn active_display_summary(&self) -> Option<ActiveDisplaySummary> {
        let now = Instant::now();
        let inner = self.inner.read().ok()?;
        let winner = inner.current_winner.as_ref()?;
        let elapsed = inner
            .sessions
            .get(&(winner.agent_id.clone(), winner.session_id.clone()))
            .map(|r| r.elapsed_sec(now))
            .unwrap_or(0);
        Some(ActiveDisplaySummary {
            label: winner.base_label.clone(),
            state: winner.state_key.clone(),
            elapsed_sec: elapsed,
        })
    }

    /// 周期性执行裁决并按差量 / 租约续期向设备推送 0x60 STATUS_SET v2 或 0x61 STATUS_CLEAR
    pub fn tick_and_push(
        &self,
        cfg: &DaemonConfig,
        device: &DeviceManager,
        device_snap: Option<&ConnectedDeviceSnapshot>,
        supports_agent_status: bool,
        supports_buzzer: bool,
        ingress: &AgentIngressManager,
        alerts: &AlertsEngine,
    ) {
        let now = Instant::now();
        let mut stale_events: Vec<(String, String)> = Vec::new();

        // 1. 清理超时僵尸会话与过期显示窗口，并把各 Agent 真实状态回写到卡片视图
        let (decision, card_states) = {
            let Ok(mut inner) = self.inner.write() else {
                return;
            };
            prune_sessions(&mut inner.sessions, cfg, now, &mut stale_events);
            let card_states = summarize_agent_card_states(&inner.sessions);
            let decision = arbitrate_winner(&mut inner, cfg, now);
            (decision, card_states)
        };
        ingress.sync_agent_live_states(&card_states);

        for (agent_id, reason) in stale_events {
            ingress.push_log(
                "system",
                "warn",
                Some(agent_id),
                "stale_timeout",
                reason,
                None,
            );
        }

        // 未连接设备、不支持 Agent 固件、或处于离线标签预览锁定态时仅更新内部裁决态不发串口
        let Some(dev_snap) = device_snap else {
            if let Ok(mut inner) = self.inner.write() {
                inner.device_has_active_status = false;
                inner.last_pushed_sig = None;
                inner.last_pushed_target = None;
                inner.last_active_substate_push_at = None;
            }
            return;
        };
        if !supports_agent_status || device.is_offline_preview_hold() {
            return;
        }

        let (lease_ms, renew_ms) = resolve_lease_and_renew(dev_snap);
        let supports_custom_agent = dev_snap
            .caps
            .as_ref()
            .map(|c| (c.features & FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM) != 0)
            .unwrap_or(false);
        let supports_bottom_canvas = dev_snap
            .caps
            .as_ref()
            .map(|c| (c.features & FEATURE_BOTTOM_CANVAS) != 0 && c.bottom_canvas_max_bytes >= 512)
            .unwrap_or(false);

        match decision {
            Some(win) => {
                let chip0_text = if supports_bottom_canvas {
                    format_source_label_with_steps_unicode(
                        &win.profile.label,
                        win.action_steps,
                        win.show_action_steps,
                        &win.action_steps_prefix,
                        &win.action_steps_suffix,
                    )
                } else {
                    format_source_label_with_steps(
                        &win.profile.label,
                        win.action_steps,
                        win.show_action_steps,
                        &win.action_steps_prefix,
                        &win.action_steps_suffix,
                        28,
                    )
                };
                let elapsed_label = format_elapsed_chip_text(win.elapsed_sec);
                let parallel_label = if supports_bottom_canvas {
                    format_parallel_chip_text_unicode(
                        win.show_parallel_count,
                        win.show_parallel_when_single,
                        &win.parallel_count_prefix,
                        &win.parallel_count_suffix,
                        win.parallel_active_count,
                    )
                } else {
                    format_parallel_chip_text(
                        win.show_parallel_count,
                        win.show_parallel_when_single,
                        &win.parallel_count_prefix,
                        &win.parallel_count_suffix,
                        win.parallel_active_count,
                    )
                };
                let chips_sig = format!(
                    "{}|{}|{}",
                    chip0_text,
                    elapsed_label,
                    parallel_label.as_deref().unwrap_or("")
                );
                let (should_push, is_meaningful_change, source_epoch, status_instance_id) = {
                    let Ok(mut inner) = self.inner.write() else {
                        return;
                    };
                    let changed = inner.last_pushed_sig.as_deref() != Some(win.signature.as_str());
                    let chip_tick_due = supports_custom_agent
                        && inner.last_pushed_elapsed_label.as_deref()
                            != Some(chips_sig.as_str());
                    let renew_due = inner
                        .last_push_at
                        .map(|t| now.saturating_duration_since(t) >= Duration::from_millis(renew_ms as u64))
                        .unwrap_or(true);

                    if !changed && !chip_tick_due && !renew_due {
                        (false, false, inner.source_epoch, inner.status_instance_id)
                    } else if changed && !renew_due && should_hold_active_substate_push(&inner, &win, now)
                    {
                        // 同会话同级 active 子状态高频切换（如 thinking <-> tool_running 或标题连跳）合并防闪屏
                        (false, false, inner.source_epoch, inner.status_instance_id)
                    } else {
                        if changed {
                            inner.status_instance_id = inner.status_instance_id.wrapping_add(1).max(1);
                        }
                        (true, changed, inner.source_epoch, inner.status_instance_id)
                    }
                };

                if !should_push {
                    return;
                }

                let hw_faces = device.get_hardware_face_resources(false);
                let params = build_status_params(
                    &win,
                    source_epoch,
                    status_instance_id,
                    lease_ms,
                    supports_custom_agent,
                    supports_bottom_canvas,
                    Some(&hw_faces),
                );

                match device.push_agent_status(&params) {
                    Ok(()) => {
                        let should_beep = if let Ok(mut inner) = self.inner.write() {
                            inner.last_pushed_sig = Some(win.signature.clone());
                            inner.last_pushed_elapsed_label = Some(chips_sig);
                            inner.last_pushed_target = Some((
                                win.agent_id.clone(),
                                win.session_id.clone(),
                                win.behavior,
                            ));
                            if is_meaningful_change {
                                if win.behavior == StateBehavior::Active {
                                    inner.last_active_substate_push_at = Some(now);
                                } else {
                                    inner.last_active_substate_push_at = None;
                                }
                            }
                            inner.last_push_at = Some(now);
                            inner.device_has_active_status = true;
                            should_trigger_buzzer(&mut inner, &win, is_meaningful_change)
                        } else {
                            false
                        };
                        if should_beep {
                            let st_rule = win.profile.states.get(&win.state_key);
                            let sound_id = st_rule.and_then(|r| r.sound_id.as_deref());
                            let sound_repeat = st_rule.and_then(|r| r.sound_repeat);
                            match alerts.trigger_agent_state_sound(
                                cfg,
                                device,
                                supports_buzzer,
                                &win.state_key,
                                sound_id,
                                sound_repeat,
                            ) {
                                BuzzerTriggerResult::Played { sound_id, repeat } => {
                                    ingress.record_push_log(
                                        Some(win.agent_id.clone()),
                                        "BUZZER_PLAY",
                                        format!(
                                            "播放「{}」状态提示音 ({sound_id} ×{repeat})",
                                            win.display_title
                                        ),
                                        None,
                                    );
                                }
                                BuzzerTriggerResult::MutedQuietHours { start, end } => {
                                    ingress.push_log(
                                        "system",
                                        "info",
                                        Some(win.agent_id.clone()),
                                        "BUZZER_MUTED",
                                        format!(
                                            "已跳过「{}」提示音：当前处于夜间静音时段 ({start:02}:00–{end:02}:00)",
                                            win.display_title
                                        ),
                                        None,
                                    );
                                }
                                BuzzerTriggerResult::MutedDisabled => {
                                    ingress.push_log(
                                        "system",
                                        "info",
                                        Some(win.agent_id.clone()),
                                        "BUZZER_MUTED",
                                        format!(
                                            "已跳过「{}」提示音：提醒页总开关已关闭",
                                            win.display_title
                                        ),
                                        None,
                                    );
                                }
                                BuzzerTriggerResult::Failed(err) => {
                                    ingress.push_log(
                                        "push",
                                        "warn",
                                        Some(win.agent_id.clone()),
                                        "BUZZER_ERR",
                                        format!("播放状态提示音失败: {err}"),
                                        None,
                                    );
                                }
                                BuzzerTriggerResult::SkippedNoSound => {}
                            }
                        }
                        if is_meaningful_change {
                            let fw_state_id = win.behavior.to_firmware_state_id(&win.state_key);
                            let preview = format!(
                                "label=\"{}\" state={}({}) elapsed={}s parallel={} reason={}",
                                win.formatted_label,
                                win.state_key,
                                fw_state_id,
                                win.elapsed_sec,
                                win.parallel_active_count,
                                win.reason,
                            );
                            ingress.record_push_log(
                                Some(win.agent_id.clone()),
                                "STATUS_SET",
                                format!(
                                    "屏幕显示「{} · {}」({})",
                                    win.formatted_label,
                                    win.display_title,
                                    win.reason
                                ),
                                Some(preview),
                            );
                        }
                    }
                    Err(e) => {
                        if is_meaningful_change {
                            let fw_state_id = win.behavior.to_firmware_state_id(&win.state_key);
                            ingress.push_log(
                                "push",
                                "error",
                                Some(win.agent_id.clone()),
                                "STATUS_SET_ERR",
                                format!("推送设备状态失败: {e}"),
                                Some(format!(
                                    "label=\"{}\" state_id={}",
                                    win.formatted_label,
                                    fw_state_id
                                )),
                            );
                        }
                    }
                }
            }
            None => {
                let clear_info = {
                    let Ok(mut inner) = self.inner.write() else {
                        return;
                    };
                    if inner.device_has_active_status {
                        inner.device_has_active_status = false;
                        inner.last_pushed_sig = None;
                        inner.last_pushed_target = None;
                        inner.last_active_substate_push_at = None;
                        inner.last_buzzer_state = None;
                        inner.buzzed_active_turn_states.clear();
                        inner.last_push_at = None;
                        Some((inner.source_epoch, inner.status_instance_id))
                    } else {
                        inner.last_buzzer_state = None;
                        inner.last_pushed_target = None;
                        inner.last_active_substate_push_at = None;
                        None
                    }
                };

                if let Some((epoch, inst_id)) = clear_info {
                    match device.clear_agent_status(epoch, inst_id, 0) {
                        Ok(()) => {
                            ingress.record_push_log(
                                None,
                                "STATUS_CLEAR",
                                "所有会话已结束，退回主时钟界面".to_string(),
                                None,
                            );
                        }
                        Err(e) => {
                            ingress.push_log(
                                "push",
                                "warn",
                                None,
                                "STATUS_CLEAR_ERR",
                                format!("清除设备 Agent 状态失败: {e}"),
                                None,
                            );
                        }
                    }
                }
            }
        }
    }
}

struct ArbitrationWinner {
    turn_id: u64,
    agent_id: String,
    session_id: String,
    state_key: String,
    behavior: StateBehavior,
    display_title: String,
    formatted_label: String,
    elapsed_sec: u32,
    action_steps: u32,
    show_action_steps: bool,
    action_steps_prefix: String,
    action_steps_suffix: String,
    show_parallel_count: bool,
    show_parallel_when_single: bool,
    parallel_count_prefix: String,
    parallel_count_suffix: String,
    parallel_active_count: usize,
    profile: AgentProfileConfig,
    reason: String,
    signature: String,
}

/// 判断本次状态推送是否应触发蜂鸣器：
/// - `active` 持续活跃态在同一轮次（turn_id）内同一 state_key 最多响一次，防止 thinking <-> tool_running 反复横跳连响；
/// - `attention`（授权/方案确认/提问）与终态（完成/失败/中断）每次新进入均正常触发。
fn should_trigger_buzzer(
    inner: &mut PipelineInner,
    win: &ArbitrationWinner,
    is_meaningful_change: bool,
) -> bool {
    if !is_meaningful_change {
        return false;
    }
    let state_tuple = (
        win.agent_id.clone(),
        win.session_id.clone(),
        win.state_key.clone(),
    );
    if inner.last_buzzer_state.as_ref() == Some(&state_tuple) {
        return false;
    }
    inner.last_buzzer_state = Some(state_tuple);

    if win.behavior == StateBehavior::Active {
        let session_key = (win.agent_id.clone(), win.session_id.clone());
        let entry = inner
            .buzzed_active_turn_states
            .entry(session_key)
            .or_insert_with(|| (win.turn_id, BTreeSet::new()));
        if entry.0 != win.turn_id {
            entry.0 = win.turn_id;
            entry.1.clear();
        }
        return entry.1.insert(win.state_key.clone());
    }

    true
}

/// 同会话同级 active 子状态切换在极短时间窗口内合并推送，防止副屏抽风闪屏；
/// 高优 attention（授权/方案/提问）、终态、或跨会话切换永远零延迟立即推送。
fn should_hold_active_substate_push(
    inner: &PipelineInner,
    win: &ArbitrationWinner,
    now: Instant,
) -> bool {
    if win.behavior != StateBehavior::Active {
        return false;
    }
    let Some((ref prev_agent, ref prev_sid, prev_behavior)) = inner.last_pushed_target else {
        return false;
    };
    if prev_behavior != StateBehavior::Active
        || prev_agent != &win.agent_id
        || prev_sid != &win.session_id
    {
        return false;
    }
    inner
        .last_active_substate_push_at
        .map(|t| now.saturating_duration_since(t) < ACTIVE_SUBSTATE_MIN_DWELL)
        .unwrap_or(false)
}

/// 列出外部来源当前启用的全部状态标识（基础 5 态 + 自定义扩展态）
pub fn enabled_states_for_profile(profile: &AgentProfileConfig) -> Vec<String> {
    if profile.states.is_empty() {
        return STANDARD_STATE_KEYS.iter().map(|s| (*s).to_string()).collect();
    }
    let mut out: Vec<String> = Vec::new();
    for std_key in STANDARD_STATE_KEYS {
        if let Some(rule) = profile.states.get(std_key) {
            if rule.enabled.unwrap_or(true) {
                out.push(std_key.to_string());
            }
        }
    }
    for (k, rule) in &profile.states {
        if !STANDARD_STATE_KEYS.contains(&k.as_str()) && rule.enabled.unwrap_or(true) {
            out.push(k.clone());
        }
    }
    out
}

fn canonical_alias_state_key(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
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

/// 为外部来源解析上报状态：优先精确匹配该来源配置的自定义/基础状态，再回退常见英文别名
fn resolve_external_state(
    profile: &AgentProfileConfig,
    raw_state: &str,
) -> Option<(String, StateBehavior)> {
    let key = raw_state.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }

    if profile.states.is_empty() {
        let canonical = canonical_alias_state_key(&key)?;
        if canonical == "idle" {
            return Some(("idle".to_string(), StateBehavior::Idle));
        }
        return Some((canonical.to_string(), default_behavior_for_key(canonical)));
    }

    if let Some(rule) = profile.states.get(&key) {
        if rule.enabled.unwrap_or(true) {
            let behavior = rule
                .behavior
                .map(Into::into)
                .unwrap_or_else(|| default_behavior_for_key(&key));
            return Some((key, behavior));
        }
        return None;
    }

    // 仅当来源没有把该原始词显式关闭时，才回退标准别名（如 tool_activity -> working）
    if let Some(canonical) = canonical_alias_state_key(&key) {
        if canonical == "idle" {
            return Some(("idle".to_string(), StateBehavior::Idle));
        }
        if let Some(rule) = profile.states.get(canonical) {
            if rule.enabled.unwrap_or(true) {
                let behavior = rule
                    .behavior
                    .map(Into::into)
                    .unwrap_or_else(|| default_behavior_for_key(canonical));
                return Some((canonical.to_string(), behavior));
            }
        }
    }

    None
}

/// 严格按回合语义分类来自 Runtime 的事实：单次 tool.observed 结束不视为整轮 completed
fn classify_turn_state(kind: &str, payload: &Value) -> Option<(&'static str, StateBehavior)> {
    match kind {
        "tool.observed" => Some(("working", StateBehavior::Active)),
        "input.observed" => Some(("working", StateBehavior::Active)),
        "approval.observed" => {
            let resolved = payload
                .get("resolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if resolved {
                Some(("working", StateBehavior::Active))
            } else {
                Some(("waiting_confirmation", StateBehavior::Attention))
            }
        }
        "message.observed" => {
            let is_final = payload
                .get("final")
                .or_else(|| payload.get("isFinal"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if is_final {
                return Some(("completed", StateBehavior::Terminal));
            }
            if let Some(outcome) = payload.get("outcome").and_then(|v| v.as_str()) {
                match outcome.trim().to_lowercase().as_str() {
                    "failed" | "error" => return Some(("failed", StateBehavior::TerminalError)),
                    "interrupted" | "aborted" | "cancelled" | "canceled" => {
                        return Some(("interrupted", StateBehavior::Terminal));
                    }
                    _ => {}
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
                    "stop" | "end_turn" | "completed" | "done" | "length" => {
                        return Some(("completed", StateBehavior::Terminal));
                    }
                    "aborted" | "cancelled" | "canceled" | "interrupted" => {
                        return Some(("interrupted", StateBehavior::Terminal));
                    }
                    "error" | "failed" => return Some(("failed", StateBehavior::TerminalError)),
                    _ => {}
                }
            }
            Some(("working", StateBehavior::Active))
        }
        "lifecycle.observed" | "state.reported" => {
            for key in ["state", "status", "phase", "lifecycle", "outcome"] {
                if let Some(raw) = payload.get(key).and_then(|v| v.as_str()) {
                    if let Some(st) = canonical_alias_state_key(raw) {
                        return Some((st, default_behavior_for_key(st)));
                    }
                }
            }
            None
        }
        "session.observed" => Some(("idle", StateBehavior::Idle)),
        _ => None,
    }
}

fn resolve_state_max_display_sec(
    cfg: &DaemonConfig,
    agent_id: &str,
    state_key: &str,
    behavior: StateBehavior,
) -> u32 {
    let profile = cfg.agent_runtime.agent_profiles.get(agent_id);
    let is_local = profile
        .map(|p| p.resolved_source_type(agent_id) == AgentSourceType::Local)
        .unwrap_or(true);

    // 全局覆盖仅作用于本地监测来源；外部自主上报来源完全独立配置
    if is_local && cfg.agent_runtime.global_override.enabled {
        if let Some(rule) = cfg.agent_runtime.global_override.states.get(state_key) {
            if let Some(sec) = rule.max_display_seconds {
                return sec;
            }
        }
        return behavior.default_max_display_sec();
    }
    if let Some(p) = profile {
        if let Some(rule) = p.states.get(state_key) {
            if let Some(sec) = rule.max_display_seconds {
                return sec;
            }
        }
    }
    if is_local {
        if let Some(ref rules) = cfg.agent_runtime.state_rules {
            if let Some(rule) = rules.get(state_key) {
                if let Some(sec) = rule.max_display_seconds {
                    return sec;
                }
            }
        }
    }
    behavior.default_max_display_sec()
}

fn resolve_state_stale_timeout_sec(
    cfg: &DaemonConfig,
    agent_id: &str,
    state_key: &str,
    behavior: StateBehavior,
) -> u32 {
    let profile = cfg.agent_runtime.agent_profiles.get(agent_id);
    let is_local = profile
        .map(|p| p.resolved_source_type(agent_id) == AgentSourceType::Local)
        .unwrap_or(true);

    if is_local && cfg.agent_runtime.global_override.enabled {
        if let Some(rule) = cfg.agent_runtime.global_override.states.get(state_key) {
            if let Some(sec) = rule.stale_timeout_seconds {
                return sec;
            }
        }
        return behavior.default_stale_timeout_sec();
    }
    if let Some(p) = profile {
        if let Some(rule) = p.states.get(state_key) {
            if let Some(sec) = rule.stale_timeout_seconds {
                return sec;
            }
        }
    }
    behavior.default_stale_timeout_sec()
}

fn summarize_agent_card_states(
    sessions: &BTreeMap<(String, String), SessionRecord>,
) -> BTreeMap<String, (String, u32)> {
    let mut best: BTreeMap<String, (String, StateBehavior, u32)> = BTreeMap::new();
    for rec in sessions.values() {
        let active_inc = u32::from(rec.behavior.is_active_parallel());
        best.entry(rec.agent_id.clone())
            .and_modify(|(cur_key, cur_behavior, active_cnt)| {
                *active_cnt = active_cnt.saturating_add(active_inc);
                if rec.behavior.priority_tier() > cur_behavior.priority_tier() {
                    *cur_key = rec.state_key.clone();
                    *cur_behavior = rec.behavior;
                }
            })
            .or_insert_with(|| (rec.state_key.clone(), rec.behavior, active_inc));
    }
    best.into_iter()
        .map(|(k, (st_key, _, cnt))| (k, (st_key, cnt)))
        .collect()
}

fn prune_sessions(
    sessions: &mut BTreeMap<(String, String), SessionRecord>,
    cfg: &DaemonConfig,
    now: Instant,
    stale_events: &mut Vec<(String, String)>,
) {
    for rec in sessions.values_mut() {
        if rec.behavior == StateBehavior::Idle {
            continue;
        }

        // 1) 文件消息静默推断：无在途工具且最近为 assistant 回复，静默 3s 自动判为已完成
        if rec.behavior == StateBehavior::Active
            && rec.state_key == "working"
            && rec.in_flight_tools == 0
        {
            if let Some(msg_at) = rec.pending_assistant_silence_at {
                if now.saturating_duration_since(msg_at) >= ASSISTANT_SILENCE_COMPLETE_DELAY {
                    rec.frozen_elapsed_sec = Some(rec.elapsed_sec(now));
                    rec.state_key = "completed".to_string();
                    rec.behavior = StateBehavior::Terminal;
                    rec.state_entered_at = now;
                    rec.pending_assistant_silence_at = None;
                    continue;
                }
            }
        }

        // 2) 双参数同时生效：
        //    - maxDisplaySeconds (>0): 从进入该状态起算，最长显示 N 秒
        //    - staleTimeoutSeconds (>0): 从最近一次收到事件起算，连续 M 秒无新事件判定超时
        let max_display_sec =
            resolve_state_max_display_sec(cfg, &rec.agent_id, &rec.state_key, rec.behavior);
        let stale_timeout_sec =
            resolve_state_stale_timeout_sec(cfg, &rec.agent_id, &rec.state_key, rec.behavior);

        let hit_max_display = max_display_sec > 0
            && now.saturating_duration_since(rec.state_entered_at)
                >= Duration::from_secs(max_display_sec as u64);
        let hit_stale_timeout = stale_timeout_sec > 0
            && now.saturating_duration_since(rec.last_activity_at)
                >= Duration::from_secs(stale_timeout_sec as u64);

        if hit_max_display || hit_stale_timeout {
            let prof = cfg.agent_runtime.agent_profiles.get(&rec.agent_id);
            let prev_label =
                resolve_state_label(prof, &rec.state_key, rec.temp_title_override.as_deref());
            let was_terminal = rec.behavior.is_terminal();
            rec.state_key = "idle".to_string();
            rec.behavior = StateBehavior::Idle;
            rec.temp_title_override = None;
            rec.state_entered_at = now;
            rec.pending_assistant_silence_at = None;
            rec.in_flight_tools = 0;

            if !was_terminal {
                let reason = if hit_max_display {
                    format!(
                        "会话 {} 达到「{}」最长显示 {} 秒，已退出显示",
                        rec.session_id, prev_label, max_display_sec
                    )
                } else {
                    format!(
                        "会话 {} 「{}」连续 {} 秒无新事件（超时），已自动退出",
                        rec.session_id, prev_label, stale_timeout_sec
                    )
                };
                stale_events.push((rec.agent_id.clone(), reason));
            }
        }
    }

    // 清理长期空闲的旧会话记录，保持内存有界
    sessions.retain(|_, rec| {
        rec.behavior != StateBehavior::Idle
            || now.saturating_duration_since(rec.last_activity_at) < Duration::from_secs(3600)
    });
}

fn source_accepts_session(
    cfg: &DaemonConfig,
    agent_id: &str,
    profile: &AgentProfileConfig,
    source_channel: Option<&str>,
    state_key: &str,
) -> bool {
    if !profile.is_enabled() {
        return false;
    }
    match profile.resolved_source_type(agent_id) {
        AgentSourceType::Local => {
            if !cfg.agent_runtime.enabled {
                return false;
            }
            !matches!(source_channel, Some("plugin" | "hook" | "external"))
        }
        AgentSourceType::External => {
            if matches!(source_channel, Some("file" | "log")) {
                return false;
            }
            if profile.states.is_empty() {
                return true;
            }
            profile
                .states
                .get(state_key)
                .map(|r| r.enabled.unwrap_or(true))
                .unwrap_or(false)
        }
    }
}

/// 格式化来源胶囊标签（1..16 B BMP UTF-8）；多任务并行时自动追加 " [N]"
pub fn format_source_label_with_parallel(base_label: &str, parallel_active_count: usize) -> String {
    let clean_bytes = crate::protocol::ufw1::sanitize_utf8_bmp_bytes(base_label, 16);
    let clean = String::from_utf8(clean_bytes)
        .unwrap_or_default()
        .trim()
        .to_string();
    let fallback = if clean.is_empty() {
        "Agent".to_string()
    } else {
        clean
    };

    if parallel_active_count <= 1 {
        return fallback;
    }

    let suffix = format!(" [{parallel_active_count}]");
    let max_base_bytes = 16usize.saturating_sub(suffix.len());
    let base_bytes = crate::protocol::ufw1::sanitize_utf8_bmp_bytes(&fallback, max_base_bytes);
    let base_trimmed = String::from_utf8(base_bytes)
        .unwrap_or_default()
        .trim_end()
        .to_string();
    format!("{base_trimmed}{suffix}")
}

fn arbitrate_winner(
    inner: &mut PipelineInner,
    cfg: &DaemonConfig,
    now: Instant,
) -> Option<ArbitrationWinner> {
    // 收集所有启用的有效候选会话（本地来源受 agentRuntime.enabled 控制；外部来源独立生效）
    let mut candidates: Vec<(&SessionRecord, AgentProfileConfig, AgentSourceType)> = Vec::new();
    for rec in inner.sessions.values() {
        if rec.behavior == StateBehavior::Idle {
            continue;
        }
        let Some(profile) = cfg.agent_runtime.agent_profiles.get(&rec.agent_id) else {
            continue;
        };
        if !source_accepts_session(
            cfg,
            &rec.agent_id,
            profile,
            rec.source_channel.as_deref(),
            &rec.state_key,
        ) {
            continue;
        }
        let src_type = profile.resolved_source_type(&rec.agent_id);
        candidates.push((rec, profile.clone(), src_type));
    }

    if candidates.is_empty() {
        inner.current_winner = None;
        inner.current_winner_since = None;
        return None;
    }

    let parallel_active_count = candidates
        .iter()
        .filter(|(rec, _, _)| rec.behavior.is_active_parallel())
        .count();

    let max_tier = candidates
        .iter()
        .map(|(rec, _, _)| rec.behavior.priority_tier())
        .max()
        .unwrap_or(0);

    let mut top_candidates: Vec<(&SessionRecord, AgentProfileConfig, AgentSourceType)> = candidates
        .into_iter()
        .filter(|(rec, _, _)| rec.behavior.priority_tier() == max_tier)
        .collect();

    top_candidates.sort_by(|(a, _, _), (b, _, _)| {
        a.agent_id
            .cmp(&b.agent_id)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    let switch_window =
        Duration::from_secs(cfg.agent_runtime.parallel_switch_seconds.clamp(1, 300) as u64);
    let is_latest_active_mode = cfg.agent_runtime.parallel_switch_mode == "latest_active";

    let (chosen_rec, chosen_profile, chosen_source_type, reason) = if top_candidates.len() == 1 {
        let (rec, prof, st) = top_candidates.remove(0);
        let rsn = match rec.behavior {
            StateBehavior::Attention => "高优抢占 · 等待确认".to_string(),
            StateBehavior::TerminalError => "突发异常提示".to_string(),
            StateBehavior::Terminal => "突发终态提示".to_string(),
            _ => "单任务运行".to_string(),
        };
        (rec, prof, st, rsn)
    } else if is_latest_active_mode {
        let cur_idx = inner.current_winner.as_ref().and_then(|cur| {
            top_candidates
                .iter()
                .position(|(r, _, _)| r.agent_id == cur.agent_id && r.session_id == cur.session_id)
        });

        let newest_idx = top_candidates
            .iter()
            .enumerate()
            .max_by_key(|(_, (r, _, _))| r.last_activity_at)
            .map(|(i, _)| i)
            .unwrap_or(0);

        let (idx, rsn) = match cur_idx {
            Some(i) => {
                let cur_rec = top_candidates[i].0;
                let hold_ref = match inner.current_winner_since {
                    Some(since) => cur_rec.last_activity_at.max(since),
                    None => cur_rec.last_activity_at,
                };
                let quiet_for = now.saturating_duration_since(hold_ref);
                if quiet_for < switch_window {
                    (i, format!("活跃保持中（保护 {}s）", switch_window.as_secs()))
                } else if newest_idx != i
                    && top_candidates[newest_idx].0.last_activity_at > cur_rec.last_activity_at
                {
                    (
                        newest_idx,
                        format!("保护期满切换至最新活跃（{}s）", switch_window.as_secs()),
                    )
                } else {
                    (i, "当前保持最新活跃".to_string())
                }
            }
            None => (newest_idx, "最新活跃优先".to_string()),
        };
        let (rec, prof, st) = top_candidates.remove(idx);
        (rec, prof, st, rsn)
    } else {
        let cur_idx = inner.current_winner.as_ref().and_then(|cur| {
            top_candidates
                .iter()
                .position(|(r, _, _)| r.agent_id == cur.agent_id && r.session_id == cur.session_id)
        });

        let (idx, rsn) = match cur_idx {
            Some(i) => {
                let elapsed = inner
                    .current_winner_since
                    .map(|t| now.saturating_duration_since(t))
                    .unwrap_or(Duration::ZERO);
                if elapsed >= switch_window {
                    let next_i = (i + 1) % top_candidates.len();
                    (
                        next_i,
                        format!("定时轮播 {}/{}", next_i + 1, top_candidates.len()),
                    )
                } else {
                    (
                        i,
                        format!("定时驻留 {}/{}", i + 1, top_candidates.len()),
                    )
                }
            }
            None => (0, format!("定时轮播 1/{}", top_candidates.len())),
        };
        let (rec, prof, st) = top_candidates.remove(idx);
        (rec, prof, st, rsn)
    };

    // 全局配置仅统一接管「本地监测来源」；外部自主上报来源保持各自独立样式与状态定义
    let mut chosen_profile = chosen_profile;
    if chosen_source_type == AgentSourceType::Local && cfg.agent_runtime.global_override.enabled {
        let go = &cfg.agent_runtime.global_override;
        chosen_profile.dot_color = go.dot_color.clone();
        chosen_profile.dot_follow_bar_color = go.dot_follow_bar_color;
        chosen_profile.chip_bg_color = go.chip_bg_color.clone();
        chosen_profile.chip_fg_color = go.chip_fg_color.clone();
        chosen_profile.timer_chip_bg_color = go.timer_chip_bg_color.clone();
        chosen_profile.timer_chip_fg_color = go.timer_chip_fg_color.clone();
        chosen_profile.parallel_chip_bg_color = go.parallel_chip_bg_color.clone();
        chosen_profile.parallel_chip_fg_color = go.parallel_chip_fg_color.clone();
        chosen_profile.states = go.states.clone();
    }

    let formatted_label =
        format_source_label_with_parallel(&chosen_profile.label, parallel_active_count);
    let elapsed_sec = chosen_rec.elapsed_sec(now);
    let display_title = resolve_state_label(
        Some(&chosen_profile),
        &chosen_rec.state_key,
        chosen_rec.temp_title_override.as_deref(),
    );

    let next_key = ActiveDisplayKey {
        agent_id: chosen_rec.agent_id.clone(),
        session_id: chosen_rec.session_id.clone(),
        state_key: chosen_rec.state_key.clone(),
        base_label: chosen_profile.label.clone(),
        formatted_label: formatted_label.clone(),
    };

    let winner_switched = inner.current_winner.as_ref() != Some(&next_key);
    if winner_switched {
        inner.current_winner = Some(next_key);
        inner.current_winner_since = Some(now);
    }

    let state_override = chosen_profile.states.get(&chosen_rec.state_key);
    let bar_hex = state_override
        .and_then(|o| o.bar_color.as_deref())
        .unwrap_or_else(|| chosen_rec.behavior.default_bar_hex(&chosen_rec.state_key));
    let faces_sig = state_override
        .and_then(|o| o.face_ids.as_ref())
        .map(|v| format!("{v:?}"))
        .unwrap_or_else(|| "auto".to_string());

    let effective_dot_hex = if chosen_profile.dot_follow_bar_color {
        bar_hex
    } else {
        chosen_profile.dot_color.as_str()
    };
    let signature = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        chosen_rec.agent_id,
        chosen_rec.session_id,
        chosen_rec.state_key,
        formatted_label,
        effective_dot_hex,
        chosen_profile.chip_bg_color.as_deref().unwrap_or(""),
        chosen_profile.chip_fg_color.as_deref().unwrap_or(""),
        bar_hex,
        faces_sig,
        display_title,
        cfg.agent_runtime.show_action_steps,
        cfg.agent_runtime.action_steps_prefix,
        cfg.agent_runtime.action_steps_suffix,
        cfg.agent_runtime.show_parallel_count,
        cfg.agent_runtime.show_parallel_when_single,
        cfg.agent_runtime.parallel_count_prefix,
        cfg.agent_runtime.parallel_count_suffix,
    );

    Some(ArbitrationWinner {
        turn_id: chosen_rec.turn_id,
        agent_id: chosen_rec.agent_id.clone(),
        session_id: chosen_rec.session_id.clone(),
        state_key: chosen_rec.state_key.clone(),
        behavior: chosen_rec.behavior,
        display_title,
        formatted_label,
        elapsed_sec,
        action_steps: chosen_rec.action_steps,
        show_action_steps: cfg.agent_runtime.show_action_steps,
        action_steps_prefix: cfg.agent_runtime.action_steps_prefix.clone(),
        action_steps_suffix: cfg.agent_runtime.action_steps_suffix.clone(),
        show_parallel_count: cfg.agent_runtime.show_parallel_count,
        show_parallel_when_single: cfg.agent_runtime.show_parallel_when_single,
        parallel_count_prefix: cfg.agent_runtime.parallel_count_prefix.clone(),
        parallel_count_suffix: cfg.agent_runtime.parallel_count_suffix.clone(),
        parallel_active_count,
        profile: chosen_profile,
        reason,
        signature,
    })
}

fn resolve_lease_and_renew(snap: &ConnectedDeviceSnapshot) -> (u16, u16) {
    if let Some(ref caps) = snap.caps {
        let min_ms = caps.lease_min_ms.max(3000);
        let max_ms = caps.lease_max_ms.max(min_ms);
        let lease = if caps.lease_default_ms > 0 {
            caps.lease_default_ms.clamp(min_ms, max_ms)
        } else {
            15000u16.clamp(min_ms, max_ms)
        };
        let renew = if caps.renew_default_ms >= 1000 && caps.renew_default_ms < lease {
            caps.renew_default_ms
        } else {
            (lease / 3).max(2000)
        };
        return (lease, renew);
    }
    (15000, 4000)
}

/// 像素画布模式：保留完整 Unicode（含 Emoji），不截断为 BMP 28 B
pub fn format_source_label_with_steps_unicode(
    base_label: &str,
    action_steps: u32,
    show_action_steps: bool,
    steps_prefix: &str,
    steps_suffix: &str,
) -> String {
    let base = base_label.trim();
    let fallback = if base.is_empty() { "Agent" } else { base };
    if !show_action_steps || action_steps == 0 {
        return fallback.to_string();
    }
    format!("{fallback}{steps_prefix}{action_steps}{steps_suffix}")
}

/// 像素画布模式：保留完整 Unicode（含 Emoji）
pub fn format_parallel_chip_text_unicode(
    show_parallel_count: bool,
    show_parallel_when_single: bool,
    prefix: &str,
    suffix: &str,
    parallel_active_count: usize,
) -> Option<String> {
    if !show_parallel_count || parallel_active_count == 0 {
        return None;
    }
    if !show_parallel_when_single && parallel_active_count < 2 {
        return None;
    }
    Some(format!("{prefix}{parallel_active_count}{suffix}"))
}

/// 格式化来源胶囊文本：来源名 + 可选追加执行步数（自定义前缀/后缀，按 UTF-8 字符边界安全截断）
pub fn format_source_label_with_steps(
    base_label: &str,
    action_steps: u32,
    show_action_steps: bool,
    steps_prefix: &str,
    steps_suffix: &str,
    max_bytes: usize,
) -> String {
    let clean_bytes = crate::protocol::ufw1::sanitize_utf8_bmp_bytes(base_label, max_bytes);
    let clean = String::from_utf8(clean_bytes)
        .unwrap_or_default()
        .trim()
        .to_string();
    let fallback = if clean.is_empty() {
        "Agent".to_string()
    } else {
        clean
    };

    if !show_action_steps || action_steps == 0 {
        return fallback;
    }

    let pre = String::from_utf8(crate::protocol::ufw1::sanitize_utf8_bmp_bytes(steps_prefix, 12))
        .unwrap_or_default();
    let suf = String::from_utf8(crate::protocol::ufw1::sanitize_utf8_bmp_bytes(steps_suffix, 12))
        .unwrap_or_default();
    let tail = format!("{pre}{action_steps}{suf}");
    let max_base_bytes = max_bytes.saturating_sub(tail.len());
    let base_bytes = crate::protocol::ufw1::sanitize_utf8_bmp_bytes(&fallback, max_base_bytes);
    let base_trimmed = String::from_utf8(base_bytes)
        .unwrap_or_default()
        .trim_end()
        .to_string();
    format!("{base_trimmed}{tail}")
}

/// 格式化并行数量胶囊文本（如 "#3"；前缀/后缀可自定义，活跃数固定不可改；关闭或未达阈值时不显示）
pub fn format_parallel_chip_text(
    show_parallel_count: bool,
    show_parallel_when_single: bool,
    prefix: &str,
    suffix: &str,
    parallel_active_count: usize,
) -> Option<String> {
    if !show_parallel_count || parallel_active_count == 0 {
        return None;
    }
    if !show_parallel_when_single && parallel_active_count < 2 {
        return None;
    }
    let clean_prefix = String::from_utf8(crate::protocol::ufw1::sanitize_utf8_bmp_bytes(prefix, 12))
        .unwrap_or_default();
    let clean_suffix = String::from_utf8(crate::protocol::ufw1::sanitize_utf8_bmp_bytes(suffix, 12))
        .unwrap_or_default();
    Some(format!("{clean_prefix}{parallel_active_count}{clean_suffix}"))
}

fn format_elapsed_chip_text(elapsed_sec: u32) -> String {
    if elapsed_sec < 60 {
        format!("{elapsed_sec}s")
    } else {
        let mins = (elapsed_sec / 60).min(99);
        format!("{mins}min")
    }
}

fn is_face_available_on_device(wire_id: u32, hw_faces: Option<&HardwareFaceResources>) -> bool {
    // AUTO 与 RANDOM 始终有效
    if wire_id == 0x0000_0000 || wire_id == 0xFFFF_FFFF {
        return true;
    }
    let Some(res) = hw_faces else {
        return true;
    };
    if !res.synced_from_device {
        return true;
    }
    // 自定义表情槽位 0x03000001..=0x03000020：仅当该槽位已上传（存在且 frame_count > 0）时有效
    if (0x0300_0001..=0x0300_0020).contains(&wire_id) {
        return res
            .media_slots
            .iter()
            .any(|s| s.wire_id == wire_id && s.frame_count > 0);
    }
    // 内置表情/图标（0x01xxxxxx / 0x02xxxxxx）：若设备已返回目录则校验存在性
    if ((wire_id >> 24) == 0x01 || (wire_id >> 24) == 0x02) && !res.builtin_faces.is_empty() {
        return res.builtin_faces.iter().any(|f| f.wire_id == wire_id);
    }
    true
}

fn build_status_params(
    win: &ArbitrationWinner,
    source_epoch: u32,
    status_instance_id: u32,
    lease_ms: u16,
    supports_custom_agent: bool,
    supports_bottom_canvas: bool,
    hw_faces: Option<&HardwareFaceResources>,
) -> StatusSetV2Params {
    let state_rule = win.profile.states.get(&win.state_key);

    // 支持完整 wire_id（自定义图片/GIF 槽位 0x03000001..=0x03000020、内置表情 0x01xxxxxx、内置图标 0x02xxxxxx、AUTO 0、RANDOM 0xFFFFFFFF）
    // 同时兼容旧配置短槽位号 1..=32；若目标表情不存在或为空，始终回退 AUTO (0x0000_0000) 保底
    let action_ids: Vec<u32> = match state_rule.and_then(|r| r.face_ids.as_ref()) {
        Some(items) if !items.is_empty() => {
            let mapped: Vec<u32> = items
                .iter()
                .filter_map(|&raw| normalize_face_wire_id(raw))
                .filter(|&wid| is_face_available_on_device(wid, hw_faces))
                .take(16)
                .collect();
            if mapped.is_empty() {
                vec![0x0000_0000]
            } else {
                mapped
            }
        }
        _ => vec![0x0000_0000],
    };

    let bar_hex = state_rule
        .and_then(|r| r.bar_color.as_deref())
        .unwrap_or_else(|| win.behavior.default_bar_hex(&win.state_key));
    let effective_dot_hex = if win.profile.dot_follow_bar_color {
        bar_hex
    } else {
        win.profile.dot_color.as_str()
    };
    let dot_rgb565 = Some(hex_to_rgb565(effective_dot_hex));
    let chip_style = match (
        win.profile.chip_bg_color.as_deref().map(hex_to_rgb565),
        win.profile.chip_fg_color.as_deref().map(hex_to_rgb565),
    ) {
        (Some(bg), Some(fg)) => Some((bg, fg)),
        _ => None,
    };

    let status_bar = Some((hex_to_rgb565(bar_hex), 0u8, 0u8));

    let status_text = match (
        state_rule
            .and_then(|r| r.text_top_color.as_deref())
            .map(hex_to_rgb565),
        state_rule
            .and_then(|r| r.text_bottom_color.as_deref())
            .map(hex_to_rgb565),
    ) {
        (Some(top), Some(bottom)) => Some((top, bottom)),
        _ => None,
    };

    let (custom_title, custom_chips) = if supports_custom_agent || supports_bottom_canvas {
        let title = win.display_title.clone();
        let (c_bg, c_fg) = chip_style.unwrap_or((0x2124, 0xFFFF));
        let timer_bg = win
            .profile
            .timer_chip_bg_color
            .as_deref()
            .map(hex_to_rgb565)
            .unwrap_or(c_bg);
        let timer_fg = win
            .profile
            .timer_chip_fg_color
            .as_deref()
            .map(hex_to_rgb565)
            .unwrap_or(c_fg);
        let parallel_bg = win
            .profile
            .parallel_chip_bg_color
            .as_deref()
            .map(hex_to_rgb565)
            .unwrap_or(c_bg);
        let parallel_fg = win
            .profile
            .parallel_chip_fg_color
            .as_deref()
            .map(hex_to_rgb565)
            .unwrap_or(c_fg);
        let dot_accent = dot_rgb565.unwrap_or_else(|| hex_to_rgb565(bar_hex));
        let clock_accent = if chip_style.is_some() || win.profile.timer_chip_fg_color.is_some() {
            timer_fg
        } else {
            0xA514
        };
        let chip0_text = if supports_bottom_canvas {
            format_source_label_with_steps_unicode(
                &win.profile.label,
                win.action_steps,
                win.show_action_steps,
                &win.action_steps_prefix,
                &win.action_steps_suffix,
            )
        } else {
            format_source_label_with_steps(
                &win.profile.label,
                win.action_steps,
                win.show_action_steps,
                &win.action_steps_prefix,
                &win.action_steps_suffix,
                28,
            )
        };
        let mut chips = vec![
            StatusChipSpec {
                icon_kind: 1, // dot
                bg_rgb565: c_bg,
                fg_rgb565: c_fg,
                accent_rgb565: dot_accent,
                text: chip0_text,
            },
            StatusChipSpec {
                icon_kind: 2, // clock
                bg_rgb565: timer_bg,
                fg_rgb565: timer_fg,
                accent_rgb565: clock_accent,
                text: format_elapsed_chip_text(win.elapsed_sec),
            },
        ];
        let parallel_opt = if supports_bottom_canvas {
            format_parallel_chip_text_unicode(
                win.show_parallel_count,
                win.show_parallel_when_single,
                &win.parallel_count_prefix,
                &win.parallel_count_suffix,
                win.parallel_active_count,
            )
        } else {
            format_parallel_chip_text(
                win.show_parallel_count,
                win.show_parallel_when_single,
                &win.parallel_count_prefix,
                &win.parallel_count_suffix,
                win.parallel_active_count,
            )
        };
        if let Some(parallel_text) = parallel_opt {
            chips.push(StatusChipSpec {
                icon_kind: 0, // none
                bg_rgb565: parallel_bg,
                fg_rgb565: parallel_fg,
                accent_rgb565: parallel_fg,
                text: parallel_text,
            });
        }
        (Some(title), Some(chips))
    } else {
        (None, None)
    };

    let agent_instance_id = stable_agent_instance_id(&win.agent_id, &win.session_id);

    StatusSetV2Params {
        source_epoch,
        status_instance_id,
        agent_instance_id,
        elapsed_sec: win.elapsed_sec,
        lease_ms,
        state_id: win.behavior.to_firmware_state_id(&win.state_key),
        confidence: 100,
        face_repeat: if action_ids.len() > 1 { 1 } else { 0 },
        action_ids,
        source_label: Some(win.formatted_label.clone()),
        source_dot_rgb565: dot_rgb565,
        chip_style,
        status_bar,
        status_text,
        custom_title,
        custom_chips,
    }
}

fn stable_agent_instance_id(agent_id: &str, session_id: &str) -> u32 {
    let mut hash: u32 = 2166136261;
    for b in agent_id.bytes().chain(std::iter::once(b':')).chain(session_id.bytes()) {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    hash.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AgentSourceMode, AgentStateOverride};
    use serde_json::json;

    #[test]
    fn parallel_label_appends_bracket_count_within_16_bytes() {
        assert_eq!(format_source_label_with_parallel("Codex", 1), "Codex");
        assert_eq!(format_source_label_with_parallel("Codex", 3), "Codex [3]");
        assert_eq!(
            format_source_label_with_parallel("VeryLongAgentNameHere", 12),
            "VeryLongAge [12]"
        );
        assert!(format_source_label_with_parallel("VeryLongAgentNameHere", 12).len() <= 16);
    }

    #[test]
    fn tool_finished_does_not_end_turn_and_approval_preempts_working() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        let mut pi_prof = cfg.agent_runtime.agent_profiles.get("codex").unwrap().clone();
        pi_prof.label = "Pi".to_string();
        pi_prof.source_type = Some(AgentSourceType::Local);
        pi_prof.enabled = Some(true);
        cfg.agent_runtime.agent_profiles.insert("pi".to_string(), pi_prof);

        // Pi 执行工具结束不应进入 completed，仍保持 working
        pipe.ingest_fact(
            "tool.observed",
            "pi",
            Some("s1"),
            Some("file"),
            &json!({"phase": "finished", "outcome": "completed"}),
        );
        // Codex 也在 working -> 并行 2 个
        pipe.ingest_fact(
            "tool.observed",
            "codex",
            Some("s2"),
            Some("file"),
            &json!({"phase": "requested"}),
        );

        let now = Instant::now();
        {
            let mut inner = pipe.inner.write().unwrap();
            let win = arbitrate_winner(&mut inner, &cfg, now).expect("should have winner");
            assert_eq!(win.state_key, "working");
            assert_eq!(win.behavior, StateBehavior::Active);
            assert_eq!(win.parallel_active_count, 2);
            assert!(win.formatted_label.ends_with(" [2]"));
        }

        // Pi 触发等待确认 -> 必须立刻抢占
        pipe.ingest_fact(
            "approval.observed",
            "pi",
            Some("s1"),
            Some("file"),
            &json!({"resolved": false}),
        );
        {
            let mut inner = pipe.inner.write().unwrap();
            let win = arbitrate_winner(&mut inner, &cfg, now).expect("should preempt");
            assert_eq!(win.agent_id, "pi");
            assert_eq!(win.state_key, "waiting_confirmation");
            assert_eq!(win.behavior, StateBehavior::Attention);
            assert_eq!(win.formatted_label, "Pi [2]");
        }
    }

    #[test]
    fn fresh_completed_notice_preempts_working_temporarily() {
        let pipe = AgentArbitratorPipeline::new();
        let cfg = DaemonConfig::default();

        pipe.ingest_fact("tool.observed", "codex", Some("s1"), Some("file"), &json!({}));
        pipe.ingest_fact(
            "lifecycle.observed",
            "claude",
            Some("s2"),
            Some("file"),
            &json!({"state": "completed"}),
        );

        let now = Instant::now();
        let mut inner = pipe.inner.write().unwrap();
        let win = arbitrate_winner(&mut inner, &cfg, now).expect("completed should preempt");
        assert_eq!(win.agent_id, "claude");
        assert_eq!(win.state_key, "completed");
        assert_eq!(win.behavior, StateBehavior::Terminal);
    }

    #[test]
    fn working_max_display_seconds_exits_after_timeout_and_resumes_on_refresh() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        if let Some(codex) = cfg.agent_runtime.agent_profiles.get_mut("codex") {
            if let Some(rule) = codex.states.get_mut("working") {
                rule.max_display_seconds = Some(10);
            }
        }

        pipe.ingest_fact(
            "tool.observed",
            "codex",
            Some("s1"),
            Some("file"),
            &json!({"phase": "requested"}),
        );

        let t0 = Instant::now();
        {
            let mut inner = pipe.inner.write().unwrap();
            let mut stale = Vec::new();
            prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(5), &mut stale);
            let win = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(5))
                .expect("within 10s should remain working");
            assert_eq!(win.state_key, "working");
        }

        {
            let mut inner = pipe.inner.write().unwrap();
            let mut stale = Vec::new();
            prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(11), &mut stale);
            assert!(arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(11)).is_none());
            assert_eq!(stale.len(), 1);
        }

        pipe.ingest_fact(
            "tool.observed",
            "codex",
            Some("s1"),
            Some("file"),
            &json!({"phase": "finished", "outcome": "completed"}),
        );
        {
            let mut inner = pipe.inner.write().unwrap();
            let win = arbitrate_winner(&mut inner, &cfg, Instant::now())
                .expect("refresh event should resume working");
            assert_eq!(win.state_key, "working");
        }
    }

    #[test]
    fn assistant_message_silence_infers_completed_when_no_tools_in_flight() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        let mut pi_prof = cfg.agent_runtime.agent_profiles.get("codex").unwrap().clone();
        pi_prof.label = "Pi".to_string();
        pi_prof.source_type = Some(AgentSourceType::Local);
        pi_prof.enabled = Some(true);
        cfg.agent_runtime.agent_profiles.insert("pi".to_string(), pi_prof);

        pipe.ingest_fact(
            "message.observed",
            "pi",
            Some("s1"),
            Some("file"),
            &json!({"role": "assistant"}),
        );

        let t0 = Instant::now();
        let mut inner = pipe.inner.write().unwrap();
        let mut stale = Vec::new();
        prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(1), &mut stale);
        assert_eq!(
            inner.sessions.get(&("pi".to_string(), "s1".to_string())).unwrap().state_key,
            "working"
        );

        prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(4), &mut stale);
        assert_eq!(
            inner.sessions.get(&("pi".to_string(), "s1".to_string())).unwrap().state_key,
            "completed"
        );
    }

    #[test]
    fn latest_active_mode_holds_for_protection_window_and_switches_when_quiet() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        cfg.agent_runtime.parallel_switch_mode = "latest_active".to_string();
        cfg.agent_runtime.parallel_switch_seconds = 10;

        let t0 = Instant::now();
        {
            let mut inner = pipe.inner.write().unwrap();
            inner.sessions.insert(
                ("codex".to_string(), "s1".to_string()),
                SessionRecord {
                    turn_id: 1,
                    agent_id: "codex".to_string(),
                    session_id: "s1".to_string(),
                    source_channel: Some("file".to_string()),
                    state_key: "working".to_string(),
                    behavior: StateBehavior::Active,
                    temp_title_override: None,
                    turn_started_at: t0,
                    state_entered_at: t0,
                    last_activity_at: t0,
                    frozen_elapsed_sec: None,
                    action_steps: 1,
                    in_flight_tools: 1,
                    pending_assistant_silence_at: None,
                },
            );
            let win0 = arbitrate_winner(&mut inner, &cfg, t0).unwrap();
            assert_eq!(win0.agent_id, "codex");

            inner.sessions.insert(
                ("claude".to_string(), "s2".to_string()),
                SessionRecord {
                    turn_id: 2,
                    agent_id: "claude".to_string(),
                    session_id: "s2".to_string(),
                    source_channel: Some("file".to_string()),
                    state_key: "working".to_string(),
                    behavior: StateBehavior::Active,
                    temp_title_override: None,
                    turn_started_at: t0 + Duration::from_secs(3),
                    state_entered_at: t0 + Duration::from_secs(3),
                    last_activity_at: t0 + Duration::from_secs(3),
                    frozen_elapsed_sec: None,
                    action_steps: 1,
                    in_flight_tools: 1,
                    pending_assistant_silence_at: None,
                },
            );
            let win1 = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(3)).unwrap();
            assert_eq!(win1.agent_id, "codex");
            assert_eq!(win1.formatted_label, "Codex [2]");

            inner
                .sessions
                .get_mut(&("codex".to_string(), "s1".to_string()))
                .unwrap()
                .last_activity_at = t0 + Duration::from_secs(7);

            inner
                .sessions
                .get_mut(&("claude".to_string(), "s2".to_string()))
                .unwrap()
                .last_activity_at = t0 + Duration::from_secs(12);
            let win2 = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(12)).unwrap();
            assert_eq!(win2.agent_id, "codex");

            let win3 = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(17)).unwrap();
            assert_eq!(win3.agent_id, "claude");
            assert_eq!(win3.formatted_label, "Claude [2]");
        }
    }

    #[test]
    fn external_source_works_when_local_runtime_disabled_and_ignores_global_override() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        // 关闭本地监控服务总开关，同时开启全局统一配置（仅作用于本地来源）
        cfg.agent_runtime.enabled = false;
        cfg.agent_runtime.global_override.enabled = true;
        cfg.agent_runtime.global_override.dot_color = "#FF0000".to_string();

        let mut ext = cfg.agent_runtime.agent_profiles.get("codex").unwrap().clone();
        ext.source_type = Some(AgentSourceType::External);
        ext.enabled = Some(true);
        ext.mode = AgentSourceMode::Plugin;
        ext.label = "DSH Ext".to_string();
        ext.dot_color = "#00FFAA".to_string();
        ext.dot_follow_bar_color = false;
        // 扩展一个自定义持续活跃状态 building
        ext.states.insert(
            "building".to_string(),
            AgentStateOverride {
                enabled: Some(true),
                behavior: Some(AgentStateBehavior::Active),
                face_ids: Some(vec![0]),
                bar_color: Some("#06B6D4".to_string()),
                text_top_color: None,
                text_bottom_color: None,
                max_display_seconds: Some(0),
                stale_timeout_seconds: Some(300),
                custom_title: Some("编译中".to_string()),
                sound_id: None,
                sound_repeat: None,
            },
        );
        // 关闭 interrupted 状态
        if let Some(inter) = ext.states.get_mut("interrupted") {
            inter.enabled = Some(false);
        }
        cfg.agent_runtime.agent_profiles.insert("dsh-ext".to_string(), ext);

        // 上报未启用状态应被拒绝并返回允许列表
        let rejected = pipe.ingest_external_report(
            &cfg,
            &ExternalReportRequest {
                agent: "dsh-ext".to_string(),
                state: "interrupted".to_string(),
                session_id: Some("s1".to_string()),
                step: Some(true),
                title: None,
                event: None,
                label: None,
                fallback: None,
                behavior: None,
                state_label: None,
            },
        );
        assert!(!rejected.accepted);
        assert_eq!(rejected.reason.as_deref(), Some("state_not_configured"));
        assert!(rejected
            .allowed_states
            .as_ref()
            .unwrap()
            .contains(&"building".to_string()));

        // 已显式禁用的状态即使携带 fallback 也不得绕过用户关闭开关
        let disabled_with_fb = pipe.ingest_external_report(
            &cfg,
            &ExternalReportRequest {
                agent: "dsh-ext".to_string(),
                state: "interrupted".to_string(),
                session_id: Some("s1".to_string()),
                step: Some(true),
                title: None,
                event: None,
                label: None,
                fallback: Some("completed".to_string()),
                behavior: None,
                state_label: None,
            },
        );
        assert!(!disabled_with_fb.accepted);

        // 未定义的扩展状态 asking 携带 fallback=waiting_confirmation 应无缝降级上屏并保留中文语义
        let fallback_ok = pipe.ingest_external_report(
            &cfg,
            &ExternalReportRequest {
                agent: "dsh-ext".to_string(),
                state: "asking".to_string(),
                session_id: Some("s-fb".to_string()),
                step: Some(true),
                title: None,
                event: Some("tool/ask_user".to_string()),
                label: Some("DSH".to_string()),
                fallback: Some("waiting_confirmation".to_string()),
                behavior: Some("attention".to_string()),
                state_label: Some("等待回复".to_string()),
            },
        );
        assert!(fallback_ok.accepted);
        assert!(fallback_ok.fallback_used);
        assert_eq!(fallback_ok.requested_state.as_deref(), Some("asking"));
        assert_eq!(fallback_ok.state, "waiting_confirmation");
        assert_eq!(fallback_ok.state_label.as_deref(), Some("等待回复"));
        assert_eq!(fallback_ok.behavior.as_deref(), Some("attention"));
        let _ = pipe.clear_external_session("dsh-ext", Some("s-fb"));

        // 上报自定义活跃状态 building -> 应独立生效且不受全局覆盖颜色影响
        let accepted = pipe.ingest_external_report(
            &cfg,
            &ExternalReportRequest {
                agent: "dsh-ext".to_string(),
                state: "building".to_string(),
                session_id: Some("s1".to_string()),
                step: Some(true),
                title: None,
                event: Some("tool/call".to_string()),
                label: None,
                fallback: Some("working".to_string()),
                behavior: None,
                state_label: None,
            },
        );
        assert!(accepted.accepted);
        assert!(!accepted.fallback_used);
        assert_eq!(accepted.state, "building");
        assert_eq!(accepted.state_label.as_deref(), Some("编译中"));

        // 切回 working 保持连续轮次并步数递增
        let step2 = pipe.ingest_external_report(
            &cfg,
            &ExternalReportRequest {
                agent: "dsh-ext".to_string(),
                state: "working".to_string(),
                session_id: Some("s1".to_string()),
                step: Some(true),
                title: None,
                event: None,
                label: None,
                fallback: None,
                behavior: None,
                state_label: None,
            },
        );
        assert!(step2.accepted);

        let now = Instant::now();
        let mut inner = pipe.inner.write().unwrap();
        let win = arbitrate_winner(&mut inner, &cfg, now)
            .expect("external source should still push when local runtime is disabled");
        assert_eq!(win.agent_id, "dsh-ext");
        assert_eq!(win.action_steps, 2);
        // 未被 global_override 的 #FF0000 覆盖
        assert_eq!(win.profile.dot_color, "#00FFAA");
    }

    fn make_test_winner(
        turn_id: u64,
        agent_id: &str,
        session_id: &str,
        state_key: &str,
        behavior: StateBehavior,
    ) -> ArbitrationWinner {
        let cfg = DaemonConfig::default();
        let profile = cfg.agent_runtime.agent_profiles.get("codex").unwrap().clone();
        ArbitrationWinner {
            turn_id,
            agent_id: agent_id.to_string(),
            session_id: session_id.to_string(),
            state_key: state_key.to_string(),
            behavior,
            display_title: state_key.to_string(),
            formatted_label: "DSH".to_string(),
            elapsed_sec: 1,
            action_steps: 1,
            show_action_steps: true,
            action_steps_prefix: " [".to_string(),
            action_steps_suffix: "]".to_string(),
            show_parallel_count: true,
            show_parallel_when_single: false,
            parallel_count_prefix: "#".to_string(),
            parallel_count_suffix: "".to_string(),
            parallel_active_count: 1,
            profile,
            reason: "test".to_string(),
            signature: format!("{agent_id}:{session_id}:{state_key}"),
        }
    }

    #[test]
    fn active_state_buzzer_dedups_within_same_turn_but_attention_always_buzzes() {
        let mut inner = PipelineInner::new();

        let thinking_t1 = make_test_winner(10, "dsh-plugin", "s1", "thinking", StateBehavior::Active);
        let tool_t1 = make_test_winner(10, "dsh-plugin", "s1", "tool_running", StateBehavior::Active);
        let approval_t1 = make_test_winner(10, "dsh-plugin", "s1", "waiting_confirmation", StateBehavior::Attention);
        let plan_t1 = make_test_winner(10, "dsh-plugin", "s1", "plan_review", StateBehavior::Attention);

        // 第 10 轮首次进入 thinking 与 tool_running 各允许响 1 次
        assert!(should_trigger_buzzer(&mut inner, &thinking_t1, true));
        assert!(should_trigger_buzzer(&mut inner, &tool_t1, true));
        // 同一轮次内在 thinking <-> tool_running 间再次来回切态，不得重复响
        assert!(!should_trigger_buzzer(&mut inner, &thinking_t1, true));
        assert!(!should_trigger_buzzer(&mut inner, &tool_t1, true));

        // 切入 attention（授权 / 方案审查）必须立即响，且每次重新进入都响
        assert!(should_trigger_buzzer(&mut inner, &approval_t1, true));
        assert!(should_trigger_buzzer(&mut inner, &plan_t1, true));
        assert!(should_trigger_buzzer(&mut inner, &approval_t1, true));

        // 开启新轮次（turn_id = 11）后，active 状态重新允许首次响铃
        let thinking_t2 = make_test_winner(11, "dsh-plugin", "s1", "thinking", StateBehavior::Active);
        assert!(should_trigger_buzzer(&mut inner, &thinking_t2, true));
    }

    #[test]
    fn active_substate_anti_flicker_holds_briefly_without_blocking_attention_or_terminal() {
        let mut inner = PipelineInner::new();
        let t0 = Instant::now();

        let thinking = make_test_winner(1, "dsh-plugin", "s1", "thinking", StateBehavior::Active);
        let tool = make_test_winner(1, "dsh-plugin", "s1", "tool_running", StateBehavior::Active);
        let approval = make_test_winner(1, "dsh-plugin", "s1", "waiting_confirmation", StateBehavior::Attention);
        let completed = make_test_winner(1, "dsh-plugin", "s1", "completed", StateBehavior::Terminal);

        // 首次推送不延迟
        assert!(!should_hold_active_substate_push(&inner, &thinking, t0));
        inner.last_pushed_target = Some(("dsh-plugin".to_string(), "s1".to_string(), StateBehavior::Active));
        inner.last_active_substate_push_at = Some(t0);

        // 300ms 内同会话 active -> active 切换应合并暂缓
        assert!(should_hold_active_substate_push(
            &inner,
            &tool,
            t0 + Duration::from_millis(300)
        ));
        // 超过 1s 窗口后放行
        assert!(!should_hold_active_substate_push(
            &inner,
            &tool,
            t0 + Duration::from_millis(1050)
        ));
        // 高优 attention 与终态在 300ms 内也必须零延迟放行
        assert!(!should_hold_active_substate_push(
            &inner,
            &approval,
            t0 + Duration::from_millis(300)
        ));
        assert!(!should_hold_active_substate_push(
            &inner,
            &completed,
            t0 + Duration::from_millis(300)
        ));
    }
}
