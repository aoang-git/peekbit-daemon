//! 云端规则仓库与在线脚本清单管理（主站 peekbit.aoangen.top + 对象存储备用源 + 本地缓存）
//!
//! 目录规范（静态 HTTPS 分发）：
//!   <base_url>/manifest.json
//! 默认主源：https://peekbit.aoangen.top/registry/v1

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::BaseDirs;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::config::RegistryConfig;

pub const DEFAULT_REGISTRY_PRIMARY_URL: &str = "https://peekbit.aoangen.top/registry/v1";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAgentItem {
    pub id: String,
    pub label: String,
    pub dot_color: String,
    #[serde(default)]
    pub chip_bg_color: Option<String>,
    #[serde(default)]
    pub chip_fg_color: Option<String>,
    /// 该来源默认是否支持本地文件监听（连接 Runtime 后以 /v3/capabilities 为准）
    #[serde(default)]
    pub supports_file_monitor: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub docs_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryTagScriptItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default = "default_script_interval")]
    pub interval_sec: u32,
    #[serde(default = "default_tag_bg")]
    pub bg_color: String,
    #[serde(default = "default_tag_fg")]
    pub fg_color: String,
    pub script_code: String,
    #[serde(default)]
    pub min_daemon_version: Option<String>,
}

fn default_script_interval() -> u32 {
    300
}

fn default_tag_bg() -> String {
    "#2563EB".to_string()
}

fn default_tag_fg() -> String {
    "#FFFFFF".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RegistryUpdatesInfo {
    #[serde(default)]
    pub daemon_version: Option<String>,
    #[serde(default)]
    pub daemon_url: Option<String>,
    #[serde(default)]
    pub runtime_version: Option<String>,
    #[serde(default)]
    pub runtime_url: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryManifest {
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub agents: Vec<RegistryAgentItem>,
    #[serde(default)]
    pub tag_scripts: Vec<RegistryTagScriptItem>,
    #[serde(default)]
    pub updates: Option<RegistryUpdatesInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryCacheFile {
    manifest: RegistryManifest,
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    synced_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryState {
    pub manifest: RegistryManifest,
    /// "builtin" | "cached" | "synced" | "error"
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synced_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

pub fn baseline_manifest() -> RegistryManifest {
    RegistryManifest {
        schema_version: 1,
        version: "2026.12.04-builtin".to_string(),
        updated_at: "2026-12-04T00:00:00Z".to_string(),
        agents: vec![
            RegistryAgentItem {
                id: "codex".into(),
                label: "Codex".into(),
                dot_color: "#FF5B1C".into(),
                chip_bg_color: Some("#2A1B14".into()),
                chip_fg_color: Some("#FFD7C7".into()),
                supports_file_monitor: true,
                description: "OpenAI Codex CLI / Desktop 本地会话监听".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "claude".into(),
                label: "Claude".into(),
                dot_color: "#D97706".into(),
                chip_bg_color: Some("#2B2114".into()),
                chip_fg_color: Some("#FDE68A".into()),
                supports_file_monitor: true,
                description: "Anthropic Claude Code 本地会话监听".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "deepseek".into(),
                label: "DeepSeek".into(),
                dot_color: "#6366F1".into(),
                chip_bg_color: Some("#1B1D36".into()),
                chip_fg_color: Some("#C7D2FE".into()),
                supports_file_monitor: true,
                description: "DeepSeek DSH 本地会话监听".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "pi".into(),
                label: "Pi Agent".into(),
                dot_color: "#EC4899".into(),
                chip_bg_color: Some("#2E1726".into()),
                chip_fg_color: Some("#FBCFE8".into()),
                supports_file_monitor: true,
                description: "Pi Coding Agent 本地会话监听".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "antigravity".into(),
                label: "AGY".into(),
                dot_color: "#8B5CF6".into(),
                chip_bg_color: Some("#22183A".into()),
                chip_fg_color: Some("#EDE9FE".into()),
                supports_file_monitor: true,
                description: "Antigravity 本地会话监听".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "cursor".into(),
                label: "Cursor".into(),
                dot_color: "#3B82F6".into(),
                chip_bg_color: Some("#162133".into()),
                chip_fg_color: Some("#BFDBFE".into()),
                supports_file_monitor: false,
                description: "通过原生 Hook 插件上报状态".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "opencode".into(),
                label: "OpenCode".into(),
                dot_color: "#10B981".into(),
                chip_bg_color: Some("#132923".into()),
                chip_fg_color: Some("#A7F3D0".into()),
                supports_file_monitor: false,
                description: "通过原生 Hook 插件上报状态".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "cline".into(),
                label: "Cline".into(),
                dot_color: "#0EA5E9".into(),
                chip_bg_color: Some("#132533".into()),
                chip_fg_color: Some("#BAE6FD".into()),
                supports_file_monitor: false,
                description: "VS Code Cline 插件上报来源".into(),
                docs_url: None,
            },
            RegistryAgentItem {
                id: "windsurf".into(),
                label: "Windsurf".into(),
                dot_color: "#14B8A6".into(),
                chip_bg_color: Some("#112928".into()),
                chip_fg_color: Some("#99F6E4".into()),
                supports_file_monitor: false,
                description: "Windsurf Cascade Hook 上报来源".into(),
                docs_url: None,
            },
        ],
        tag_scripts: vec![
            RegistryTagScriptItem {
                id: "deepseek-balance".into(),
                name: "DeepSeek 账户余额".into(),
                description: "定时查询 DeepSeek API 账户可用余额（需填入个人 API Key）".into(),
                version: "1.0.0".into(),
                interval_sec: 300,
                bg_color: "#4F46E5".into(),
                fg_color: "#FFFFFF".into(),
                script_code: r#"// DeepSeek 账户余额查询（请替换下方 API Key）
function main() {
  const apiKey = "sk-your-deepseek-key";
  if (!apiKey || apiKey === "sk-your-deepseek-key") {
    throw new Error("请先在脚本中填入你的 DeepSeek API Key");
  }
  const resp = httpGet("https://api.deepseek.com/user/balance", {
    Authorization: "Bearer " + apiKey,
    Accept: "application/json",
  });
  const data = JSON.parse(resp);
  const info = (data.balance_infos && data.balance_infos[0]) || null;
  if (!info) return "DS --";
  return "DS " + info.total_balance + " " + (info.currency || "CNY");
}"#
                .into(),
                min_daemon_version: Some("0.1.0".into()),
            },
            RegistryTagScriptItem {
                id: "usd-cny-rate".into(),
                name: "美元兑人民币汇率".into(),
                description: "通过公开免密汇率接口获取实时 USD/CNY 汇率".into(),
                version: "1.0.0".into(),
                interval_sec: 1800,
                bg_color: "#0F766E".into(),
                fg_color: "#FFFFFF".into(),
                script_code: r#"// USD/CNY 实时汇率（免 API Key）
function main() {
  const resp = httpGet("https://open.er-api.com/v6/latest/USD", {
    Accept: "application/json",
  });
  const data = JSON.parse(resp);
  const cny = data && data.rates && data.rates.CNY;
  if (typeof cny !== "number") throw new Error("汇率数据异常");
  return "USD " + cny.toFixed(2);
}"#
                .into(),
                min_daemon_version: Some("0.1.0".into()),
            },
            RegistryTagScriptItem {
                id: "btc-price".into(),
                name: "BTC 实时价格".into(),
                description: "获取比特币美元实时行情（Binance 公开接口）".into(),
                version: "1.0.0".into(),
                interval_sec: 60,
                bg_color: "#D97706".into(),
                fg_color: "#FFFFFF".into(),
                script_code: r#"// BTC/USDT 实时行情
function main() {
  const resp = httpGet("https://api.binance.com/api/v3/ticker/price?symbol=BTCUSDT", {
    Accept: "application/json",
  });
  const data = JSON.parse(resp);
  const price = Number(data && data.price);
  if (!Number.isFinite(price)) throw new Error("行情解析失败");
  return "BTC $" + Math.round(price).toLocaleString();
}"#
                .into(),
                min_daemon_version: Some("0.1.0".into()),
            },
        ],
        updates: None,
    }
}

fn cache_file_path() -> Option<PathBuf> {
    let base = BaseDirs::new()?;
    Some(
        base.config_dir()
            .join("PeekBit")
            .join("daemon")
            .join("registry-cache.json"),
    )
}

fn save_cache_atomic(cache: &RegistryCacheFile) {
    let Some(path) = cache_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string_pretty(cache) {
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

fn load_cache() -> Option<RegistryCacheFile> {
    let path = cache_file_path()?;
    let text = fs::read_to_string(path).ok()?;
    let parsed: RegistryCacheFile = serde_json::from_str(&text).ok()?;
    if parsed.manifest.schema_version != 1 {
        return None;
    }
    Some(parsed)
}

pub struct RegistryManager {
    state: RwLock<RegistryState>,
}

impl RegistryManager {
    pub fn new() -> Arc<Self> {
        let initial = if let Some(cached) = load_cache() {
            RegistryState {
                manifest: cached.manifest,
                status: "cached".to_string(),
                source_url: cached.source_url,
                synced_at_ms: cached.synced_at_ms,
                etag: cached.etag,
                last_error: None,
            }
        } else {
            RegistryState {
                manifest: baseline_manifest(),
                status: "builtin".to_string(),
                source_url: None,
                synced_at_ms: None,
                etag: None,
                last_error: None,
            }
        };
        Arc::new(Self {
            state: RwLock::new(initial),
        })
    }

    pub fn snapshot(&self) -> RegistryState {
        self.state
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| RegistryState {
                manifest: baseline_manifest(),
                status: "builtin".to_string(),
                source_url: None,
                synced_at_ms: None,
                etag: None,
                last_error: None,
            })
    }

    /// 按 主源 -> 备用源 顺序拉取 manifest.json，支持 ETag 304 与本地原子缓存
    pub fn sync(&self, cfg: &RegistryConfig, force: bool) -> Result<RegistryState, String> {
        let mut bases: Vec<String> = Vec::new();
        let primary = cfg.primary_url.trim().trim_end_matches('/');
        if !primary.is_empty() {
            bases.push(primary.to_string());
        }
        for url in &cfg.fallback_urls {
            let trimmed = url.trim().trim_end_matches('/');
            if !trimmed.is_empty() && !bases.iter().any(|b| b == trimmed) {
                bases.push(trimmed.to_string());
            }
        }
        if bases.is_empty() {
            bases.push(DEFAULT_REGISTRY_PRIMARY_URL.to_string());
        }

        let prev_etag = if force {
            None
        } else {
            self.state.read().ok().and_then(|g| g.etag.clone())
        };

        let client = Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent(format!("PeekBit-Daemon/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

        let mut errors: Vec<String> = Vec::new();

        for base in &bases {
            let manifest_url = format!("{base}/manifest.json");
            let mut req = client.get(&manifest_url).header("Accept", "application/json");
            if let Some(ref etag) = prev_etag {
                req = req.header("If-None-Match", etag);
            }

            match req.send() {
                Ok(resp) if resp.status().as_u16() == 304 => {
                    let now = now_ms();
                    let next = {
                        let mut guard = self.state.write().map_err(|_| "锁异常".to_string())?;
                        guard.status = "synced".to_string();
                        guard.source_url = Some(manifest_url.clone());
                        guard.synced_at_ms = Some(now);
                        guard.last_error = None;
                        save_cache_atomic(&RegistryCacheFile {
                            manifest: guard.manifest.clone(),
                            etag: guard.etag.clone(),
                            source_url: guard.source_url.clone(),
                            synced_at_ms: guard.synced_at_ms,
                        });
                        guard.clone()
                    };
                    info!("规则仓库已是最新 (304): {}", manifest_url);
                    return Ok(next);
                }
                Ok(resp) if resp.status().is_success() => {
                    let etag = resp
                        .headers()
                        .get("etag")
                        .and_then(|v| v.to_str().ok())
                        .map(|s| s.to_string());
                    match resp.json::<RegistryManifest>() {
                        Ok(manifest) => {
                            if manifest.schema_version != 1 {
                                errors.push(format!(
                                    "{manifest_url}: 不支持的 schemaVersion={}",
                                    manifest.schema_version
                                ));
                                continue;
                            }
                            let now = now_ms();
                            let cache = RegistryCacheFile {
                                manifest: manifest.clone(),
                                etag: etag.clone(),
                                source_url: Some(manifest_url.clone()),
                                synced_at_ms: Some(now),
                            };
                            save_cache_atomic(&cache);
                            let next = RegistryState {
                                manifest,
                                status: "synced".to_string(),
                                source_url: Some(manifest_url.clone()),
                                synced_at_ms: Some(now),
                                etag,
                                last_error: None,
                            };
                            if let Ok(mut guard) = self.state.write() {
                                *guard = next.clone();
                            }
                            info!("规则仓库同步成功: {}", manifest_url);
                            return Ok(next);
                        }
                        Err(e) => {
                            errors.push(format!("{manifest_url}: JSON 解析失败 ({e})"));
                        }
                    }
                }
                Ok(resp) => {
                    errors.push(format!(
                        "{manifest_url}: HTTP {}",
                        resp.status().as_u16()
                    ));
                }
                Err(e) => {
                    errors.push(format!("{manifest_url}: 请求失败 ({e})"));
                }
            }
        }

        let err_msg = errors.join("；");
        warn!("规则仓库同步失败，继续使用本地缓存: {}", err_msg);
        if let Ok(mut guard) = self.state.write() {
            guard.status = "error".to_string();
            guard.last_error = Some(err_msg.clone());
        }
        Err(err_msg)
    }
}
