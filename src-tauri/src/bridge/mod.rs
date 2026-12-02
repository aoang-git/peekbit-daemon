//! 127.0.0.1:17307 Local Bridge HTTP 服务（串口让出租约与状态探测）

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tracing::{info, warn};

use crate::state::AppState;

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
                info!("Local Bridge HTTP 服务已监听 http://{addr}");
                l
            }
            Err(e) => {
                warn!("Local Bridge 监听 {addr} 失败（串口让出接口不可用）: {e}");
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

fn handle_connection(mut stream: TcpStream, state: &AppState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut buf = [0u8; 8192];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let mut parts = req_str.splitn(2, "\r\n\r\n");
    let head = parts.next().unwrap_or("");
    let body = parts.next().unwrap_or("").trim();

    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut tokens = req_line.split_whitespace();
    let method = tokens.next().unwrap_or("");
    let raw_path = tokens.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or(raw_path);

    let mut origin = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("origin") {
                origin = v.trim().to_string();
            }
        }
    }

    let cfg = state.get_config();
    if !is_origin_allowed(&origin, &cfg.bridge.allowed_origins) {
        write_json_response(
            &mut stream,
            "403 Forbidden",
            &origin,
            &json!({ "ok": false, "error": "origin_not_allowed" }).to_string(),
        );
        return;
    }

    // 处理 CORS + Chrome Private Network Access 预检
    if method.eq_ignore_ascii_case("OPTIONS") {
        write_preflight_response(&mut stream, &origin);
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
            write_json_response(&mut stream, "200 OK", &origin, &payload.to_string());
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
            write_json_response(&mut stream, "200 OK", &origin, &payload.to_string());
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
            write_json_response(&mut stream, "200 OK", &origin, &payload.to_string());
        }
        _ => {
            write_json_response(
                &mut stream,
                "404 Not Found",
                &origin,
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
