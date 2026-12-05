//! PeekBit Daemon 自动更新（tauri-plugin-updater）与 Agent_Status_Runtime 服务安装/更新/卸载管理

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;
use tracing::{info, warn};

use crate::ingress::default_installed_runtime_exe;
use crate::state::AppState;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const DEFAULT_RUNTIME_UPDATE_URL: &str =
    "https://peekbit.aoangen.top/updates/runtime/latest.json";

/// 标记当前是否正在执行更新退出/重启，用于放行 RunEvent::ExitRequested
static ALLOW_UPDATE_EXIT: AtomicBool = AtomicBool::new(false);

struct PendingDaemonUpdate {
    update: tauri_plugin_updater::Update,
    bytes: Vec<u8>,
}

static PENDING_UPDATE: OnceLock<tokio::sync::Mutex<Option<PendingDaemonUpdate>>> = OnceLock::new();

fn pending_update_slot() -> &'static tokio::sync::Mutex<Option<PendingDaemonUpdate>> {
    PENDING_UPDATE.get_or_init(|| tokio::sync::Mutex::new(None))
}

pub fn is_update_exit_allowed() -> bool {
    ALLOW_UPDATE_EXIT.load(Ordering::SeqCst)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_semver_lenient(raw: &str) -> Option<Version> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if let Ok(v) = Version::parse(trimmed) {
        return Some(v);
    }
    // 兼容输出中带额外文字的情况（如 "agent-statusd 0.3.0"）
    for token in trimmed.split_whitespace() {
        let candidate = token.trim_start_matches(['v', 'V']).trim_end_matches([',', ';']);
        if let Ok(v) = Version::parse(candidate) {
            return Some(v);
        }
    }
    None
}

// ============================================================================
// 1. PeekBit Daemon 自动更新（基于 tauri-plugin-updater）
// ============================================================================

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonUpdateInfo {
    pub current_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    pub has_update: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pub_date: Option<String>,
    pub checked_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonUpdateProgressEvent {
    /// "checking" | "downloading" | "installing" | "restarting" | "done" | "error"
    pub stage: String,
    pub downloaded_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    pub message: String,
}

fn emit_daemon_progress(
    app: &AppHandle,
    stage: &str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    message: impl Into<String>,
) {
    let percent = total_bytes.and_then(|total| {
        if total == 0 {
            None
        } else {
            Some(((downloaded_bytes.saturating_mul(100)) / total).min(100) as u8)
        }
    });
    let _ = app.emit(
        "daemon-update-progress",
        DaemonUpdateProgressEvent {
            stage: stage.to_string(),
            downloaded_bytes,
            total_bytes,
            percent,
            message: message.into(),
        },
    );
}

pub async fn check_daemon_update(app: &AppHandle) -> Result<DaemonUpdateInfo, String> {
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let updater = app
        .updater()
        .map_err(|e| format!("初始化自动更新器失败: {e}"))?;

    match updater.check().await {
        Ok(Some(update)) => {
            let pub_date = update.date.map(|d| d.to_string());
            info!(
                "检测到 PeekBit Daemon 新版本: {} -> {}",
                current_version, update.version
            );
            Ok(DaemonUpdateInfo {
                current_version,
                latest_version: Some(update.version),
                has_update: true,
                notes: update.body,
                pub_date,
                checked_at_ms: now_ms(),
            })
        }
        Ok(None) => Ok(DaemonUpdateInfo {
            current_version: current_version.clone(),
            latest_version: Some(current_version),
            has_update: false,
            notes: None,
            pub_date: None,
            checked_at_ms: now_ms(),
        }),
        Err(e) => Err(format!("检查 Daemon 更新失败: {e}")),
    }
}

pub async fn install_daemon_update(
    app: &AppHandle,
    state: &Arc<AppState>,
) -> Result<(), String> {
    emit_daemon_progress(app, "checking", 0, None, "正在校验更新包信息…");

    let updater = app
        .updater()
        .map_err(|e| format!("初始化自动更新器失败: {e}"))?;

    let Some(update) = updater
        .check()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?
    else {
        emit_daemon_progress(app, "done", 0, None, "当前已是最新版本");
        return Ok(());
    };

    let target_ver = update.version.clone();
    info!("开始下载并安装 PeekBit Daemon v{}", target_ver);

    let app_for_chunk = app.clone();
    let app_for_finish = app.clone();
    let state_for_finish = Arc::clone(state);
    let mut downloaded: u64 = 0;

    // 放行 ExitRequested，允许 NSIS 安装器或 app.restart() 正常退出常驻进程
    ALLOW_UPDATE_EXIT.store(true, Ordering::SeqCst);

    let result = update
        .download_and_install(
            move |chunk_len, content_len| {
                downloaded = downloaded.saturating_add(chunk_len as u64);
                emit_daemon_progress(
                    &app_for_chunk,
                    "downloading",
                    downloaded,
                    content_len,
                    format!("正在下载 v{target_ver}…"),
                );
            },
            move || {
                emit_daemon_progress(
                    &app_for_finish,
                    "installing",
                    0,
                    None,
                    "下载完成并已通过签名校验，正在断开设备并启动安装…",
                );
                // 安装前先释放串口，防止硬件句柄占用
                state_for_finish.device.manual_disconnect();
            },
        )
        .await;

    if let Err(e) = result {
        ALLOW_UPDATE_EXIT.store(false, Ordering::SeqCst);
        let msg = format!("下载或安装更新失败: {e}");
        emit_daemon_progress(app, "error", 0, None, msg.clone());
        return Err(msg);
    }

    emit_daemon_progress(app, "restarting", 0, None, "安装完成，正在重启 PeekBit Daemon…");
    app.restart();
}

/// 第一步：仅下载并验签更新包，缓存在内存中等待用户点击「立即安装」
pub async fn download_daemon_update(app: &AppHandle) -> Result<String, String> {
    emit_daemon_progress(app, "checking", 0, None, "正在校验更新包信息…");

    let updater = app
        .updater()
        .map_err(|e| format!("初始化自动更新器失败: {e}"))?;

    let Some(update) = updater
        .check()
        .await
        .map_err(|e| format!("检查更新失败: {e}"))?
    else {
        emit_daemon_progress(app, "done", 0, None, "当前已是最新版本");
        return Err("当前已是最新版本".to_string());
    };

    let target_ver = update.version.clone();
    let target_ver_for_chunk = target_ver.clone();
    info!("开始下载 PeekBit Daemon v{}", target_ver);

    let app_for_chunk = app.clone();
    let mut downloaded: u64 = 0;

    let bytes = update
        .download(
            move |chunk_len, content_len| {
                downloaded = downloaded.saturating_add(chunk_len as u64);
                emit_daemon_progress(
                    &app_for_chunk,
                    "downloading",
                    downloaded,
                    content_len,
                    format!("正在下载 v{target_ver_for_chunk}…"),
                );
            },
            || {},
        )
        .await
        .map_err(|e| {
            let msg = format!("下载更新失败: {e}");
            emit_daemon_progress(app, "error", 0, None, msg.clone());
            msg
        })?;

    let total_len = bytes.len() as u64;
    {
        let mut guard = pending_update_slot().lock().await;
        *guard = Some(PendingDaemonUpdate { update, bytes });
    }

    info!("PeekBit Daemon v{} 下载完成（{} B），等待安装", target_ver, total_len);
    emit_daemon_progress(
        app,
        "downloaded",
        total_len,
        Some(total_len),
        format!("v{target_ver} 已下载完成"),
    );
    Ok(target_ver)
}

/// 第二步：断开串口并安装已下载的更新包，完成后重启
pub async fn apply_downloaded_daemon_update(
    app: &AppHandle,
    state: &Arc<AppState>,
) -> Result<(), String> {
    let pending = {
        let mut guard = pending_update_slot().lock().await;
        guard.take()
    };
    let Some(pending) = pending else {
        return Err("未找到已下载的更新包，请重新下载".to_string());
    };

    ALLOW_UPDATE_EXIT.store(true, Ordering::SeqCst);
    emit_daemon_progress(app, "installing", 0, None, "正在断开设备并启动安装…");
    state.device.manual_disconnect();

    if let Err(e) = pending.update.install(pending.bytes) {
        ALLOW_UPDATE_EXIT.store(false, Ordering::SeqCst);
        let msg = format!("安装更新失败: {e}");
        emit_daemon_progress(app, "error", 0, None, msg.clone());
        return Err(msg);
    }

    emit_daemon_progress(app, "restarting", 0, None, "安装完成，正在重启…");
    app.restart();
}

// ============================================================================
// 2. Agent_Status_Runtime 服务安装 / 检查更新 / 原位升级 / 卸载
// ============================================================================

#[derive(Debug, Clone, Deserialize)]
struct RuntimePlatformEntry {
    url: String,
    #[serde(default)]
    sha256: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RuntimeUpdateManifest {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    platforms: BTreeMap<String, RuntimePlatformEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeUpdateInfo {
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_exe_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub can_install_from_cloud: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pub_date: Option<String>,
    pub checked_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeManageProgressEvent {
    /// "install" | "update" | "uninstall"
    pub action: String,
    /// "checking" | "downloading" | "verifying" | "installing" | "uninstalling" | "reconnecting" | "done" | "error"
    pub stage: String,
    pub downloaded_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    pub message: String,
}

fn emit_runtime_progress(
    app: &AppHandle,
    action: &str,
    stage: &str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    message: impl Into<String>,
) {
    let percent = total_bytes.and_then(|total| {
        if total == 0 {
            None
        } else {
            Some(((downloaded_bytes.saturating_mul(100)) / total).min(100) as u8)
        }
    });
    let _ = app.emit(
        "runtime-manage-progress",
        RuntimeManageProgressEvent {
            action: action.to_string(),
            stage: stage.to_string(),
            downloaded_bytes,
            total_bytes,
            percent,
            message: message.into(),
        },
    );
}

#[cfg(target_os = "windows")]
fn query_exe_version(exe: &Path) -> Option<String> {
    let out = Command::new(exe)
        .arg("version")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if let Some(v) = parse_semver_lenient(&text) {
        return Some(v.to_string());
    }
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(not(target_os = "windows"))]
fn query_exe_version(_exe: &Path) -> Option<String> {
    None
}

async fn fetch_runtime_manifest(url: &str) -> Result<RuntimeUpdateManifest, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("PeekBit-Daemon/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

    let resp = client
        .get(url)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| format!("请求 Runtime 更新清单失败: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Runtime 更新清单返回 HTTP {}",
            resp.status().as_u16()
        ));
    }

    resp.json::<RuntimeUpdateManifest>()
        .await
        .map_err(|e| format!("解析 Runtime 更新清单失败: {e}"))
}

pub async fn check_runtime_update(state: &Arc<AppState>) -> Result<RuntimeUpdateInfo, String> {
    let exe_path = default_installed_runtime_exe();
    let installed = exe_path.is_some();

    let snap = state.ingress.snapshot();
    let mut current_version = snap.runtime_version.clone();
    if current_version.is_none() {
        if let Some(ref exe) = exe_path {
            let exe_clone = exe.clone();
            current_version = tokio::task::spawn_blocking(move || query_exe_version(&exe_clone))
                .await
                .ok()
                .flatten();
        }
    }

    // 优先采用云端 registry manifest 中声明的 runtimeUrl，否则使用默认地址
    let manifest_url = state
        .registry
        .snapshot()
        .manifest
        .updates
        .and_then(|u| u.runtime_url)
        .filter(|u| u.starts_with("https://"))
        .unwrap_or_else(|| DEFAULT_RUNTIME_UPDATE_URL.to_string());

    let manifest = fetch_runtime_manifest(&manifest_url).await?;
    let platform = manifest.platforms.get("windows-x86_64");
    let download_url = platform
        .map(|p| p.url.trim().to_string())
        .filter(|u| u.starts_with("https://"));
    let sha256 = platform
        .and_then(|p| p.sha256.as_ref())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()));

    let has_update = if installed {
        match (
            current_version.as_deref().and_then(parse_semver_lenient),
            parse_semver_lenient(&manifest.version),
        ) {
            (Some(cur), Some(latest)) => latest > cur,
            _ => false,
        }
    } else {
        false
    };

    Ok(RuntimeUpdateInfo {
        installed,
        installed_exe_path: exe_path.map(|p| p.to_string_lossy().to_string()),
        current_version,
        latest_version: Some(manifest.version),
        has_update,
        can_install_from_cloud: download_url.is_some(),
        download_url,
        sha256,
        notes: manifest.notes,
        pub_date: manifest.pub_date,
        checked_at_ms: now_ms(),
    })
}

pub async fn install_or_update_runtime(
    app: &AppHandle,
    state: &Arc<AppState>,
) -> Result<String, String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, state);
        return Err("当前平台暂不支持自动安装 Agent_Status_Runtime".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let was_installed = default_installed_runtime_exe().is_some();
        let action = if was_installed { "update" } else { "install" };
        emit_runtime_progress(app, action, "checking", 0, None, "正在获取最新监控服务安装包信息…");

        let info = check_runtime_update(state).await.map_err(|e| {
            emit_runtime_progress(app, action, "error", 0, None, e.clone());
            e
        })?;

        let Some(download_url) = info.download_url.clone() else {
            let msg = "云端清单暂未配置 Windows x64 安装包下载地址（platforms.windows-x86_64.url）"
                .to_string();
            emit_runtime_progress(app, action, "error", 0, None, msg.clone());
            return Err(msg);
        };
        let target_ver = info
            .latest_version
            .clone()
            .unwrap_or_else(|| "latest".to_string());

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .user_agent(format!("PeekBit-Daemon/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("初始化下载客户端失败: {e}"))?;

        let mut resp = client
            .get(&download_url)
            .send()
            .await
            .map_err(|e| {
                let msg = format!("下载监控服务安装包失败: {e}");
                emit_runtime_progress(app, action, "error", 0, None, msg.clone());
                msg
            })?;

        if !resp.status().is_success() {
            let msg = format!("下载安装包返回 HTTP {}", resp.status().as_u16());
            emit_runtime_progress(app, action, "error", 0, None, msg.clone());
            return Err(msg);
        }

        let total_bytes = resp.content_length();
        let tmp_path = std::env::temp_dir().join(format!(
            "peekbit-agent-status-setup-{}.exe",
            now_ms()
        ));
        let mut file = File::create(&tmp_path).map_err(|e| {
            let msg = format!("创建临时安装文件失败: {e}");
            emit_runtime_progress(app, action, "error", 0, None, msg.clone());
            msg
        })?;

        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut header_checked = false;

        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            let msg = format!("读取安装包数据流失败: {e}");
            emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
            msg
        })? {
            if !header_checked && chunk.len() >= 2 {
                if &chunk[..2] != b"MZ" {
                    let _ = fs::remove_file(&tmp_path);
                    let msg = "下载文件不是有效的 Windows 可执行安装程序".to_string();
                    emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
                    return Err(msg);
                }
                header_checked = true;
            }
            file.write_all(&chunk).map_err(|e| {
                let _ = fs::remove_file(&tmp_path);
                let msg = format!("写入临时安装文件失败: {e}");
                emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
                msg
            })?;
            hasher.update(&chunk);
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            emit_runtime_progress(
                app,
                action,
                "downloading",
                downloaded,
                total_bytes,
                format!("正在下载 Agent_Status_Runtime v{target_ver}…"),
            );
        }
        drop(file);

        if downloaded < 1024 {
            let _ = fs::remove_file(&tmp_path);
            let msg = "下载的安装包体积异常，已中止安装".to_string();
            emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
            return Err(msg);
        }

        if let Some(expected_sha) = info.sha256.as_deref() {
            emit_runtime_progress(app, action, "verifying", downloaded, total_bytes, "正在校验 SHA-256…");
            let actual_sha = format!("{:x}", hasher.finalize());
            if actual_sha != expected_sha {
                let _ = fs::remove_file(&tmp_path);
                let msg = format!(
                    "安装包 SHA-256 校验失败（期望 {}…，实际 {}…）",
                    &expected_sha[..12],
                    &actual_sha[..12]
                );
                emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
                return Err(msg);
            }
        }

        emit_runtime_progress(
            app,
            action,
            "installing",
            downloaded,
            total_bytes,
            if was_installed {
                format!("正在静默原位升级至 v{target_ver} 并等待服务健康就绪…")
            } else {
                format!("正在静默安装 v{target_ver} 并启动后台监控服务…")
            },
        );

        let setup_exe = tmp_path.clone();
        let output = tokio::task::spawn_blocking(move || {
            Command::new(&setup_exe)
                .arg("--silent")
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        })
        .await
        .map_err(|e| format!("执行安装任务异常: {e}"))?
        .map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            let msg = format!("启动 agent-status-setup.exe 失败: {e}");
            emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
            msg
        })?;

        let _ = fs::remove_file(&tmp_path);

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
            let msg = format!("静默安装失败: {detail}");
            warn!("Agent_Status_Runtime 静默安装失败: {}", detail);
            emit_runtime_progress(app, action, "error", downloaded, total_bytes, msg.clone());
            return Err(msg);
        }

        emit_runtime_progress(
            app,
            action,
            "reconnecting",
            downloaded,
            total_bytes,
            "服务已启动，正在重新连接实时事件流…",
        );
        state.ingress.trigger_reconnect();

        let done_msg = if was_installed {
            format!("Agent_Status_Runtime 已更新至 v{target_ver} 并恢复运行")
        } else {
            format!("Agent_Status_Runtime v{target_ver} 已安装并在后台运行")
        };
        info!("{}", done_msg);
        emit_runtime_progress(app, action, "done", downloaded, total_bytes, done_msg.clone());
        Ok(done_msg)
    }
}

pub async fn uninstall_runtime(
    app: &AppHandle,
    state: &Arc<AppState>,
) -> Result<String, String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, state);
        return Err("当前平台暂不支持自动卸载 Agent_Status_Runtime".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let Some(exe) = default_installed_runtime_exe() else {
            return Err(
                "未检测到默认安装的 Agent_Status_Runtime（%LOCALAPPDATA%\\Programs\\AgentStatusRuntime\\agent-statusd.exe）"
                    .to_string(),
            );
        };

        emit_runtime_progress(
            app,
            "uninstall",
            "uninstalling",
            0,
            None,
            "正在停止服务、移除计划任务并清理程序文件…",
        );

        let exe_clone = exe.clone();
        let output = tokio::task::spawn_blocking(move || {
            Command::new(&exe_clone)
                .arg("uninstall")
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        })
        .await
        .map_err(|e| format!("执行卸载任务异常: {e}"))?
        .map_err(|e| {
            let msg = format!("调用 agent-statusd.exe uninstall 失败: {e}");
            emit_runtime_progress(app, "uninstall", "error", 0, None, msg.clone());
            msg
        })?;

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
            let msg = format!("卸载 Agent_Status_Runtime 失败: {detail}");
            emit_runtime_progress(app, "uninstall", "error", 0, None, msg.clone());
            return Err(msg);
        }

        // 等待后台自删辅助脚本完成文件清理
        tokio::time::sleep(Duration::from_millis(700)).await;
        state.ingress.trigger_reconnect();

        let done_msg = "已卸载 Agent_Status_Runtime 服务（保留本地运行日志，未修改各 Agent 数据）"
            .to_string();
        info!("{}", done_msg);
        emit_runtime_progress(app, "uninstall", "done", 0, None, done_msg.clone());
        Ok(done_msg)
    }
}
