//! 127.0.0.1:17307 Local Bridge HTTP 服务（串口让出租约、状态探测与外部 Agent 极简自主上报）

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tracing::{info, warn};

use crate::config::AgentSourceType;
use crate::ingress::{
    is_valid_extended_state_key, known_extended_state_defaults, normalize_behavior_str,
    sanitize_hex_color, DiscoveredAgentState, MAX_DISCOVERED_STATES_PER_AGENT,
};
use crate::pipelines::{
    default_behavior_for_key, enabled_states_for_profile, resolve_state_label,
    ExternalReportRequest,
};
use crate::state::AppState;

const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct YieldRequest {
    client_id: Option<String>,
    ttl_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseRequest {
    client_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentReportBody {
    agent: String,
    state: String,
    #[serde(alias = "session_id")]
    session_id: Option<String>,
    step: Option<bool>,
    title: Option<String>,
    event: Option<String>,
    label: Option<String>,
    fallback: Option<String>,
    behavior: Option<String>,
    #[serde(alias = "state_label")]
    state_label: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentRegisterStateItem {
    key: String,
    label: Option<String>,
    behavior: Option<String>,
    #[serde(alias = "bar_color")]
    bar_color: Option<String>,
    #[serde(alias = "max_display_seconds")]
    max_display_seconds: Option<u32>,
    #[serde(alias = "stale_timeout_seconds")]
    stale_timeout_seconds: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentRegisterBody {
    agent: String,
    label: Option<String>,
    version: Option<String>,
    #[serde(default)]
    states: Vec<AgentRegisterStateItem>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentClearBody {
    agent: String,
    #[serde(alias = "session_id")]
    session_id: Option<String>,
}

/// 启动本地 Bridge HTTP 监听线程（默认 127.0.0.1:17307）
pub fn spawn_local_bridge_server(state: Arc<AppState>) {
    let port = {
        let cfg = state.get_config();
        if cfg.bridge.port == 0 {
            17307
        } else {
            cfg.bridge.port
        }
    };

    std::thread::spawn(move || {
        let addr = format!("127.0.0.1:{port}");
        let listener = match TcpListener::bind(&addr) {
            Ok(l) => {
                state.set_bridge_listening(true);
                info!("Local Bridge HTTP 服务已监听 http://{addr}");
                l
            }
            Err(e) => {
                state.set_bridge_listening(false);
                warn!("Local Bridge 监听 {addr} 失败（串口让出与外部上报接口不可用）: {e}");
                return;
            }
        };

        for stream in listener.incoming().flatten() {
            let st = Arc::clone(&state);
            std::thread::spawn(move || {
                handle_connection(stream, &st);
            });
        }
    });
}

fn is_origin_allowed(origin: &str, allowed: &[String]) -> bool {
    if origin.is_empty() {
        return true;
    }
    let lower = origin.to_ascii_lowercase();
    if lower.starts_with("http://localhost")
        || lower.starts_with("http://127.0.0.1")
        || lower.starts_with("https://localhost")
        || lower.starts_with("https://127.0.0.1")
    {
        return true;
    }
    for entry in allowed {
        let a = entry.trim().to_ascii_lowercase();
        if a == "*" || a == lower {
            return true;
        }
    }
    // 兼容线上 PeekBit Studio 托管域名
    lower.contains("peekbit")
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    origin: String,
    body: String,
}

enum ReadRequestError {
    Empty,
    TooLarge,
}

fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, ReadRequestError> {
    let mut raw: Vec<u8> = Vec::with_capacity(2048);
    let mut tmp = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_length: usize = 0;

    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&tmp[..n]);
                if header_end.is_none() {
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        let end = pos + 4;
                        header_end = Some(end);
                        let head_str = String::from_utf8_lossy(&raw[..pos]);
                        for line in head_str.lines().skip(1) {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_length = v.trim().parse::<usize>().unwrap_or(0);
                                }
                            }
                        }
                        if content_length > MAX_BODY_BYTES {
                            return Err(ReadRequestError::TooLarge);
                        }
                    } else if raw.len() > MAX_HEADER_BYTES {
                        return Err(ReadRequestError::TooLarge);
                    }
                }
                if let Some(end) = header_end {
                    let body_len = raw.len().saturating_sub(end);
                    if body_len > MAX_BODY_BYTES {
                        return Err(ReadRequestError::TooLarge);
                    }
                    if body_len >= content_length {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }

    if raw.is_empty() {
        return Err(ReadRequestError::Empty);
    }

    let (head_bytes, body_bytes) = match header_end {
        Some(end) => {
            let body_slice = &raw[end..];
            let capped = if content_length > 0 && body_slice.len() > content_length {
                &body_slice[..content_length]
            } else {
                body_slice
            };
            (&raw[..end - 4], capped)
        }
        None => (raw.as_slice(), &[][..]),
    };

    let head = String::from_utf8_lossy(head_bytes);
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut tokens = req_line.split_whitespace();
    let method = tokens.next().unwrap_or("").to_string();
    let raw_path = tokens.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or(raw_path).to_string();

    let mut origin = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("origin") {
                origin = v.trim().to_string();
            }
        }
    }

    let body = String::from_utf8_lossy(body_bytes).trim().to_string();
    Ok(ParsedHttpRequest {
        method,
        path,
        origin,
        body,
    })
}

fn handle_connection(mut stream: TcpStream, state: &AppState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let req = match read_http_request(&mut stream) {
        Ok(r) => r,
        Err(ReadRequestError::Empty) => return,
        Err(ReadRequestError::TooLarge) => {
            write_json_response(
                &mut stream,
                "413 Payload Too Large",
                "",
                &json!({ "ok": false, "error": "payload_too_large" }).to_string(),
            );
            return;
        }
    };

    let method = req.method.as_str();
    let path = req.path.as_str();
    let origin = req.origin.as_str();
    let body = req.body.as_str();

    // /v1/agent/* 仅允许本机进程 / 插件 / Hook 调用，严格拒绝携带非空 Origin 的浏览器跨站请求
    if path.starts_with("/v1/agent/") {
        if !origin.is_empty() {
            write_json_response(
                &mut stream,
                "403 Forbidden",
                "",
                &json!({
                    "ok": false,
                    "error": "browser_origin_not_allowed",
                    "hint": "外部 Agent 上报接口仅限本机进程、插件或命令行调用，不接受浏览器跨域请求"
                })
                .to_string(),
            );
            return;
        }
        handle_agent_endpoint(&mut stream, state, method, path, body);
        return;
    }

    let cfg = state.get_config();
    if !is_origin_allowed(origin, &cfg.bridge.allowed_origins) {
        write_json_response(
            &mut stream,
            "403 Forbidden",
            origin,
            &json!({ "ok": false, "error": "origin_not_allowed" }).to_string(),
        );
        return;
    }

    // 处理 CORS + Chrome Private Network Access 预检
    if method.eq_ignore_ascii_case("OPTIONS") {
        write_preflight_response(&mut stream, origin);
        return;
    }

    match (method, path) {
        ("GET", "/v1/health") => {
            let sum = state.get_summary();
            let payload = json!({
                "ok": true,
                "daemonVersion": sum.daemon_version,
                "deviceConnected": sum.device_connected,
                "yieldedToStudio": sum.yielded_to_studio,
                "portName": sum.port_name,
            });
            write_json_response(&mut stream, "200 OK", origin, &payload.to_string());
        }
        ("POST", "/v1/serial/yield") => {
            let parsed: YieldRequest = serde_json::from_str(body).unwrap_or(YieldRequest {
                client_id: None,
                ttl_ms: None,
            });
            let client_id = parsed
                .client_id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "studio-default".to_string());
            let ttl_ms = parsed.ttl_ms.unwrap_or(15_000).clamp(3_000, 60_000);
            let released_port = state.device.yield_for_bridge(&client_id, ttl_ms);
            let payload = json!({
                "ok": true,
                "clientId": client_id,
                "releasedPort": released_port,
                "expiresInMs": ttl_ms,
            });
            write_json_response(&mut stream, "200 OK", origin, &payload.to_string());
        }
        ("POST", "/v1/serial/release") => {
            let parsed: ReleaseRequest = serde_json::from_str(body).unwrap_or(ReleaseRequest {
                client_id: None,
            });
            let client_id = parsed
                .client_id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "studio-default".to_string());
            let still_yielded = state.device.release_bridge_yield(&client_id);
            let payload = json!({
                "ok": true,
                "clientId": client_id,
                "stillYielded": still_yielded,
            });
            write_json_response(&mut stream, "200 OK", origin, &payload.to_string());
        }
        _ => {
            write_json_response(
                &mut stream,
                "404 Not Found",
                origin,
                &json!({ "ok": false, "error": "not_found" }).to_string(),
            );
        }
    }
}

fn handle_agent_endpoint(
    stream: &mut TcpStream,
    state: &AppState,
    method: &str,
    path: &str,
    body: &str,
) {
    match (method, path) {
        ("GET", "/v1/agent/sources") => {
            let cfg = state.get_config();
            let mut sources = Vec::new();
            for (id, profile) in &cfg.agent_runtime.agent_profiles {
                if profile.resolved_source_type(id) != AgentSourceType::External {
                    continue;
                }
                let allowed = enabled_states_for_profile(profile);
                let states: Vec<serde_json::Value> = allowed
                    .iter()
                    .map(|k| {
                        let rule = profile.states.get(k);
                        let behavior = rule
                            .and_then(|r| r.behavior)
                            .map(|b| crate::pipelines::StateBehavior::from(b).as_str())
                            .unwrap_or_else(|| default_behavior_for_key(k).as_str());
                        json!({
                            "key": k,
                            "label": resolve_state_label(Some(profile), k, None),
                            "behavior": behavior,
                        })
                    })
                    .collect();
                sources.push(json!({
                    "id": id,
                    "label": profile.label,
                    "enabled": profile.is_enabled(),
                    "states": states,
                }));
            }
            let payload = json!({
                "ok": true,
                "registerUrl": format!("http://127.0.0.1:{}/v1/agent/register", cfg.bridge.port),
                "reportUrl": format!("http://127.0.0.1:{}/v1/agent/report", cfg.bridge.port),
                "clearUrl": format!("http://127.0.0.1:{}/v1/agent/clear", cfg.bridge.port),
                "sources": sources,
            });
            write_json_response(stream, "200 OK", "", &payload.to_string());
        }
        ("POST", "/v1/agent/register") => {
            let parsed: AgentRegisterBody = match serde_json::from_str(body) {
                Ok(v) => v,
                Err(e) => {
                    write_json_response(
                        stream,
                        "400 Bad Request",
                        "",
                        &json!({
                            "ok": false,
                            "error": "invalid_json",
                            "message": format!("JSON 解析失败（需包含 agent 字段）: {e}")
                        })
                        .to_string(),
                    );
                    return;
                }
            };
            let clean_agent = parsed.agent.trim().to_ascii_lowercase();
            let valid_agent = !clean_agent.is_empty()
                && clean_agent.len() <= 64
                && clean_agent.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                });
            if !valid_agent {
                write_json_response(
                    stream,
                    "400 Bad Request",
                    "",
                    &json!({
                        "ok": false,
                        "error": "invalid_agent",
                        "message": "agent 需为 1..64 位小写字母/数字/_/-"
                    })
                    .to_string(),
                );
                return;
            }

            let cfg = state.get_config();
            if let Some(profile) = cfg.agent_runtime.agent_profiles.get(&clean_agent) {
                if profile.resolved_source_type(&clean_agent) == AgentSourceType::Local {
                    write_json_response(
                        stream,
                        "200 OK",
                        "",
                        &json!({
                            "ok": true,
                            "agent": clean_agent,
                            "configured": true,
                            "enabled": profile.is_enabled(),
                            "isLocal": true,
                            "registeredStates": 0,
                            "hint": "该 ID 当前属于本地监测来源，外部插件请使用独立的外部来源 ID"
                        })
                        .to_string(),
                    );
                    return;
                }
            }

            let mut normalized_states: Vec<DiscoveredAgentState> = Vec::new();
            for item in parsed.states.into_iter().take(MAX_DISCOVERED_STATES_PER_AGENT) {
                let key = item.key.trim().to_ascii_lowercase();
                if !is_valid_extended_state_key(&key) {
                    continue;
                }
                let defaults = known_extended_state_defaults(&key);
                let label = item
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(24).collect::<String>())
                    .or_else(|| defaults.map(|(l, _, _)| l.to_string()));
                let behavior = normalize_behavior_str(item.behavior.as_deref(), &key);
                let bar_color = sanitize_hex_color(item.bar_color.as_deref())
                    .or_else(|| defaults.map(|(_, _, c)| c.to_string()));
                let max_display_seconds = item.max_display_seconds.map(|v| v.min(600));
                let stale_timeout_seconds = item.stale_timeout_seconds.map(|v| v.min(86400));
                normalized_states.push(DiscoveredAgentState {
                    key,
                    label,
                    behavior,
                    bar_color,
                    max_display_seconds,
                    stale_timeout_seconds,
                    origin: "register".to_string(),
                    last_seen_at_ms: 0,
                });
            }

            let declared_keys: Vec<String> =
                normalized_states.iter().map(|s| s.key.clone()).collect();
            let clean_ver = parsed
                .version
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.chars().take(32).collect::<String>());
            let registered_count = state.ingress.record_external_register(
                &clean_agent,
                parsed.label.as_deref(),
                normalized_states,
                clean_ver.as_deref(),
            );

            let (configured, enabled, allowed_states, missing_states) =
                if let Some(profile) = cfg.agent_runtime.agent_profiles.get(&clean_agent) {
                    let allowed = enabled_states_for_profile(profile);
                    let missing: Vec<String> = declared_keys
                        .iter()
                        .filter(|k| !profile.states.contains_key(*k))
                        .cloned()
                        .collect();
                    (true, profile.is_enabled(), allowed, missing)
                } else {
                    (false, false, Vec::new(), declared_keys)
                };

            let resp = json!({
                "ok": true,
                "agent": clean_agent,
                "configured": configured,
                "enabled": enabled,
                "registeredStates": registered_count,
                "allowedStates": allowed_states,
                "missingStates": missing_states,
            });
            write_json_response(stream, "200 OK", "", &resp.to_string());
        }
        ("POST", "/v1/agent/report") => {
            let parsed: AgentReportBody = match serde_json::from_str(body) {
                Ok(v) => v,
                Err(e) => {
                    write_json_response(
                        stream,
                        "400 Bad Request",
                        "",
                        &json!({
                            "ok": false,
                            "error": "invalid_json",
                            "message": format!("JSON 解析失败（需包含 agent 与 state 字段）: {e}")
                        })
                        .to_string(),
                    );
                    return;
                }
            };
            let clean_agent = parsed.agent.trim().to_ascii_lowercase();
            let clean_state = parsed.state.trim().to_ascii_lowercase();
            let valid_agent = !clean_agent.is_empty()
                && clean_agent.len() <= 64
                && clean_agent.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
                });
            if !valid_agent || clean_state.is_empty() || clean_state.len() > 48 {
                write_json_response(
                    stream,
                    "400 Bad Request",
                    "",
                    &json!({
                        "ok": false,
                        "error": "invalid_fields",
                        "message": "agent 需为 1..64 位小写字母/数字/_/-，state 不能为空且不超过 48 字符"
                    })
                    .to_string(),
                );
                return;
            }

            let cfg = state.get_config();
            let req = ExternalReportRequest {
                agent: clean_agent,
                state: clean_state,
                session_id: parsed.session_id,
                step: parsed.step,
                title: parsed.title,
                event: parsed.event,
                label: parsed.label,
                fallback: parsed.fallback,
                behavior: parsed.behavior,
                state_label: parsed.state_label,
            };
            let outcome = state.pipeline.ingest_external_report(&cfg, &req);
            let event_tag = req
                .event
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("http:{}", s.chars().take(32).collect::<String>()))
                .unwrap_or_else(|| "http.report".to_string());

            let summary = if outcome.accepted {
                let lbl = outcome
                    .state_label
                    .as_deref()
                    .unwrap_or(outcome.state.as_str());
                let state_desc = if outcome.fallback_used {
                    format!(
                        "{} -> {}",
                        outcome.requested_state.as_deref().unwrap_or(&req.state),
                        outcome.state
                    )
                } else {
                    outcome.state.clone()
                };
                if outcome.active_sessions > 0 {
                    format!(
                        "外部上报 -> {} [{}]（活跃会话 {}）",
                        lbl, state_desc, outcome.active_sessions
                    )
                } else {
                    format!("外部上报 -> {} [{}]", lbl, state_desc)
                }
            } else {
                format!(
                    "外部上报未生效 ({}) -> state={}",
                    outcome.reason.as_deref().unwrap_or("ignored"),
                    outcome.state
                )
            };
            let preview = Some(
                json!({
                    "sessionId": outcome.session_id,
                    "state": outcome.state,
                    "requestedState": outcome.requested_state,
                    "fallbackUsed": outcome.fallback_used,
                    "accepted": outcome.accepted,
                    "reason": outcome.reason,
                })
                .to_string(),
            );
            // 若本次上报了非基础扩展状态，顺带记入该来源的被动发现清单（供上位机一键添加）
            let discovered_state = if outcome.reason.as_deref() != Some("source_is_local")
                && is_valid_extended_state_key(&req.state)
            {
                let defaults = known_extended_state_defaults(&req.state);
                let ds_label = req
                    .state_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(24).collect::<String>())
                    .or_else(|| defaults.map(|(l, _, _)| l.to_string()));
                let ds_behavior = normalize_behavior_str(req.behavior.as_deref(), &req.state);
                let ds_color = defaults.map(|(_, _, c)| c.to_string());
                Some(DiscoveredAgentState {
                    key: req.state.clone(),
                    label: ds_label,
                    behavior: ds_behavior,
                    bar_color: ds_color,
                    max_display_seconds: None,
                    stale_timeout_seconds: None,
                    origin: "report".to_string(),
                    last_seen_at_ms: 0,
                })
            } else {
                None
            };
            state.ingress.record_external_report(
                &outcome.agent,
                &outcome.state,
                outcome.accepted,
                outcome.active_sessions,
                &event_tag,
                summary,
                preview,
                req.label.as_deref(),
                discovered_state,
            );

            let resp = json!({
                "ok": true,
                "accepted": outcome.accepted,
                "agent": outcome.agent,
                "sessionId": outcome.session_id,
                "state": outcome.state,
                "requestedState": outcome.requested_state,
                "fallbackUsed": outcome.fallback_used,
                "stateLabel": outcome.state_label,
                "behavior": outcome.behavior,
                "activeSessions": outcome.active_sessions,
                "reason": outcome.reason,
                "allowedStates": outcome.allowed_states,
                "hint": outcome.hint,
            });
            write_json_response(stream, "200 OK", "", &resp.to_string());
        }
        ("POST", "/v1/agent/clear") => {
            let parsed: AgentClearBody = match serde_json::from_str(body) {
                Ok(v) => v,
                Err(e) => {
                    write_json_response(
                        stream,
                        "400 Bad Request",
                        "",
                        &json!({
                            "ok": false,
                            "error": "invalid_json",
                            "message": format!("JSON 解析失败（需包含 agent 字段）: {e}")
                        })
                        .to_string(),
                    );
                    return;
                }
            };
            let clean_agent = parsed.agent.trim().to_ascii_lowercase();
            if clean_agent.is_empty() {
                write_json_response(
                    stream,
                    "400 Bad Request",
                    "",
                    &json!({ "ok": false, "error": "invalid_agent" }).to_string(),
                );
                return;
            }
            let (cleared, remaining) = state
                .pipeline
                .clear_external_session(&clean_agent, parsed.session_id.as_deref());
            state.ingress.record_external_clear(
                &clean_agent,
                parsed.session_id.as_deref(),
                cleared,
                remaining,
            );
            let resp = json!({
                "ok": true,
                "agent": clean_agent,
                "cleared": cleared,
                "activeSessions": remaining,
            });
            write_json_response(stream, "200 OK", "", &resp.to_string());
        }
        _ => {
            write_json_response(
                stream,
                "404 Not Found",
                "",
                &json!({ "ok": false, "error": "not_found" }).to_string(),
            );
        }
    }
}

fn cors_origin_header(origin: &str) -> &str {
    if origin.is_empty() {
        "*"
    } else {
        origin
    }
}

fn write_preflight_response(stream: &mut TcpStream, origin: &str) {
    let allow_origin = cors_origin_header(origin);
    let resp = format!(
        "HTTP/1.1 204 No Content\r\n\
         Access-Control-Allow-Origin: {allow_origin}\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Access-Control-Max-Age: 600\r\n\
         Content-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn write_json_response(stream: &mut TcpStream, status: &str, origin: &str, body: &str) {
    let allow_origin = cors_origin_header(origin);
    let resp = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Access-Control-Allow-Origin: {allow_origin}\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Cache-Control: no-store\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n\
         {body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
}
