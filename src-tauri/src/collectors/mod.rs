//! 本机零依赖 + 在线互联网标签采集器（IP、网速、硬件性能、Open-Meteo 天气、B站粉丝、GitHub、自定义 ASCII）

use std::collections::{BTreeMap, HashMap};
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local};
use reqwest::blocking::Client;
use serde::Serialize;
use serde_json::Value;
use sysinfo::{Networks, System};

use crate::config::{OnlineTagFormat, OnlineTagItem};
use crate::script_engine::{is_custom_script_tag, ScriptTagScheduler};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagPreviewResult {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_tone: Option<String>, // "ok" | "warn" | "error"
}

#[derive(Clone)]
enum CachedMetric {
    Weather {
        temp_c: i64,
        cond: &'static str,
        city_zh: String,
    },
    WeatherNotFound,
    WeatherApiErr,
    Count(u64),
    Err(&'static str),
}

struct CachedEntry {
    value: CachedMetric,
    fetched_at: Instant,
    ttl: Duration,
}

struct CollectorInner {
    sys: System,
    networks: Networks,
    last_net_sample: Instant,
    last_rx_bytes: u64,
    last_tx_bytes: u64,
    last_rx_bps: f64,
    last_tx_bps: f64,
    http: Client,
    online_cache: HashMap<String, CachedEntry>,
    geo_cache: HashMap<String, Option<(f64, f64, String)>>,
}

pub struct TagCollectorEngine {
    inner: Mutex<CollectorInner>,
    scripts: Arc<ScriptTagScheduler>,
}

impl TagCollectorEngine {
    pub fn new(scripts: Arc<ScriptTagScheduler>) -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let networks = Networks::new_with_refreshed_list();
        let (rx, tx) = sum_network_bytes(&networks);
        let http = Client::builder()
            .timeout(Duration::from_secs(4))
            .user_agent("PeekBit-Daemon/0.1")
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            inner: Mutex::new(CollectorInner {
                sys,
                networks,
                last_net_sample: Instant::now(),
                last_rx_bytes: rx,
                last_tx_bytes: tx,
                last_rx_bps: 0.0,
                last_tx_bps: 0.0,
                http,
                online_cache: HashMap::new(),
                geo_cache: HashMap::new(),
            }),
            scripts,
        }
    }

    /// 刷新本机指标并计算所有已配置标签的当前展示文本（供后台推送直接读取）
    pub fn collect_all(&self, items: &[OnlineTagItem]) -> BTreeMap<String, String> {
        self.collect_with_status(items)
            .into_iter()
            .map(|(k, v)| (k, v.text))
            .collect()
    }

    /// 刷新本机指标并计算所有标签的展示文本及中文状态反馈（供前端 UI 展示）
    pub fn collect_with_status(
        &self,
        items: &[OnlineTagItem],
    ) -> BTreeMap<String, TagPreviewResult> {
        let mut guard = self.inner.lock().unwrap();
        let mut out = BTreeMap::new();

        let need_sys = items.iter().any(|t| t.kind == "sys_load");
        let need_net = items.iter().any(|t| t.kind == "net");

        if need_sys {
            guard.sys.refresh_cpu_usage();
            guard.sys.refresh_memory();
        }
        if need_net {
            guard.networks.refresh(true);
            let elapsed = guard.last_net_sample.elapsed().as_secs_f64();
            // 支持最快 100ms 刷新率
            if elapsed >= 0.08 {
                let (rx, tx) = sum_network_bytes(&guard.networks);
                guard.last_rx_bps = rx.saturating_sub(guard.last_rx_bytes) as f64 / elapsed;
                guard.last_tx_bps = tx.saturating_sub(guard.last_tx_bytes) as f64 / elapsed;
                guard.last_rx_bytes = rx;
                guard.last_tx_bytes = tx;
                guard.last_net_sample = Instant::now();
            }
        }

        let now = Local::now();
        for item in items {
            let fmt = item.format.as_ref();
            let result = match item.kind.as_str() {
                "date" => TagPreviewResult {
                    text: format!("{:02}/{:02}", now.month(), now.day()),
                    status_text: None,
                    status_tone: None,
                },
                "week" => TagPreviewResult {
                    text: weekday_cn(now.weekday().number_from_monday()).to_string(),
                    status_text: None,
                    status_tone: None,
                },
                "lunar" => TagPreviewResult {
                    text: "农历(设备原生)".to_string(),
                    status_text: None,
                    status_tone: None,
                },
                "ip" => {
                    let ip = local_ipv4(&guard.networks).unwrap_or_else(|| "--".into());
                    TagPreviewResult {
                        text: format_ip_tag(&ip, fmt),
                        status_text: None,
                        status_tone: None,
                    }
                }
                "net" => TagPreviewResult {
                    text: format_net_tag(guard.last_rx_bps, guard.last_tx_bps, fmt),
                    status_text: None,
                    status_tone: None,
                },
                "sys_load" => {
                    let cpu = guard.sys.global_cpu_usage().round().clamp(0.0, 100.0) as u32;
                    let total_mem = guard.sys.total_memory().max(1);
                    let used_mem = guard.sys.used_memory();
                    let ram = ((used_mem as f64 / total_mem as f64) * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u32;
                    TagPreviewResult {
                        text: format_hw_tag(cpu, ram, fmt),
                        status_text: None,
                        status_tone: None,
                    }
                }
                "weather" => {
                    let city = item.param.as_deref().unwrap_or("").trim();
                    if city.is_empty() {
                        TagPreviewResult {
                            text: format_weather_fallback(fmt, "--"),
                            status_text: Some("请输入城市名或拼音（如 shanghai）".into()),
                            status_tone: Some("warn".into()),
                        }
                    } else {
                        match fetch_weather_cached(&mut guard, city) {
                            CachedMetric::Weather {
                                temp_c,
                                cond,
                                city_zh,
                            } => TagPreviewResult {
                                text: format_weather_tag(temp_c, cond, fmt),
                                status_text: Some(format!("已获取 {city_zh} 天气数据")),
                                status_tone: Some("ok".into()),
                            },
                            CachedMetric::WeatherNotFound => TagPreviewResult {
                                text: format_weather_fallback(fmt, "N/A"),
                                status_text: Some("未找到该城市，请检查拼写".into()),
                                status_tone: Some("warn".into()),
                            },
                            CachedMetric::WeatherApiErr => TagPreviewResult {
                                text: format_weather_fallback(fmt, "ERR"),
                                status_text: Some("天气数据接口异常，请检查网络".into()),
                                status_tone: Some("error".into()),
                            },
                            _ => TagPreviewResult {
                                text: format_weather_fallback(fmt, "--"),
                                status_text: None,
                                status_tone: None,
                            },
                        }
                    }
                }
                "bilibili" => {
                    let uid = item.param.as_deref().unwrap_or("").trim();
                    if uid.is_empty() {
                        TagPreviewResult {
                            text: format_count_fallback(fmt, "BILI ", "--"),
                            status_text: Some("请输入 B 站 UP 主数字 UID".into()),
                            status_tone: Some("warn".into()),
                        }
                    } else {
                        match fetch_bilibili_cached(&mut guard, uid) {
                            CachedMetric::Count(n) => TagPreviewResult {
                                text: format_count_tag(n, fmt, "BILI "),
                                status_text: Some(format!("已获取粉丝数据：{n}")),
                                status_tone: Some("ok".into()),
                            },
                            CachedMetric::Err(e) => TagPreviewResult {
                                text: format_count_fallback(fmt, "BILI ", e),
                                status_text: Some("B 站接口异常或 UID 无效".into()),
                                status_tone: Some("error".into()),
                            },
                            _ => TagPreviewResult {
                                text: format_count_fallback(fmt, "BILI ", "--"),
                                status_text: None,
                                status_tone: None,
                            },
                        }
                    }
                }
                "github" => {
                    let target = item.param.as_deref().unwrap_or("").trim();
                    if target.is_empty() {
                        TagPreviewResult {
                            text: format_count_fallback(fmt, "GH ", "--"),
                            status_text: Some("请输入仓库链接或用户名".into()),
                            status_tone: Some("warn".into()),
                        }
                    } else {
                        match fetch_github_cached(&mut guard, target) {
                            CachedMetric::Count(n) => TagPreviewResult {
                                text: format_count_tag(n, fmt, "GH "),
                                status_text: Some(format!("已获取 GitHub 数据：{n}")),
                                status_tone: Some("ok".into()),
                            },
                            CachedMetric::Err(e) => TagPreviewResult {
                                text: format_count_fallback(fmt, "GH ", e),
                                status_text: Some("GitHub 接口异常或地址无效".into()),
                                status_tone: Some("error".into()),
                            },
                            _ => TagPreviewResult {
                                text: format_count_fallback(fmt, "GH ", "--"),
                                status_text: None,
                                status_tone: None,
                            },
                        }
                    }
                }
                "custom" => {
                    if is_custom_script_tag(item) {
                        self.scripts.get_preview(item)
                    } else {
                        let bytes = crate::protocol::ufw1::sanitize_utf8_bmp_bytes(
                            item.param.as_deref().unwrap_or(""),
                            40,
                        );
                        let clean = String::from_utf8(bytes).unwrap_or_default();
                        TagPreviewResult {
                            text: if clean.trim().is_empty() {
                                "PEEKBIT".to_string()
                            } else {
                                clean
                            },
                            status_text: None,
                            status_tone: None,
                        }
                    }
                }
                _ => TagPreviewResult {
                    text: "--".to_string(),
                    status_text: None,
                    status_tone: None,
                },
            };
            out.insert(item.id.clone(), result);
        }

        out
    }
}

fn sum_network_bytes(networks: &Networks) -> (u64, u64) {
    let mut rx = 0u64;
    let mut tx = 0u64;
    for (name, data) in networks {
        let lower = name.to_lowercase();
        if lower.contains("loopback") {
            continue;
        }
        rx = rx.saturating_add(data.total_received());
        tx = tx.saturating_add(data.total_transmitted());
    }
    (rx, tx)
}

fn is_usable_lan_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    !ip.is_loopback()
        && !(o[0] == 169 && o[1] == 254)
        && !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
        && !ip.is_unspecified()
}

fn local_ipv4(networks: &Networks) -> Option<String> {
    let mut fallback: Option<std::net::Ipv4Addr> = None;
    for (name, data) in networks {
        let lower = name.to_lowercase();
        if lower.contains("loopback")
            || lower.contains("clash")
            || lower.contains("mihomo")
            || lower.contains("meta")
            || lower.contains("wintun")
            || lower.contains("tun")
            || lower.contains("vethernet")
            || lower.contains("tailscale")
            || lower.contains("vmware")
            || lower.contains("virtualbox")
        {
            continue;
        }
        for net in data.ip_networks() {
            if let std::net::IpAddr::V4(v4) = net.addr {
                if is_usable_lan_ipv4(v4) {
                    let o = v4.octets();
                    if o[0] == 192 && o[1] == 168 {
                        return Some(v4.to_string());
                    }
                    if fallback.is_none() {
                        fallback = Some(v4);
                    }
                }
            }
        }
    }
    if let Some(ip) = fallback {
        return Some(ip.to_string());
    }
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

pub fn format_ip_tag(ip: &str, fmt: Option<&OnlineTagFormat>) -> String {
    let mode = fmt.and_then(|f| f.mode.as_deref()).unwrap_or("full");
    // 留空 primaryPrefix 表示仅显示 IP 数字
    let prefix = match fmt.and_then(|f| f.primary_prefix.as_deref()) {
        Some(p) => p,
        None => "IP ",
    };
    let display_ip = if mode == "compact" {
        if let Some(rest) = ip.strip_prefix("192.168.") {
            rest
        } else {
            let parts: Vec<&str> = ip.split('.').collect();
            if parts.len() == 4 {
                ip.split_once('.')
                    .and_then(|(_, r)| r.split_once('.'))
                    .map(|(_, tail)| tail)
                    .unwrap_or(ip)
            } else {
                ip
            }
        }
    } else {
        ip
    };
    let suffix = fmt.and_then(|f| f.suffix.as_deref()).unwrap_or("");
    format!("{prefix}{display_ip}{suffix}")
        .trim()
        .chars()
        .take(40)
        .collect()
}

/// 智能网速精度：>=100 取整，10..100 留 1 位小数，<10 留 2 位小数（0 显 0），兼顾固定大单位可读性与小屏宽度
fn format_smart_number(v: f64) -> String {
    if v < 0.005 {
        "0".to_string()
    } else if v >= 100.0 {
        format!("{:.0}", v)
    } else if v >= 10.0 {
        format!("{:.1}", v)
    } else {
        format!("{:.2}", v)
    }
}

pub fn format_speed_with_unit(bytes_per_sec: f64, fmt: Option<&OnlineTagFormat>) -> String {
    let is_bit = fmt.and_then(|f| f.net_basis.as_deref()) == Some("bit");
    let scale = fmt.and_then(|f| f.net_scale.as_deref()).unwrap_or("auto");

    let (base_val, k_div, m_div, g_div, def_k, def_m, def_g) = if is_bit {
        (
            bytes_per_sec * 8.0,
            1_000.0,
            1_000_000.0,
            1_000_000_000.0,
            "Kb",
            "Mb",
            "Gb",
        )
    } else {
        (
            bytes_per_sec,
            1024.0,
            1_048_576.0,
            1_073_741_824.0,
            "KB/s",
            "MB/s",
            "GB/s",
        )
    };

    let unit_k = fmt
        .and_then(|f| f.unit_k.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(def_k);
    let unit_m = fmt
        .and_then(|f| f.unit_m.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(def_m);
    let unit_g = fmt
        .and_then(|f| f.unit_g.as_deref())
        .filter(|s| !s.is_empty())
        .unwrap_or(def_g);

    let (val, unit) = match scale {
        "k" => (base_val / k_div, unit_k),
        "m" => (base_val / m_div, unit_m),
        "g" => (base_val / g_div, unit_g),
        _ => {
            if base_val >= g_div {
                (base_val / g_div, unit_g)
            } else if base_val >= m_div {
                (base_val / m_div, unit_m)
            } else {
                (base_val / k_div, unit_k)
            }
        }
    };

    format!("{}{unit}", format_smart_number(val))
}

pub fn format_hw_tag(cpu: u32, ram: u32, fmt: Option<&OnlineTagFormat>) -> String {
    let mode = fmt.and_then(|f| f.mode.as_deref()).unwrap_or("both");
    let show_percent = fmt.and_then(|f| f.show_percent).unwrap_or(true);
    let show_prefix = fmt.and_then(|f| f.show_prefix).unwrap_or(true);
    let cpu_prefix = if show_prefix {
        fmt.and_then(|f| f.primary_prefix.as_deref())
            .unwrap_or("CPU ")
    } else {
        ""
    };
    let ram_prefix = if show_prefix {
        fmt.and_then(|f| f.secondary_prefix.as_deref())
            .unwrap_or("RAM ")
    } else {
        ""
    };
    let suffix = fmt.and_then(|f| f.suffix.as_deref()).unwrap_or("");
    let pct = if show_percent { "%" } else { "" };

    let raw = match mode {
        "cpu" => format!("{cpu_prefix}{cpu}{pct}{suffix}"),
        "ram" => format!("{ram_prefix}{ram}{pct}{suffix}"),
        "rotate" => {
            let interval = fmt.and_then(|f| f.rotate_sec).unwrap_or(3).clamp(1, 60) as u64;
            let now_sec = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if (now_sec / interval) % 2 == 0 {
                format!("{cpu_prefix}{cpu}{pct}{suffix}")
            } else {
                format!("{ram_prefix}{ram}{pct}{suffix}")
            }
        }
        _ => format!("{cpu_prefix}{cpu}{pct} {ram_prefix}{ram}{pct}{suffix}"),
    };
    raw.trim().chars().take(40).collect()
}

pub fn format_net_tag(rx_bps: f64, tx_bps: f64, fmt: Option<&OnlineTagFormat>) -> String {
    let mode = fmt.and_then(|f| f.mode.as_deref()).unwrap_or("both");
    let show_prefix = fmt.and_then(|f| f.show_prefix).unwrap_or(true);
    let dn_prefix = if show_prefix {
        fmt.and_then(|f| f.primary_prefix.as_deref()).unwrap_or("D")
    } else {
        ""
    };
    let up_prefix = if show_prefix {
        fmt.and_then(|f| f.secondary_prefix.as_deref())
            .unwrap_or("U")
    } else {
        ""
    };
    let suffix = fmt.and_then(|f| f.suffix.as_deref()).unwrap_or("");
    let dn = format_speed_with_unit(rx_bps, fmt);
    let up = format_speed_with_unit(tx_bps, fmt);

    let raw = match mode {
        "down" => format!("{dn_prefix}{dn}{suffix}"),
        "up" => format!("{up_prefix}{up}{suffix}"),
        "auto" => {
            if tx_bps > rx_bps {
                format!("{up_prefix}{up}{suffix}")
            } else {
                format!("{dn_prefix}{dn}{suffix}")
            }
        }
        _ => format!("{dn_prefix}{dn} {up_prefix}{up}{suffix}"),
    };
    raw.trim().chars().take(40).collect()
}

pub fn format_weather_tag(temp_c: i64, cond: &str, fmt: Option<&OnlineTagFormat>) -> String {
    let mode = fmt.and_then(|f| f.mode.as_deref()).unwrap_or("temp_cond");
    let prefix = fmt.and_then(|f| f.primary_prefix.as_deref()).unwrap_or("");
    let unit = fmt.and_then(|f| f.suffix.as_deref()).unwrap_or("℃");
    let raw = match mode {
        "temp_only" => format!("{prefix}{temp_c}{unit}"),
        _ => format!("{prefix}{temp_c}{unit} {cond}"),
    };
    raw.trim().chars().take(40).collect()
}

fn format_weather_fallback(fmt: Option<&OnlineTagFormat>, status: &str) -> String {
    let prefix = fmt.and_then(|f| f.primary_prefix.as_deref()).unwrap_or("WX ");
    format!("{prefix}{status}")
        .trim()
        .chars()
        .take(40)
        .collect()
}

pub fn format_count_tag(n: u64, fmt: Option<&OnlineTagFormat>, default_prefix: &str) -> String {
    let mode = fmt.and_then(|f| f.mode.as_deref()).unwrap_or("k");
    let prefix = match fmt.and_then(|f| f.primary_prefix.as_deref()) {
        Some(p) => p,
        None => default_prefix,
    };
    let suffix = fmt.and_then(|f| f.suffix.as_deref()).unwrap_or("");
    let num_str = match mode {
        "raw" => n.to_string(),
        "w" => {
            if n >= 10_000 {
                format!("{:.2}W", n as f64 / 10_000.0)
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
                    .replace("W", "")
                    + "W"
            } else {
                n.to_string()
            }
        }
        _ => {
            if n >= 1_000_000 {
                format!("{:.1}M", n as f64 / 1_000_000.0)
            } else if n >= 1000 {
                format!("{:.1}K", n as f64 / 1000.0)
            } else {
                n.to_string()
            }
        }
    };
    format!("{prefix}{num_str}{suffix}")
        .trim()
        .chars()
        .take(40)
        .collect()
}

fn format_count_fallback(
    fmt: Option<&OnlineTagFormat>,
    default_prefix: &str,
    status: &str,
) -> String {
    let prefix = match fmt.and_then(|f| f.primary_prefix.as_deref()) {
        Some(p) => p,
        None => default_prefix,
    };
    format!("{prefix}{status}")
        .trim()
        .chars()
        .take(40)
        .collect()
}

fn weekday_cn(day: u32) -> &'static str {
    match day {
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        6 => "周六",
        _ => "周日",
    }
}

fn weather_code_ascii(code: i64) -> &'static str {
    match code {
        0 => "SUN",
        1..=3 => "CLOUD",
        45 | 48 => "FOG",
        51..=67 | 80..=82 => "RAIN",
        71..=77 | 85..=86 => "SNOW",
        95..=99 => "STORM",
        _ => "FINE",
    }
}

/// 解析用户输入的 GitHub 链接或短名：
/// 支持 `https://github.com/owner/repo`、`github.com/owner/repo.git`、`owner/repo`、`https://github.com/user`、`user`
pub fn parse_github_target(input: &str) -> Option<(bool, String)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let path = without_scheme
        .strip_prefix("www.github.com/")
        .or_else(|| without_scheme.strip_prefix("github.com/"))
        .unwrap_or(without_scheme);
    let clean_path = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');
    let segments: Vec<&str> = clean_path.split('/').filter(|s| !s.is_empty()).collect();
    match segments.as_slice() {
        [user] => Some((false, (*user).to_string())),
        [owner, repo, ..] => {
            let repo_clean = repo.strip_suffix(".git").unwrap_or(repo);
            if repo_clean.is_empty() {
                Some((false, (*owner).to_string()))
            } else {
                Some((true, format!("{owner}/{repo_clean}")))
            }
        }
        _ => None,
    }
}

fn fetch_weather_cached(inner: &mut CollectorInner, city: &str) -> CachedMetric {
    let key = format!("weather:{city}");
    if let Some(c) = inner.online_cache.get(&key) {
        if c.fetched_at.elapsed() < c.ttl {
            return c.value.clone();
        }
    }

    // 1. 地理编码：language=zh 直接拿到中文城市名，明确区分「拼写错误/查无此城」与「网络接口异常」
    let geo_res: Result<Option<(f64, f64, String)>, ()> = if let Some(cached) = inner.geo_cache.get(city) {
        Ok(cached.clone())
    } else {
        match inner
            .http
            .get("https://geocoding-api.open-meteo.com/v1/search")
            .query(&[
                ("name", city),
                ("count", "1"),
                ("language", "zh"),
                ("format", "json"),
            ])
            .send()
            .and_then(|r| r.json::<Value>())
        {
            Ok(resp) => {
                let found = resp
                    .get("results")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|first| {
                        let lat = first.get("latitude")?.as_f64()?;
                        let lon = first.get("longitude")?.as_f64()?;
                        let zh_name = first
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(city)
                            .to_string();
                        Some((lat, lon, zh_name))
                    });
                inner.geo_cache.insert(city.to_string(), found.clone());
                Ok(found)
            }
            Err(_) => Err(()),
        }
    };

    let (value, ttl) = match geo_res {
        Err(()) => (CachedMetric::WeatherApiErr, Duration::from_secs(30)),
        Ok(None) => (CachedMetric::WeatherNotFound, Duration::from_secs(60)),
        Ok(Some((lat, lon, city_zh))) => {
            let wx_res = inner
                .http
                .get("https://api.open-meteo.com/v1/forecast")
                .query(&[
                    ("latitude", lat.to_string()),
                    ("longitude", lon.to_string()),
                    ("current", "temperature_2m,weather_code".to_string()),
                ])
                .send()
                .and_then(|r| r.json::<Value>());
            match wx_res {
                Ok(wx) => {
                    if let Some(cur) = wx.get("current") {
                        if let Some(temp_f) = cur.get("temperature_2m").and_then(Value::as_f64) {
                            let temp_c = temp_f.round() as i64;
                            let code = cur
                                .get("weather_code")
                                .and_then(Value::as_i64)
                                .unwrap_or(0);
                            (
                                CachedMetric::Weather {
                                    temp_c,
                                    cond: weather_code_ascii(code),
                                    city_zh,
                                },
                                Duration::from_secs(15 * 60),
                            )
                        } else {
                            (CachedMetric::WeatherApiErr, Duration::from_secs(30))
                        }
                    } else {
                        (CachedMetric::WeatherApiErr, Duration::from_secs(30))
                    }
                }
                Err(_) => (CachedMetric::WeatherApiErr, Duration::from_secs(30)),
            }
        }
    };

    inner.online_cache.insert(
        key,
        CachedEntry {
            value: value.clone(),
            fetched_at: Instant::now(),
            ttl,
        },
    );
    value
}

fn fetch_bilibili_cached(inner: &mut CollectorInner, uid: &str) -> CachedMetric {
    let key = format!("bili:{uid}");
    if let Some(c) = inner.online_cache.get(&key) {
        if c.fetched_at.elapsed() < c.ttl {
            return c.value.clone();
        }
    }

    let fetched = (|| -> Option<CachedMetric> {
        let resp: Value = inner
            .http
            .get("https://api.bilibili.com/x/relation/stat")
            .query(&[("vmid", uid)])
            .send()
            .ok()?
            .json()
            .ok()?;
        let follower = resp.get("data")?.get("follower")?.as_u64()?;
        Some(CachedMetric::Count(follower))
    })();

    let (value, ttl) = match fetched {
        Some(v) => (v, Duration::from_secs(5 * 60)),
        None => (CachedMetric::Err("ERR"), Duration::from_secs(60)),
    };
    inner.online_cache.insert(
        key,
        CachedEntry {
            value: value.clone(),
            fetched_at: Instant::now(),
            ttl,
        },
    );
    value
}

fn fetch_github_cached(inner: &mut CollectorInner, target: &str) -> CachedMetric {
    let Some((is_repo, clean)) = parse_github_target(target) else {
        return CachedMetric::Err("ERR");
    };
    let key = format!("gh:{is_repo}:{clean}");
    if let Some(c) = inner.online_cache.get(&key) {
        if c.fetched_at.elapsed() < c.ttl {
            return c.value.clone();
        }
    }

    let fetched = (|| -> Option<CachedMetric> {
        if is_repo {
            let url = format!("https://api.github.com/repos/{clean}");
            let resp: Value = inner.http.get(&url).send().ok()?.json().ok()?;
            let stars = resp.get("stargazers_count")?.as_u64()?;
            Some(CachedMetric::Count(stars))
        } else {
            let url = format!("https://api.github.com/users/{clean}");
            let resp: Value = inner.http.get(&url).send().ok()?.json().ok()?;
            let followers = resp.get("followers")?.as_u64()?;
            Some(CachedMetric::Count(followers))
        }
    })();

    let (value, ttl) = match fetched {
        Some(v) => (v, Duration::from_secs(10 * 60)),
        None => (CachedMetric::Err("ERR"), Duration::from_secs(60)),
    };
    inner.online_cache.insert(
        key,
        CachedEntry {
            value: value.clone(),
            fetched_at: Instant::now(),
            ttl,
        },
    );
    value
}

/// 将在线标签列表映射为固件 (tag_id, Option<dynamic_text>, bg_hex, fg_hex)
pub fn resolve_tag_assignments(
    items: &[OnlineTagItem],
    previews: &BTreeMap<String, String>,
) -> Vec<(u8, Option<String>, String, String)> {
    let mut used_ids: Vec<u8> = Vec::new();
    let mut next_custom_id: u8 = 9;
    let mut out = Vec::new();

    for item in items.iter().filter(|t| t.enabled).take(5) {
        let native_id: Option<u8> = match item.kind.as_str() {
            "date" => Some(1),
            "week" => Some(2),
            "lunar" => Some(3),
            _ => None,
        };

        let tag_id = match native_id {
            Some(id) if !used_ids.contains(&id) => id,
            _ => {
                while next_custom_id <= 13 && used_ids.contains(&next_custom_id) {
                    next_custom_id += 1;
                }
                if next_custom_id > 13 {
                    continue;
                }
                let id = next_custom_id;
                next_custom_id += 1;
                id
            }
        };
        used_ids.push(tag_id);

        let dynamic_text = if tag_id <= 3 {
            None
        } else {
            Some(previews.get(&item.id).cloned().unwrap_or_else(|| "--".into()))
        };
        out.push((tag_id, dynamic_text, item.bg_color.clone(), item.fg_color.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ip_compact_and_empty_prefix() {
        let compact_no_prefix = OnlineTagFormat {
            mode: Some("compact".into()),
            primary_prefix: Some("".into()),
            ..Default::default()
        };
        assert_eq!(
            format_ip_tag("192.168.10.127", Some(&compact_no_prefix)),
            "10.127"
        );
        assert_eq!(format_ip_tag("192.168.10.127", None), "IP 192.168.10.127");
    }

    #[test]
    fn github_url_parsing() {
        assert_eq!(
            parse_github_target("https://github.com/tauri-apps/tauri"),
            Some((true, "tauri-apps/tauri".into()))
        );
        assert_eq!(
            parse_github_target("https://github.com/torvalds/"),
            Some((false, "torvalds".into()))
        );
        assert_eq!(
            parse_github_target("aoang-git/PeekBit.git"),
            Some((true, "aoang-git/PeekBit".into()))
        );
    }

    #[test]
    fn count_units_k_w_raw() {
        let fmt_w = OnlineTagFormat {
            mode: Some("w".into()),
            primary_prefix: Some("FANS ".into()),
            ..Default::default()
        };
        assert_eq!(format_count_tag(12500, Some(&fmt_w), "BILI "), "FANS 1.25W");

        let fmt_raw = OnlineTagFormat {
            mode: Some("raw".into()),
            primary_prefix: Some("".into()),
            ..Default::default()
        };
        assert_eq!(format_count_tag(12500, Some(&fmt_raw), "BILI "), "12500");
    }

    #[test]
    fn net_speed_byte_bit_auto_and_fixed_units() {
        // 512 KB/s: 字节自动 -> 512KB/s；字节固定 MB/s -> 0.50MB/s
        let byte_auto = OnlineTagFormat {
            net_basis: Some("byte".into()),
            net_scale: Some("auto".into()),
            ..Default::default()
        };
        assert_eq!(
            format_speed_with_unit(512.0 * 1024.0, Some(&byte_auto)),
            "512KB/s"
        );

        let byte_fixed_m = OnlineTagFormat {
            net_basis: Some("byte".into()),
            net_scale: Some("m".into()),
            ..Default::default()
        };
        assert_eq!(
            format_speed_with_unit(512.0 * 1024.0, Some(&byte_fixed_m)),
            "0.50MB/s"
        );

        // 1.25 MB/s = 10 Mbps：比特自动默认 Mb -> 10.0Mb；自定义 Mbps -> 10.0Mbps
        let bit_custom = OnlineTagFormat {
            net_basis: Some("bit".into()),
            net_scale: Some("auto".into()),
            unit_m: Some("Mbps".into()),
            ..Default::default()
        };
        assert_eq!(
            format_speed_with_unit(1_250_000.0, Some(&bit_custom)),
            "10.0Mbps"
        );
    }
}
