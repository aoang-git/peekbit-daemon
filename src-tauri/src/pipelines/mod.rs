//! 多会话状态机、多 Agent 动态优先级仲裁与 0x60 STATUS_SET v2 设备推送管线
//!
//! 设计要点：
//! 1. 按 (agent_id, session_id) 独立维护回合状态与连续计时；单次 tool.observed 结束保持 working，不误判为回合完成。
//! 2. 5 级动态优先级：P0 waiting_confirmation > P1 突发 failed > P2 突发 completed/interrupted > P3 working > P4 空闲回时钟。
//! 3. 同级多并行采用防抖驻留 + 慢速轮播（waiting_confirmation 6s / working 10s），多任务并行时在来源名后自动追加 " [N]"（严守 1..16 B ASCII 上限）。
//! 4. 长稳防僵尸：working 静默 5 分钟自动退场，waiting_confirmation 静默 30 分钟自动退场。

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::alerts::{AlertsEngine, BuzzerTriggerResult};
use crate::config::{AgentProfileConfig, AgentSourceMode, DaemonConfig};
use crate::device::{ConnectedDeviceSnapshot, DeviceManager, HardwareFaceResources};
use crate::ingress::AgentIngressManager;
use crate::protocol::ufw1::{
    hex_to_rgb565, normalize_face_wire_id, StatusChipSpec, StatusSetV2Params,
    FEATURE_BOTTOM_CANVAS, FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM,
};

const WORKING_STALE_TIMEOUT: Duration = Duration::from_secs(300);
const APPROVAL_STALE_TIMEOUT: Duration = Duration::from_secs(1800);
const ASSISTANT_SILENCE_COMPLETE_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentDisplayState {
    Working,
    WaitingConfirmation,
    Completed,
    Failed,
    Interrupted,
    Idle,
}

impl AgentDisplayState {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::WaitingConfirmation => "waiting_confirmation",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Idle => "idle",
        }
    }

    pub fn as_zh_label(self) -> &'static str {
        match self {
            Self::Working => "工作中",
            Self::WaitingConfirmation => "等待确认",
            Self::Completed => "已完成",
            Self::Failed => "执行失败",
            Self::Interrupted => "已中断",
            Self::Idle => "空闲",
        }
    }

    /// 固件 0x60 STATUS_SET v2 状态枚举映射
    pub fn to_firmware_state_id(self) -> u8 {
        match self {
            Self::Working => 1,
            Self::WaitingConfirmation => 2,
            Self::Completed => 3,
            Self::Failed => 4,
            Self::Interrupted => 5,
            Self::Idle => 9,
        }
    }

    fn priority_tier(self) -> u8 {
        match self {
            Self::WaitingConfirmation => 4,
            Self::Failed => 3,
            Self::Completed | Self::Interrupted => 2,
            Self::Working => 1,
            Self::Idle => 0,
        }
    }

    fn is_active_parallel(self) -> bool {
        matches!(self, Self::Working | Self::WaitingConfirmation)
    }

    fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Interrupted)
    }

    fn default_max_display_sec(self) -> u32 {
        match self {
            Self::Completed => 10,
            Self::Failed => 15,
            Self::Interrupted => 10,
            _ => 0,
        }
    }

    fn default_stale_timeout_sec(self) -> u32 {
        match self {
            Self::Working => WORKING_STALE_TIMEOUT.as_secs() as u32,
            Self::WaitingConfirmation => APPROVAL_STALE_TIMEOUT.as_secs() as u32,
            _ => 0,
        }
    }

    fn default_bar_hex(self) -> &'static str {
        match self {
            Self::Working => "#38BDF8",
            Self::WaitingConfirmation => "#F5A524",
            Self::Completed => "#2FBF71",
            Self::Failed => "#EF4444",
            Self::Interrupted => "#A855F7",
            Self::Idle => "#38BDF8",
        }
    }
}

#[derive(Debug, Clone)]
struct SessionRecord {
    turn_id: u64,
    agent_id: String,
    session_id: String,
    source_channel: Option<String>,
    state: AgentDisplayState,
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
    state: AgentDisplayState,
    base_label: String,
    formatted_label: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompletedTurnRecord {
    turn_id: u64,
    agent_id: String,
    state: AgentDisplayState,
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
    last_buzzer_state: Option<(String, String, &'static str)>,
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
            last_buzzer_state: None,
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

    /// SSE 收到 `gap` 或断开时清空瞬态会话
    pub fn reset_sessions(&self) {
        if let Ok(mut inner) = self.inner.write() {
            inner.sessions.clear();
            inner.current_winner = None;
            inner.current_winner_since = None;
        }
    }

    /// 消费一条来自 Agent_Status_Runtime 的标准事实并更新单会话回合状态机
    pub fn ingest_fact(
        &self,
        kind: &str,
        agent_id: &str,
        session_id: Option<&str>,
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

        let channel = payload
            .get("channel")
            .or_else(|| payload.get("sourceChannel"))
            .or_else(|| payload.get("mode"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_lowercase());

        let Some(next_state) = classify_turn_state(kind, payload) else {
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
            && next_state == AgentDisplayState::Working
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
                    let prev_state = rec.state;
                    rec.last_activity_at = now;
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
                            if next_state.is_terminal() || next_state == AgentDisplayState::Idle {
                                rec.in_flight_tools = 0;
                                rec.pending_assistant_silence_at = None;
                            }
                        }
                    }

                    // 从空闲/终态重新进入工作或等待确认时，开启新回合计时与新轮次 ID
                    if next_state.is_active_parallel() && !prev_state.is_active_parallel() {
                        rec.turn_id = candidate_turn_id;
                        allocated_turn_id = Some(candidate_turn_id);
                        rec.turn_started_at = now;
                        rec.frozen_elapsed_sec = None;
                        rec.action_steps = 1;
                    }

                    if next_state != prev_state {
                        // 从活跃态退出到非活跃态时，归档本回合为独立历史记录
                        if prev_state.is_active_parallel() && !next_state.is_active_parallel() {
                            let final_state = if next_state == AgentDisplayState::Idle {
                                AgentDisplayState::Completed
                            } else {
                                next_state
                            };
                            archived_turn = Some(CompletedTurnRecord {
                                turn_id: rec.turn_id,
                                agent_id: rec.agent_id.clone(),
                                state: final_state,
                                action_steps: rec.action_steps.max(1),
                                elapsed_sec: rec.elapsed_sec(now),
                            });
                        }
                        if next_state.is_terminal() {
                            rec.frozen_elapsed_sec = Some(rec.elapsed_sec(now));
                        } else if next_state == AgentDisplayState::Idle {
                            rec.frozen_elapsed_sec = None;
                        }
                        rec.state = next_state;
                        rec.state_entered_at = now;
                    }
                }
                None => {
                    let frozen = if next_state.is_terminal() {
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
                            state: next_state,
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
            .filter(|rec| rec.state.is_active_parallel())
            .collect();
        active_records.sort_by(|a, b| b.last_activity_at.cmp(&a.last_activity_at));

        let mut out: Vec<WorkspaceSessionItem> = Vec::with_capacity(20);
        for rec in active_records.into_iter().take(20) {
            out.push(WorkspaceSessionItem {
                turn_id: rec.turn_id,
                agent_id: rec.agent_id.clone(),
                label: resolve_label(&rec.agent_id),
                state: rec.state.as_key().to_string(),
                state_label: rec.state.as_zh_label().to_string(),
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
            out.push(WorkspaceSessionItem {
                turn_id: done.turn_id,
                agent_id: done.agent_id.clone(),
                label: resolve_label(&done.agent_id),
                state: done.state.as_key().to_string(),
                state_label: done.state.as_zh_label().to_string(),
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
            state: winner.state.as_key().to_string(),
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
                            inner.last_push_at = Some(now);
                            inner.device_has_active_status = true;
                            let state_tuple = (
                                win.agent_id.clone(),
                                win.session_id.clone(),
                                win.state.as_key(),
                            );
                            if is_meaningful_change
                                && inner.last_buzzer_state.as_ref() != Some(&state_tuple)
                            {
                                inner.last_buzzer_state = Some(state_tuple);
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if should_beep {
                            let st_rule = win.profile.states.get(win.state.as_key());
                            let sound_id = st_rule.and_then(|r| r.sound_id.as_deref());
                            let sound_repeat = st_rule.and_then(|r| r.sound_repeat);
                            match alerts.trigger_agent_state_sound(
                                cfg,
                                device,
                                supports_buzzer,
                                win.state.as_key(),
                                sound_id,
                                sound_repeat,
                            ) {
                                BuzzerTriggerResult::Played { sound_id, repeat } => {
                                    ingress.record_push_log(
                                        Some(win.agent_id.clone()),
                                        "BUZZER_PLAY",
                                        format!(
                                            "播放「{}」状态提示音 ({sound_id} ×{repeat})",
                                            win.state.as_zh_label()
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
                                            win.state.as_zh_label()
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
                                            win.state.as_zh_label()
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
                            let preview = format!(
                                "label=\"{}\" state={}({}) elapsed={}s parallel={} reason={}",
                                win.formatted_label,
                                win.state.as_key(),
                                win.state.to_firmware_state_id(),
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
                                    win.state.as_zh_label(),
                                    win.reason
                                ),
                                Some(preview),
                            );
                        }
                    }
                    Err(e) => {
                        if is_meaningful_change {
                            ingress.push_log(
                                "push",
                                "error",
                                Some(win.agent_id.clone()),
                                "STATUS_SET_ERR",
                                format!("推送设备状态失败: {e}"),
                                Some(format!(
                                    "label=\"{}\" state_id={}",
                                    win.formatted_label,
                                    win.state.to_firmware_state_id()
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
                        inner.last_buzzer_state = None;
                        inner.last_push_at = None;
                        Some((inner.source_epoch, inner.status_instance_id))
                    } else {
                        inner.last_buzzer_state = None;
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
    agent_id: String,
    session_id: String,
    state: AgentDisplayState,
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

/// 严格按回合语义分类事实：单次 tool.observed 结束不视为整轮 completed
fn classify_turn_state(kind: &str, payload: &Value) -> Option<AgentDisplayState> {
    match kind {
        "tool.observed" => {
            // 无论 requested 还是 finished，工具调用属于进行中的回合
            Some(AgentDisplayState::Working)
        }
        "input.observed" => Some(AgentDisplayState::Working),
        "approval.observed" => {
            let resolved = payload
                .get("resolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if resolved {
                Some(AgentDisplayState::Working)
            } else {
                Some(AgentDisplayState::WaitingConfirmation)
            }
        }
        "message.observed" => {
            let is_final = payload
                .get("final")
                .or_else(|| payload.get("isFinal"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if is_final {
                return Some(AgentDisplayState::Completed);
            }
            if let Some(outcome) = payload.get("outcome").and_then(|v| v.as_str()) {
                match outcome.trim().to_lowercase().as_str() {
                    "failed" | "error" => return Some(AgentDisplayState::Failed),
                    "interrupted" | "aborted" | "cancelled" | "canceled" => {
                        return Some(AgentDisplayState::Interrupted);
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
                        return Some(AgentDisplayState::Completed);
                    }
                    "aborted" | "cancelled" | "canceled" | "interrupted" => {
                        return Some(AgentDisplayState::Interrupted);
                    }
                    "error" | "failed" => return Some(AgentDisplayState::Failed),
                    _ => {}
                }
            }
            Some(AgentDisplayState::Working)
        }
        "lifecycle.observed" | "state.reported" => {
            for key in ["state", "status", "phase", "lifecycle", "outcome"] {
                if let Some(raw) = payload.get(key).and_then(|v| v.as_str()) {
                    if let Some(st) = parse_display_state(raw) {
                        return Some(st);
                    }
                }
            }
            None
        }
        "session.observed" => Some(AgentDisplayState::Idle),
        _ => None,
    }
}

fn parse_display_state(raw: &str) -> Option<AgentDisplayState> {
    match raw.trim().to_lowercase().as_str() {
        "working" | "running" | "busy" | "thinking" | "streaming" | "executing" | "started"
        | "in_progress" => Some(AgentDisplayState::Working),
        "waiting_confirmation" | "waiting_approval" | "needs_approval" | "approval"
        | "awaiting_approval" | "confirm" | "confirmation" => {
            Some(AgentDisplayState::WaitingConfirmation)
        }
        "completed" | "complete" | "done" | "finished" | "success" | "succeeded" => {
            Some(AgentDisplayState::Completed)
        }
        "failed" | "fail" | "error" | "errored" | "crashed" => Some(AgentDisplayState::Failed),
        "interrupted" | "cancelled" | "canceled" | "aborted" | "stopped" => {
            Some(AgentDisplayState::Interrupted)
        }
        "idle" | "waiting" | "standby" | "ready" => Some(AgentDisplayState::Idle),
        _ => None,
    }
}

fn resolve_state_max_display_sec(
    cfg: &DaemonConfig,
    agent_id: &str,
    state: AgentDisplayState,
) -> u32 {
    if cfg.agent_runtime.global_override.enabled {
        if let Some(rule) = cfg.agent_runtime.global_override.states.get(state.as_key()) {
            if let Some(sec) = rule.max_display_seconds {
                return sec;
            }
        }
        return state.default_max_display_sec();
    }
    if let Some(profile) = cfg.agent_runtime.agent_profiles.get(agent_id) {
        if let Some(rule) = profile.states.get(state.as_key()) {
            if let Some(sec) = rule.max_display_seconds {
                return sec;
            }
        }
    }
    if let Some(ref rules) = cfg.agent_runtime.state_rules {
        if let Some(rule) = rules.get(state.as_key()) {
            if let Some(sec) = rule.max_display_seconds {
                return sec;
            }
        }
    }
    state.default_max_display_sec()
}

fn resolve_state_stale_timeout_sec(
    cfg: &DaemonConfig,
    agent_id: &str,
    state: AgentDisplayState,
) -> u32 {
    if cfg.agent_runtime.global_override.enabled {
        if let Some(rule) = cfg.agent_runtime.global_override.states.get(state.as_key()) {
            if let Some(sec) = rule.stale_timeout_seconds {
                return sec;
            }
        }
        return state.default_stale_timeout_sec();
    }
    if let Some(profile) = cfg.agent_runtime.agent_profiles.get(agent_id) {
        if let Some(rule) = profile.states.get(state.as_key()) {
            if let Some(sec) = rule.stale_timeout_seconds {
                return sec;
            }
        }
    }
    state.default_stale_timeout_sec()
}

fn summarize_agent_card_states(
    sessions: &BTreeMap<(String, String), SessionRecord>,
) -> BTreeMap<String, (&'static str, u32)> {
    let mut best: BTreeMap<String, (AgentDisplayState, u32)> = BTreeMap::new();
    for rec in sessions.values() {
        let active_inc = u32::from(rec.state.is_active_parallel());
        best.entry(rec.agent_id.clone())
            .and_modify(|(cur_state, active_cnt)| {
                *active_cnt = active_cnt.saturating_add(active_inc);
                if rec.state.priority_tier() > cur_state.priority_tier() {
                    *cur_state = rec.state;
                }
            })
            .or_insert((rec.state, active_inc));
    }
    best.into_iter()
        .map(|(k, (st, cnt))| (k, (st.as_key(), cnt)))
        .collect()
}

fn prune_sessions(
    sessions: &mut BTreeMap<(String, String), SessionRecord>,
    cfg: &DaemonConfig,
    now: Instant,
    stale_events: &mut Vec<(String, String)>,
) {
    for rec in sessions.values_mut() {
        if rec.state == AgentDisplayState::Idle {
            continue;
        }

        // 1) 文件消息静默推断：无在途工具且最近为 assistant 回复，静默 3s 自动判为已完成
        if rec.state == AgentDisplayState::Working && rec.in_flight_tools == 0 {
            if let Some(msg_at) = rec.pending_assistant_silence_at {
                if now.saturating_duration_since(msg_at) >= ASSISTANT_SILENCE_COMPLETE_DELAY {
                    rec.frozen_elapsed_sec = Some(rec.elapsed_sec(now));
                    rec.state = AgentDisplayState::Completed;
                    rec.state_entered_at = now;
                    rec.pending_assistant_silence_at = None;
                    continue;
                }
            }
        }

        // 2) 双参数同时生效：
        //    - maxDisplaySeconds (>0): 从进入该状态起算，最长显示 N 秒
        //    - staleTimeoutSeconds (>0): 从最近一次收到事件起算，连续 M 秒无新事件判定超时
        let max_display_sec = resolve_state_max_display_sec(cfg, &rec.agent_id, rec.state);
        let stale_timeout_sec = resolve_state_stale_timeout_sec(cfg, &rec.agent_id, rec.state);

        let hit_max_display = max_display_sec > 0
            && now.saturating_duration_since(rec.state_entered_at)
                >= Duration::from_secs(max_display_sec as u64);
        let hit_stale_timeout = stale_timeout_sec > 0
            && now.saturating_duration_since(rec.last_activity_at)
                >= Duration::from_secs(stale_timeout_sec as u64);

        if hit_max_display || hit_stale_timeout {
            let prev_label = rec.state.as_zh_label();
            let was_terminal = rec.state.is_terminal();
            rec.state = AgentDisplayState::Idle;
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
        rec.state != AgentDisplayState::Idle
            || now.saturating_duration_since(rec.last_activity_at) < Duration::from_secs(3600)
    });
}

fn mode_accepts_session(mode: &AgentSourceMode, source_channel: Option<&str>) -> bool {
    match mode {
        AgentSourceMode::Off => false,
        AgentSourceMode::Hybrid => true,
        AgentSourceMode::File => match source_channel {
            Some(ch) if ch == "plugin" || ch == "hook" => false,
            _ => true,
        },
        AgentSourceMode::Plugin => match source_channel {
            Some(ch) if ch == "file" || ch == "log" => false,
            _ => true,
        },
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
    if !cfg.agent_runtime.enabled {
        inner.current_winner = None;
        inner.current_winner_since = None;
        return None;
    }

    // 收集所有启用的有效候选会话
    let mut candidates: Vec<(&SessionRecord, AgentProfileConfig)> = Vec::new();
    for rec in inner.sessions.values() {
        if rec.state == AgentDisplayState::Idle {
            continue;
        }
        let Some(profile) = cfg.agent_runtime.agent_profiles.get(&rec.agent_id) else {
            continue;
        };
        if !mode_accepts_session(&profile.mode, rec.source_channel.as_deref()) {
            continue;
        }
        candidates.push((rec, profile.clone()));
    }

    if candidates.is_empty() {
        inner.current_winner = None;
        inner.current_winner_since = None;
        return None;
    }

    let parallel_active_count = candidates
        .iter()
        .filter(|(rec, _)| rec.state.is_active_parallel())
        .count();

    let max_tier = candidates
        .iter()
        .map(|(rec, _)| rec.state.priority_tier())
        .max()
        .unwrap_or(0);

    let mut top_candidates: Vec<(&SessionRecord, AgentProfileConfig)> = candidates
        .into_iter()
        .filter(|(rec, _)| rec.state.priority_tier() == max_tier)
        .collect();

    top_candidates.sort_by(|(a, _), (b, _)| {
        a.agent_id
            .cmp(&b.agent_id)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    let switch_window = Duration::from_secs(cfg.agent_runtime.parallel_switch_seconds.clamp(1, 300) as u64);
    let is_latest_active_mode = cfg.agent_runtime.parallel_switch_mode == "latest_active";

    let (chosen_rec, chosen_profile, reason) = if top_candidates.len() == 1 {
        let (rec, prof) = top_candidates.remove(0);
        let rsn = match rec.state {
            AgentDisplayState::WaitingConfirmation => "高优抢占 · 等待确认".to_string(),
            AgentDisplayState::Failed => "突发异常提示".to_string(),
            AgentDisplayState::Completed | AgentDisplayState::Interrupted => {
                "突发终态提示".to_string()
            }
            _ => "单任务运行".to_string(),
        };
        (rec, prof, rsn)
    } else if is_latest_active_mode {
        // 模式 2：最新活跃优先（带全局保护时间）
        // 当前显示的 A 若在保护时间内有动作，则不断刷新保护期，B 有动作也不切走；
        // 当 A 超过保护时间无新动作时，若存在比 A 更晚有动作的 B，则切到最近活跃的那个。
        let cur_idx = inner.current_winner.as_ref().and_then(|cur| {
            top_candidates
                .iter()
                .position(|(r, _)| r.agent_id == cur.agent_id && r.session_id == cur.session_id)
        });

        let newest_idx = top_candidates
            .iter()
            .enumerate()
            .max_by_key(|(_, (r, _))| r.last_activity_at)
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
        let (rec, prof) = top_candidates.remove(idx);
        (rec, prof, rsn)
    } else {
        // 模式 1：固定时间切换（顺序轮播）
        let cur_idx = inner.current_winner.as_ref().and_then(|cur| {
            top_candidates
                .iter()
                .position(|(r, _)| r.agent_id == cur.agent_id && r.session_id == cur.session_id)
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
        let (rec, prof) = top_candidates.remove(idx);
        (rec, prof, rsn)
    };

    // 若启用全局统一配置，覆盖颜色样式、状态播放列表、状态提示音与时长，保留各 Agent 自身来源名与监测模式
    let mut chosen_profile = chosen_profile;
    if cfg.agent_runtime.global_override.enabled {
        let go = &cfg.agent_runtime.global_override;
        chosen_profile.dot_color = go.dot_color.clone();
        chosen_profile.dot_follow_bar_color = go.dot_follow_bar_color;
        chosen_profile.chip_bg_color = go.chip_bg_color.clone();
        chosen_profile.chip_fg_color = go.chip_fg_color.clone();
        chosen_profile.states = go.states.clone();
    }

    let formatted_label =
        format_source_label_with_parallel(&chosen_profile.label, parallel_active_count);
    let elapsed_sec = chosen_rec.elapsed_sec(now);

    let next_key = ActiveDisplayKey {
        agent_id: chosen_rec.agent_id.clone(),
        session_id: chosen_rec.session_id.clone(),
        state: chosen_rec.state,
        base_label: chosen_profile.label.clone(),
        formatted_label: formatted_label.clone(),
    };

    let winner_switched = inner.current_winner.as_ref() != Some(&next_key);
    if winner_switched {
        inner.current_winner = Some(next_key);
        inner.current_winner_since = Some(now);
    }

    let state_override = chosen_profile.states.get(chosen_rec.state.as_key());
    let bar_hex = state_override
        .and_then(|o| o.bar_color.as_deref())
        .unwrap_or_else(|| chosen_rec.state.default_bar_hex());
    let faces_sig = state_override
        .and_then(|o| o.face_ids.as_ref())
        .map(|v| format!("{v:?}"))
        .unwrap_or_else(|| "auto".to_string());

    let effective_dot_hex = if chosen_profile.dot_follow_bar_color {
        bar_hex
    } else {
        chosen_profile.dot_color.as_str()
    };
    let custom_title_sig = state_override
        .and_then(|o| o.custom_title.as_deref())
        .unwrap_or("");
    let signature = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        chosen_rec.agent_id,
        chosen_rec.session_id,
        chosen_rec.state.as_key(),
        formatted_label,
        effective_dot_hex,
        chosen_profile.chip_bg_color.as_deref().unwrap_or(""),
        chosen_profile.chip_fg_color.as_deref().unwrap_or(""),
        bar_hex,
        faces_sig,
        custom_title_sig,
        cfg.agent_runtime.show_action_steps,
        cfg.agent_runtime.action_steps_prefix,
        cfg.agent_runtime.action_steps_suffix,
        cfg.agent_runtime.show_parallel_count,
        cfg.agent_runtime.show_parallel_when_single,
        cfg.agent_runtime.parallel_count_prefix,
        cfg.agent_runtime.parallel_count_suffix,
    );

    Some(ArbitrationWinner {
        agent_id: chosen_rec.agent_id.clone(),
        session_id: chosen_rec.session_id.clone(),
        state: chosen_rec.state,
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
    let state_rule = win.profile.states.get(win.state.as_key());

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
        .unwrap_or_else(|| win.state.default_bar_hex());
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
        let title = state_rule
            .and_then(|r| r.custom_title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| win.state.as_zh_label())
            .to_string();
        let (c_bg, c_fg) = chip_style.unwrap_or((0x2124, 0xFFFF));
        let dot_accent = dot_rgb565.unwrap_or_else(|| hex_to_rgb565(bar_hex));
        let clock_accent = if chip_style.is_some() { c_fg } else { 0xA514 };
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
                bg_rgb565: c_bg,
                fg_rgb565: c_fg,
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
                bg_rgb565: c_bg,
                fg_rgb565: c_fg,
                accent_rgb565: c_fg,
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
        state_id: win.state.to_firmware_state_id(),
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
        pi_prof.mode = AgentSourceMode::File;
        cfg.agent_runtime.agent_profiles.insert("pi".to_string(), pi_prof);

        // Pi 执行工具结束不应进入 completed，仍保持 working
        pipe.ingest_fact(
            "tool.observed",
            "pi",
            Some("s1"),
            &json!({"phase": "finished", "outcome": "completed"}),
        );
        // Codex 也在 working -> 并行 2 个
        pipe.ingest_fact("tool.observed", "codex", Some("s2"), &json!({"phase": "requested"}));

        let now = Instant::now();
        {
            let mut inner = pipe.inner.write().unwrap();
            let win = arbitrate_winner(&mut inner, &cfg, now).expect("should have winner");
            assert_eq!(win.state, AgentDisplayState::Working);
            assert_eq!(win.parallel_active_count, 2);
            assert!(win.formatted_label.ends_with(" [2]"));
        }

        // Pi 触发等待确认 -> 必须立刻抢占
        pipe.ingest_fact("approval.observed", "pi", Some("s1"), &json!({"resolved": false}));
        {
            let mut inner = pipe.inner.write().unwrap();
            let win = arbitrate_winner(&mut inner, &cfg, now).expect("should preempt");
            assert_eq!(win.agent_id, "pi");
            assert_eq!(win.state, AgentDisplayState::WaitingConfirmation);
            assert_eq!(win.formatted_label, "Pi [2]");
        }
    }

    #[test]
    fn fresh_completed_notice_preempts_working_temporarily() {
        let pipe = AgentArbitratorPipeline::new();
        let cfg = DaemonConfig::default();

        pipe.ingest_fact("tool.observed", "codex", Some("s1"), &json!({}));
        pipe.ingest_fact(
            "lifecycle.observed",
            "claude",
            Some("s2"),
            &json!({"state": "completed"}),
        );

        let now = Instant::now();
        let mut inner = pipe.inner.write().unwrap();
        let win = arbitrate_winner(&mut inner, &cfg, now).expect("completed should preempt");
        assert_eq!(win.agent_id, "claude");
        assert_eq!(win.state, AgentDisplayState::Completed);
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
            &json!({"phase": "requested"}),
        );

        let t0 = Instant::now();
        // 5 秒时仍在 10 秒窗口内，保持 working
        {
            let mut inner = pipe.inner.write().unwrap();
            let mut stale = Vec::new();
            prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(5), &mut stale);
            let win = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(5))
                .expect("within 10s should remain working");
            assert_eq!(win.state, AgentDisplayState::Working);
        }

        // 11 秒无刷新 -> 退出显示
        {
            let mut inner = pipe.inner.write().unwrap();
            let mut stale = Vec::new();
            prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(11), &mut stale);
            assert!(arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(11)).is_none());
            assert_eq!(stale.len(), 1);
        }

        // 后续工具事件刷新 -> 恢复显示 working
        pipe.ingest_fact(
            "tool.observed",
            "codex",
            Some("s1"),
            &json!({"phase": "finished", "outcome": "completed"}),
        );
        {
            let mut inner = pipe.inner.write().unwrap();
            let win = arbitrate_winner(&mut inner, &cfg, Instant::now())
                .expect("refresh event should resume working");
            assert_eq!(win.state, AgentDisplayState::Working);
        }
    }

    #[test]
    fn assistant_message_silence_infers_completed_when_no_tools_in_flight() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        if let Some(pi) = cfg.agent_runtime.agent_profiles.get_mut("pi") {
            pi.mode = AgentSourceMode::File;
        }

        pipe.ingest_fact(
            "message.observed",
            "pi",
            Some("s1"),
            &json!({"role": "assistant"}),
        );

        let t0 = Instant::now();
        let mut inner = pipe.inner.write().unwrap();
        let mut stale = Vec::new();
        // 1 秒时尚未静默满 3 秒，保持 working
        prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(1), &mut stale);
        assert_eq!(
            inner.sessions.get(&("pi".to_string(), "s1".to_string())).unwrap().state,
            AgentDisplayState::Working
        );

        // 4 秒后无后续工具 -> 推断为 completed
        prune_sessions(&mut inner.sessions, &cfg, t0 + Duration::from_secs(4), &mut stale);
        assert_eq!(
            inner.sessions.get(&("pi".to_string(), "s1".to_string())).unwrap().state,
            AgentDisplayState::Completed
        );
    }

    #[test]
    fn latest_active_mode_holds_for_protection_window_and_switches_when_quiet() {
        let pipe = AgentArbitratorPipeline::new();
        let mut cfg = DaemonConfig::default();
        cfg.agent_runtime.parallel_switch_mode = "latest_active".to_string();
        cfg.agent_runtime.parallel_switch_seconds = 10;

        let t0 = Instant::now();
        // 手动构造 A(codex) 在 t0 活动，B(claude) 在 t0+3s 活动
        {
            let mut inner = pipe.inner.write().unwrap();
            inner.sessions.insert(
                ("codex".to_string(), "s1".to_string()),
                SessionRecord {
                    turn_id: 1,
                    agent_id: "codex".to_string(),
                    session_id: "s1".to_string(),
                    source_channel: None,
                    state: AgentDisplayState::Working,
                    turn_started_at: t0,
                    state_entered_at: t0,
                    last_activity_at: t0,
                    frozen_elapsed_sec: None,
                    action_steps: 1,
                    in_flight_tools: 1,
                    pending_assistant_silence_at: None,
                },
            );
            // t0: 只有 A，显示 A
            let win0 = arbitrate_winner(&mut inner, &cfg, t0).unwrap();
            assert_eq!(win0.agent_id, "codex");

            // t0+3s: B 有动作，但 A 仍在 10s 保护期内 -> 继续显示 A
            inner.sessions.insert(
                ("claude".to_string(), "s2".to_string()),
                SessionRecord {
                    turn_id: 2,
                    agent_id: "claude".to_string(),
                    session_id: "s2".to_string(),
                    source_channel: None,
                    state: AgentDisplayState::Working,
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

            // t0+7s: A 继续动作 -> 刷新 A 的保护期至 t0+17s
            inner
                .sessions
                .get_mut(&("codex".to_string(), "s1".to_string()))
                .unwrap()
                .last_activity_at = t0 + Duration::from_secs(7);

            // t0+12s: B 再次动作，但距离 A 最近动作仅 5s (<10s) -> 仍显示 A
            inner
                .sessions
                .get_mut(&("claude".to_string(), "s2".to_string()))
                .unwrap()
                .last_activity_at = t0 + Duration::from_secs(12);
            let win2 = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(12)).unwrap();
            assert_eq!(win2.agent_id, "codex");

            // t0+17s: A 已连续 10s 无动作，且 B 有更晚动作(t0+12s) -> 切换到 B
            let win3 = arbitrate_winner(&mut inner, &cfg, t0 + Duration::from_secs(17)).unwrap();
            assert_eq!(win3.agent_id, "claude");
            assert_eq!(win3.formatted_label, "Claude [2]");
        }
    }
}
