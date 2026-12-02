//! 外部 Agent_Status_Runtime v0.3 连接发现、/v3/info 校验与 /v3/events SSE 实时订阅客户端
//!
//! 安全与隐私约束（遵循 peekbit-spec/contracts/AGENT_INGRESS_SPEC.md）：
//! - 仅接受本机回环 http://127.0.0.1 / http://[::1] 地址；
//! - 严禁将 token 写入日志、URL 或返回给前端 UI；
//! - 严禁存储或转发用户 Prompt、项目路径、工具入参或思考正文。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use directories::BaseDirs;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::state::AppState;

const MAX_CONNECTION_FILE_BYTES: u64 = 16 * 1024;
const SSE_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLiveStatus {
    pub agent_id: String,
    /// "working" | "waiting_confirmation" | "completed" | "failed" | "interrupted" | "idle" | "unknown"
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
    pub runtime_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epoch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_event_at_ms: Option<u64>,
    pub fact_count: u64,
    pub agents: BTreeMap<String, AgentLiveStatus>,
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
            runtime_version: None,
            epoch: None,
            last_event_at_ms: None,
            fact_count: 0,
            agents: BTreeMap::new(),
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

pub struct AgentIngressManager {
    snapshot: RwLock<AgentIngressSnapshot>,
    tracker: RwLock<AgentTracker>,
    wake_notify: Notify,
    wake_gen: AtomicU64,
}

impl AgentIngressManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            snapshot: RwLock::new(AgentIngressSnapshot::default()),
            tracker: RwLock::new(AgentTracker::new()),
            wake_notify: Notify::new(),
            wake_gen: AtomicU64::new(0),
        })
    }

    pub fn snapshot(&self) -> AgentIngressSnapshot {
        self.snapshot
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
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
            s.agents.clear();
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

    fn handle_sse_event(&self, event_name: &str, data: &str) {
        let now = now_ms();
        match event_name {
            "ready" => {
                let parsed = serde_json::from_str::<Value>(data).ok();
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
                self.apply_fact(&val, now);
            }
            _ => {
                self.update_snapshot(|s| {
                    s.last_event_at_ms = Some(now);
                });
            }
        }
    }

    fn apply_fact(&self, val: &Value, now: u64) {
        let kind = val
            .get("kind")
            .or_else(|| val.get("type"))
            .or_else(|| val.get("factType"))
            .or_else(|| val.get("event"))
            .and_then(|v| v.as_str())
            .unwrap_or("fact")
            .to_string();

        let payload = val.get("payload").or_else(|| val.get("data")).unwrap_or(val);

        let Some(agent_id) = extract_agent_id(val, payload) else {
            self.update_snapshot(|s| {
                s.last_event_at_ms = Some(now);
                s.fact_count = s.fact_count.saturating_add(1);
            });
            return;
        };

        let session_id = extract_session_id(val, payload);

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
) {
    if line.is_empty() {
        if !cur_event.is_empty() || !cur_data.is_empty() {
            let ev = if cur_event.is_empty() {
                "message".to_string()
            } else {
                std::mem::take(cur_event)
            };
            let data = std::mem::take(cur_data);
            manager.handle_sse_event(&ev, &data);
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
        "working" | "running" | "busy" | "thinking" | "streaming" | "executing" | "started"
        | "in_progress" => Some("working"),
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
    // 优先检查 payload 内显式 state / status / phase
    for key in ["state", "status", "phase", "lifecycle", "outcome"] {
        if let Some(raw) = payload.get(key).and_then(|v| v.as_str()) {
            if let Some(norm) = normalize_state_str(raw) {
                return Some(norm);
            }
        }
    }

    match kind {
        "approval.observed" => {
            if payload
                .get("resolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                Some("working")
            } else {
                Some("waiting_confirmation")
            }
        }
        "tool.observed" | "input.observed" => Some("working"),
        "message.observed" => {
            let is_final = payload
                .get("final")
                .or_else(|| payload.get("isFinal"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if is_final {
                Some("completed")
            } else {
                Some("working")
            }
        }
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
                    });
            }
        }
        _ => {}
    }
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
        mgr.handle_sse_event("ready", r#"{"epoch":"ep-42"}"#);
        mgr.handle_sse_event(
            "fact",
            r#"{"kind":"tool.observed","agent":"Codex","sessionId":"s1"}"#,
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
        );
        let snap2 = mgr.snapshot();
        assert_eq!(
            snap2.agents.get("codex").unwrap().live_state,
            "waiting_confirmation"
        );

        mgr.handle_sse_event(
            "fact",
            r#"{"kind":"lifecycle.observed","agent":"codex","sessionId":"s1","payload":{"state":"completed"}}"#,
        );
        let snap3 = mgr.snapshot();
        let codex3 = snap3.agents.get("codex").unwrap();
        assert_eq!(codex3.live_state, "completed");
        assert_eq!(codex3.active_sessions, 0);
    }
}
