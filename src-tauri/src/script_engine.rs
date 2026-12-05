//! 自定义标签内置 QuickJS 沙箱脚本引擎与后台定时调度器
//!
//! 安全与资源约束：
//! - 每次执行独立创建并释放 QuickJS Runtime，空闲内存为 0；
//! - 强制限制单次执行内存（8 MiB）、调用栈（256 KiB）与最长耗时（8 秒）；
//! - 仅暴露受控 `http.get / http.post / http.request`（仅 http/https、单次最多 5 次请求、单次响应 <= 512 KiB）；
//! - 严禁在日志中打印脚本源码（避免泄露用户填写的 API Key）。

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::Method;
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::collectors::TagPreviewResult;
use crate::config::{OnlineTagFormat, OnlineTagItem};
use crate::protocol::ufw1::sanitize_utf8_bmp_bytes;
use crate::state::AppState;

pub const MAX_SCRIPT_BYTES: usize = 32 * 1024;
pub const MIN_SCRIPT_INTERVAL_SEC: u32 = 10;
pub const MAX_SCRIPT_INTERVAL_SEC: u32 = 86_400;
pub const DEFAULT_SCRIPT_INTERVAL_SEC: u32 = 300;

const SCRIPT_MEMORY_LIMIT: usize = 8 * 1024 * 1024;
const SCRIPT_STACK_LIMIT: usize = 256 * 1024;
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(8);
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HTTP_CALLS_PER_RUN: usize = 5;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

pub const DEFAULT_DEEPSEEK_SCRIPT: &str = r#"// PeekBit 自定义脚本示例：获取 DeepSeek 账户余额
// --------------------------------------------------
// 使用说明：
// 1. 将下方 API_KEY 替换为你自己的 DeepSeek API Key
// 2. 支持的内置请求方法（超时 5 秒，自动解析 JSON 响应）：
//    - http.get(url, headers?)        -> 返回 { status, ok, text, json }
//    - http.post(url, body, headers?) -> body 可为对象或字符串
//    - http.request({ method, url, headers?, body? })
// 3. 用 return 返回要显示的核心文本（前后缀可在上方单独设置）
// 4. 修改后点击「测试运行」立即验证，后台会按设定间隔定时刷新
// --------------------------------------------------

const API_KEY = "sk-请替换为你的DeepSeek_API_Key";

if (!API_KEY || API_KEY.includes("请替换")) {
  throw new Error("请先在脚本中填入你的 DeepSeek API Key");
}

const res = http.get("https://api.deepseek.com/user/balance", {
  Authorization: "Bearer " + API_KEY,
  Accept: "application/json",
});

if (!res.ok) {
  throw new Error("接口返回 HTTP " + res.status);
}

const infos = (res.json && res.json.balance_infos) || [];
const item = infos.find((x) => x.currency === "CNY") || infos[0];
if (!item || item.total_balance === undefined) {
  throw new Error("未找到余额字段");
}

return String(item.total_balance);
"#;

#[derive(Debug, Clone)]
pub struct ScriptRunOutcome {
    pub value: Option<String>,
    pub status_text: String,
    pub status_tone: String, // "ok" | "warn" | "error"
}

#[derive(Debug, Deserialize)]
struct JsHttpRequest {
    #[serde(default)]
    method: Option<String>,
    url: String,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
    #[serde(default)]
    body: Option<Value>,
}

#[derive(Debug, Clone)]
struct CachedScriptEntry {
    script_hash: u64,
    raw_value: Option<String>,
    status_text: Option<String>,
    status_tone: Option<String>,
    next_run_at: Instant,
    running: bool,
}

pub fn is_custom_script_tag(item: &OnlineTagItem) -> bool {
    item.kind == "custom"
        && item
            .format
            .as_ref()
            .and_then(|f| f.mode.as_deref())
            == Some("script")
}

pub fn effective_script_code(item: &OnlineTagItem) -> &str {
    item.script_code
        .as_deref()
        .unwrap_or(DEFAULT_DEEPSEEK_SCRIPT)
}

pub fn effective_script_interval_sec(item: &OnlineTagItem) -> u32 {
    item.script_interval_sec
        .unwrap_or(DEFAULT_SCRIPT_INTERVAL_SEC)
        .clamp(MIN_SCRIPT_INTERVAL_SEC, MAX_SCRIPT_INTERVAL_SEC)
}

pub fn hash_script(code: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    code.hash(&mut hasher);
    hasher.finish()
}

pub fn format_custom_script_text(raw: &str, fmt: Option<&OnlineTagFormat>) -> String {
    let prefix = fmt.and_then(|f| f.primary_prefix.as_deref()).unwrap_or("");
    let suffix = fmt.and_then(|f| f.suffix.as_deref()).unwrap_or("");
    let combined = format!("{prefix}{raw}{suffix}");
    let cleaned = combined.trim();
    let bytes = sanitize_utf8_bmp_bytes(cleaned, 40);
    let text = String::from_utf8(bytes).unwrap_or_default();
    if text.trim().is_empty() {
        "--".to_string()
    } else {
        text
    }
}

fn perform_http_request(
    client: &Client,
    req_json: &str,
    call_count: &AtomicUsize,
    started_at: Instant,
    timeout: Duration,
) -> String {
    let err_json = |msg: String| json!({ "__error": msg }).to_string();

    if started_at.elapsed() >= timeout {
        return err_json("脚本执行已超时".to_string());
    }

    let prev = call_count.fetch_add(1, Ordering::SeqCst);
    if prev >= MAX_HTTP_CALLS_PER_RUN {
        return err_json(format!(
            "单次脚本最多发起 {MAX_HTTP_CALLS_PER_RUN} 次 HTTP 请求"
        ));
    }

    let req: JsHttpRequest = match serde_json::from_str(req_json) {
        Ok(r) => r,
        Err(e) => return err_json(format!("请求参数格式无效: {e}")),
    };

    let url = req.url.trim();
    let lower_url = url.to_ascii_lowercase();
    if !lower_url.starts_with("http://") && !lower_url.starts_with("https://") {
        return err_json("仅允许 http:// 或 https:// 请求地址".to_string());
    }

    let method_str = req
        .method
        .as_deref()
        .unwrap_or("GET")
        .trim()
        .to_ascii_uppercase();
    let method = match method_str.as_str() {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        "HEAD" => Method::HEAD,
        other => return err_json(format!("不支持的 HTTP 方法: {other}")),
    };

    let mut builder = client.request(method, url);
    let mut has_content_type = false;

    if let Some(headers) = req.headers {
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            builder = builder.header(k, v);
        }
    }

    if let Some(body) = req.body {
        match body {
            Value::Null => {}
            Value::String(s) => {
                builder = builder.body(s);
            }
            other => {
                if !has_content_type {
                    builder = builder.header("Content-Type", "application/json");
                }
                builder = builder.body(other.to_string());
            }
        }
    }

    let resp = match builder.send() {
        Ok(r) => r,
        Err(e) => {
            if e.is_timeout() {
                return err_json("网络请求超时".to_string());
            }
            if e.is_connect() {
                return err_json("无法连接到目标服务器".to_string());
            }
            return err_json(format!("网络请求失败: {e}"));
        }
    };

    let status = resp.status().as_u16();
    let ok = resp.status().is_success();

    let mut limited = resp.take((MAX_RESPONSE_BYTES + 1) as u64);
    let mut buf = Vec::new();
    if let Err(e) = limited.read_to_end(&mut buf) {
        return err_json(format!("读取响应失败: {e}"));
    }
    if buf.len() > MAX_RESPONSE_BYTES {
        buf.truncate(MAX_RESPONSE_BYTES);
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    let json_val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);

    json!({
        "status": status,
        "ok": ok,
        "text": text,
        "json": json_val,
    })
    .to_string()
}

pub fn execute_js_script(client: &Client, code: &str) -> ScriptRunOutcome {
    execute_js_script_with_timeout(client, code, SCRIPT_TIMEOUT)
}

fn execute_js_script_with_timeout(
    client: &Client,
    code: &str,
    timeout: Duration,
) -> ScriptRunOutcome {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return ScriptRunOutcome {
            value: None,
            status_text: "脚本内容为空，请输入代码后测试运行".to_string(),
            status_tone: "warn".to_string(),
        };
    }
    if code.len() > MAX_SCRIPT_BYTES {
        return ScriptRunOutcome {
            value: None,
            status_text: format!("脚本体积超过 {} KiB 上限", MAX_SCRIPT_BYTES / 1024),
            status_tone: "error".to_string(),
        };
    }

    let rt = match Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            return ScriptRunOutcome {
                value: None,
                status_text: format!("脚本引擎初始化失败: {e}"),
                status_tone: "error".to_string(),
            };
        }
    };

    rt.set_memory_limit(SCRIPT_MEMORY_LIMIT);
    rt.set_max_stack_size(SCRIPT_STACK_LIMIT);

    let started_at = Instant::now();
    let timed_out = Arc::new(AtomicBool::new(false));
    let timed_out_flag = Arc::clone(&timed_out);
    rt.set_interrupt_handler(Some(Box::new(move || {
        if started_at.elapsed() >= timeout {
            timed_out_flag.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    })));

    let ctx = match Context::full(&rt) {
        Ok(c) => c,
        Err(e) => {
            return ScriptRunOutcome {
                value: None,
                status_text: format!("脚本上下文创建失败: {e}"),
                status_tone: "error".to_string(),
            };
        }
    };

    let http_client = client.clone();
    let call_count = Arc::new(AtomicUsize::new(0));

    let eval_res: Result<String, String> = ctx.with(|ctx| {
        let globals = ctx.globals();
        let client_for_fn = http_client.clone();
        let count_for_fn = Arc::clone(&call_count);

        let http_fn = Function::new(ctx.clone(), move |req_json: String| -> String {
            perform_http_request(
                &client_for_fn,
                &req_json,
                &count_for_fn,
                started_at,
                timeout,
            )
        })
        .map_err(|e| format!("注册 http 函数失败: {e}"))?;

        globals
            .set("__pb_http_request", http_fn)
            .map_err(|e| format!("绑定全局函数失败: {e}"))?;

        let bootstrap = r#"
const http = {
  request(opts) {
    const raw = __pb_http_request(JSON.stringify(opts || {}));
    const res = JSON.parse(raw);
    if (res && res.__error) {
      throw new Error(res.__error);
    }
    return res;
  },
  get(url, headers) {
    return this.request({ method: "GET", url, headers });
  },
  post(url, body, headers) {
    return this.request({ method: "POST", url, body, headers });
  }
};
function httpGet(url, headers) {
  const res = http.get(url, headers);
  if (!res.ok) {
    throw new Error("接口返回 HTTP " + res.status);
  }
  return res.text;
}
function httpPost(url, body, headers) {
  const res = http.post(url, body, headers);
  if (!res.ok) {
    throw new Error("接口返回 HTTP " + res.status);
  }
  return res.text;
}
"#;
        ctx.eval::<(), _>(bootstrap)
            .catch(&ctx)
            .map_err(|e| format_caught_error(e))?;

        let wrapped = format!(
            "(function(){{\nconst __pb_out = (function(){{\n{code}\n;if (typeof main === \"function\") return main();\n}})();\nif (__pb_out === undefined || __pb_out === null) return JSON.stringify({{ empty: true }});\nreturn JSON.stringify({{ value: String(__pb_out) }});\n}})()"
        );

        ctx.eval::<String, _>(wrapped)
            .catch(&ctx)
            .map_err(|e| format_caught_error(e))
    });

    if timed_out.load(Ordering::SeqCst) {
        return ScriptRunOutcome {
            value: None,
            status_text: format!("脚本执行超时（超过 {} 秒）", timeout.as_secs()),
            status_tone: "error".to_string(),
        };
    }

    match eval_res {
        Ok(envelope_str) => {
            let parsed: Value = serde_json::from_str(&envelope_str).unwrap_or(Value::Null);
            if parsed.get("empty").and_then(Value::as_bool) == Some(true) {
                return ScriptRunOutcome {
                    value: None,
                    status_text: "脚本未返回内容（请使用 return 返回要显示的文本）".to_string(),
                    status_tone: "warn".to_string(),
                };
            }
            let raw_val = parsed
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or("")
                .replace(['\r', '\n'], " ");
            let clean = raw_val.trim().to_string();
            if clean.is_empty() {
                return ScriptRunOutcome {
                    value: None,
                    status_text: "脚本返回了空字符串".to_string(),
                    status_tone: "warn".to_string(),
                };
            }
            let elapsed_ms = started_at.elapsed().as_millis();
            ScriptRunOutcome {
                value: Some(clean.clone()),
                status_text: format!("脚本运行成功（{elapsed_ms} ms）"),
                status_tone: "ok".to_string(),
            }
        }
        Err(err_msg) => {
            let tone = if err_msg.contains("请先") {
                "warn"
            } else {
                "error"
            };
            ScriptRunOutcome {
                value: None,
                status_text: format!("脚本错误：{err_msg}"),
                status_tone: tone.to_string(),
            }
        }
    }
}

fn format_caught_error(err: rquickjs::CaughtError<'_>) -> String {
    match err {
        rquickjs::CaughtError::Exception(exc) => {
            if let Some(msg) = exc.message() {
                if !msg.trim().is_empty() {
                    return msg;
                }
            }
            exc.to_string()
        }
        rquickjs::CaughtError::Value(val) => {
            if let Some(s) = val.as_string().and_then(|s| s.to_string().ok()) {
                return s;
            }
            format!("{val:?}")
        }
        rquickjs::CaughtError::Error(e) => e.to_string(),
    }
}

pub struct ScriptTagScheduler {
    http: Client,
    cache: RwLock<HashMap<String, CachedScriptEntry>>,
    wake_notify: Notify,
}

impl ScriptTagScheduler {
    pub fn new() -> Arc<Self> {
        let http = Client::builder()
            .timeout(HTTP_TIMEOUT)
            .user_agent("PeekBit-Daemon/0.1")
            .build()
            .unwrap_or_else(|_| Client::new());

        Arc::new(Self {
            http,
            cache: RwLock::new(HashMap::new()),
            wake_notify: Notify::new(),
        })
    }

    pub fn trigger_refresh(&self) {
        self.wake_notify.notify_waiters();
    }

    /// 无阻塞读取脚本标签的当前缓存值并实时套用前后缀
    pub fn get_preview(&self, item: &OnlineTagItem) -> TagPreviewResult {
        let code = effective_script_code(item);
        let code_hash = hash_script(code);
        let fmt = item.format.as_ref();

        if let Ok(guard) = self.cache.read() {
            if let Some(entry) = guard.get(&item.id) {
                if entry.script_hash == code_hash {
                    let display = match entry.raw_value.as_deref() {
                        Some(v) => format_custom_script_text(v, fmt),
                        None => format_custom_script_text("--", fmt),
                    };
                    let status_text = if entry.running && entry.status_text.is_none() {
                        Some("脚本执行中...".to_string())
                    } else {
                        entry.status_text.clone()
                    };
                    let status_tone = if entry.running && entry.status_tone.is_none() {
                        Some("warn".to_string())
                    } else {
                        entry.status_tone.clone()
                    };
                    return TagPreviewResult {
                        text: display,
                        status_text,
                        status_tone,
                    };
                }
            }
        }

        TagPreviewResult {
            text: format_custom_script_text("--", fmt),
            status_text: Some("等待定时执行，或点击「测试运行」立即验证".to_string()),
            status_tone: Some("warn".to_string()),
        }
    }

    /// 供「测试运行」按钮立即执行脚本并回填缓存
    pub fn test_and_cache(
        &self,
        tag_id: Option<&str>,
        code: &str,
        fmt: Option<&OnlineTagFormat>,
        interval_sec: u32,
    ) -> TagPreviewResult {
        let outcome = execute_js_script(&self.http, code);
        let code_hash = hash_script(code);
        let clamped_sec = interval_sec.clamp(MIN_SCRIPT_INTERVAL_SEC, MAX_SCRIPT_INTERVAL_SEC);

        if let Some(id) = tag_id {
            if let Ok(mut guard) = self.cache.write() {
                guard.insert(
                    id.to_string(),
                    CachedScriptEntry {
                        script_hash: code_hash,
                        raw_value: outcome.value.clone(),
                        status_text: Some(outcome.status_text.clone()),
                        status_tone: Some(outcome.status_tone.clone()),
                        next_run_at: Instant::now() + Duration::from_secs(clamped_sec as u64),
                        running: false,
                    },
                );
            }
        }

        let display = match outcome.value.as_deref() {
            Some(v) => format_custom_script_text(v, fmt),
            None => format_custom_script_text("--", fmt),
        };

        TagPreviewResult {
            text: display,
            status_text: Some(outcome.status_text),
            status_tone: Some(outcome.status_tone),
        }
    }

    /// 启动后台异步定时调度循环（永不阻塞主推送线程）
    pub fn spawn_loop(state: Arc<AppState>) {
        tauri::async_runtime::spawn(async move {
            loop {
                let cfg = state.get_config();
                let now = Instant::now();

                let mut active_ids = HashSet::new();
                let mut due_jobs: Vec<(String, String, u64, u32)> = Vec::new();

                for item in &cfg.collectors.online_tags {
                    if !is_custom_script_tag(item) {
                        continue;
                    }
                    active_ids.insert(item.id.clone());
                    if !item.enabled {
                        continue;
                    }
                    let code = effective_script_code(item).to_string();
                    let code_hash = hash_script(&code);
                    let interval_sec = effective_script_interval_sec(item);

                    let should_run = {
                        let mut guard = state.scripts.cache.write().unwrap();
                        match guard.get_mut(&item.id) {
                            Some(entry) => {
                                if entry.running {
                                    false
                                } else if entry.script_hash != code_hash || now >= entry.next_run_at
                                {
                                    entry.script_hash = code_hash;
                                    entry.running = true;
                                    true
                                } else {
                                    false
                                }
                            }
                            None => {
                                guard.insert(
                                    item.id.clone(),
                                    CachedScriptEntry {
                                        script_hash: code_hash,
                                        raw_value: None,
                                        status_text: None,
                                        status_tone: None,
                                        next_run_at: now
                                            + Duration::from_secs(interval_sec as u64),
                                        running: true,
                                    },
                                );
                                true
                            }
                        }
                    };

                    if should_run {
                        due_jobs.push((item.id.clone(), code, code_hash, interval_sec));
                    }
                }

                // 清理已删除或已切回静态模式的标签缓存
                if let Ok(mut guard) = state.scripts.cache.write() {
                    guard.retain(|id, _| active_ids.contains(id));
                }

                for (tag_id, code, code_hash, interval_sec) in due_jobs {
                    let scripts = Arc::clone(&state.scripts);
                    tokio::task::spawn_blocking(move || {
                        let outcome = execute_js_script(&scripts.http, &code);
                        let next_delay = if outcome.value.is_some() {
                            Duration::from_secs(interval_sec as u64)
                        } else {
                            // 失败时按间隔退避（至少 30 秒，避免无效 Key 高频请求）
                            Duration::from_secs((interval_sec as u64).max(30))
                        };
                        if let Ok(mut guard) = scripts.cache.write() {
                            if let Some(entry) = guard.get_mut(&tag_id) {
                                // 若期间脚本被再次修改，避免旧结果覆盖新哈希
                                if entry.script_hash == code_hash {
                                    entry.raw_value = outcome.value;
                                    entry.status_text = Some(outcome.status_text);
                                    entry.status_tone = Some(outcome.status_tone);
                                    entry.next_run_at = Instant::now() + next_delay;
                                    entry.running = false;
                                }
                            }
                        }
                    });
                }

                let _ = tokio::time::timeout(
                    Duration::from_secs(1),
                    state.scripts.wake_notify.notified(),
                )
                .await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap()
    }

    #[test]
    fn js_returns_computed_value() {
        let client = test_client();
        let out = execute_js_script(&client, "const a = 12.345; return a.toFixed(2);");
        assert_eq!(out.value.as_deref(), Some("12.35"));
        assert_eq!(out.status_tone, "ok");
    }

    #[test]
    fn js_default_deepseek_template_prompts_for_key() {
        let client = test_client();
        let out = execute_js_script(&client, DEFAULT_DEEPSEEK_SCRIPT);
        assert!(out.value.is_none());
        assert_eq!(out.status_tone, "warn");
        assert!(out.status_text.contains("DeepSeek API Key"));
    }

    #[test]
    fn js_infinite_loop_is_interrupted() {
        let client = test_client();
        let out = execute_js_script_with_timeout(
            &client,
            "while (true) {}",
            Duration::from_millis(150),
        );
        assert!(out.value.is_none());
        assert_eq!(out.status_tone, "error");
        assert!(out.status_text.contains("超时"));
    }

    #[test]
    fn js_blocks_non_http_url() {
        let client = test_client();
        let out = execute_js_script(&client, r#"return http.get("file:///C:/Windows/win.ini").text;"#);
        assert!(out.value.is_none());
        assert_eq!(out.status_tone, "error");
        assert!(out.status_text.contains("仅允许 http:// 或 https://"));
    }

    #[test]
    fn js_supports_main_function_and_http_get_alias() {
        let client = test_client();
        let out = execute_js_script(
            &client,
            r#"
function main() {
  if (typeof httpGet !== "function") throw new Error("missing httpGet");
  return "USD 7.25";
}
"#,
        );
        assert_eq!(out.value.as_deref(), Some("USD 7.25"));
        assert_eq!(out.status_tone, "ok");
    }

    #[test]
    fn format_prefix_and_suffix_works() {
        let fmt = OnlineTagFormat {
            mode: Some("script".into()),
            primary_prefix: Some("DS ¥".into()),
            suffix: Some("元".into()),
            ..Default::default()
        };
        assert_eq!(format_custom_script_text("12.34", Some(&fmt)), "DS ¥12.34元");
    }
}
