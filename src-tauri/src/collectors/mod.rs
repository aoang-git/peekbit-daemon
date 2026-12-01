//! 本机零依赖 + 在线互联网标签采集器（IP、网速、CPU/内存、Open-Meteo 天气、B站粉丝、GitHub、自定义 ASCII）

use std::collections::{BTreeMap, HashMap};
use std::net::UdpSocket;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local};
use reqwest::blocking::Client;
use serde_json::Value;
use sysinfo::{Networks, System};

use crate::config::OnlineTagItem;

struct CachedValue {
    text: String,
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
    online_cache: HashMap<String, CachedValue>,
    geo_cache: HashMap<String, (f64, f64, String)>,
}

pub struct TagCollectorEngine {
    inner: Mutex<CollectorInner>,
}

impl TagCollectorEngine {
    pub fn new() -> Self {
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
        }
    }

    /// 刷新本机指标并计算所有已配置标签的当前展示文本（返回 tag.id -> 展示文本）
    pub fn collect_all(&self, items: &[OnlineTagItem]) -> BTreeMap<String, String> {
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
            if elapsed >= 0.8 {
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
            let text = match item.kind.as_str() {
                "date" => format!("{:02}/{:02}", now.month(), now.day()),
                "week" => weekday_cn(now.weekday().number_from_monday()).to_string(),
                "lunar" => "农历(设备原生)".to_string(),
                "ip" => format!(
                    "IP {}",
                    local_ipv4(&guard.networks).unwrap_or_else(|| "--".into())
                ),
                "net" => format!(
                    "D{} U{}",
                    format_speed(guard.last_rx_bps),
                    format_speed(guard.last_tx_bps)
                ),
                "sys_load" => {
                    let cpu = guard.sys.global_cpu_usage().round().clamp(0.0, 100.0) as u32;
                    let total_mem = guard.sys.total_memory().max(1);
                    let used_mem = guard.sys.used_memory();
                    let ram = ((used_mem as f64 / total_mem as f64) * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u32;
                    format!("CPU {cpu}% RAM {ram}%")
                }
                "weather" => {
                    let city = item.param.as_deref().unwrap_or("").trim();
                    if city.is_empty() {
                        "WEATHER --".to_string()
                    } else {
                        fetch_weather_cached(&mut guard, city)
                    }
                }
                "bilibili" => {
                    let uid = item.param.as_deref().unwrap_or("").trim();
                    if uid.is_empty() {
                        "BILI --".to_string()
                    } else {
                        fetch_bilibili_cached(&mut guard, uid)
                    }
                }
                "github" => {
                    let target = item.param.as_deref().unwrap_or("").trim();
                    if target.is_empty() {
                        "GH --".to_string()
                    } else {
                        fetch_github_cached(&mut guard, target)
                    }
                }
                "custom" => {
                    let clean: String = item
                        .param
                        .as_deref()
                        .unwrap_or("")
                        .chars()
                        .filter(|c| c.is_ascii() && !c.is_ascii_control())
                        .take(40)
                        .collect();
                    if clean.is_empty() {
                        "PEEKBIT".to_string()
                    } else {
                        clean
                    }
                }
                _ => "--".to_string(),
            };
            out.insert(item.id.clone(), text);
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
    // 排除回环 127/8、APIPA 169.254/16、代理 TUN 常用 198.18.0.0/15
    !ip.is_loopback()
        && !(o[0] == 169 && o[1] == 254)
        && !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
        && !ip.is_unspecified()
}

fn local_ipv4(networks: &Networks) -> Option<String> {
    // 1. 优先从物理/局域网网卡读取真实私网 IPv4（跳过 Clash/Mihomo TUN 等虚拟网卡）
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
    // 2. 兜底通过 UDP 路由表获取
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

fn format_speed(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{:.1}M", bps / 1_048_576.0)
    } else if bps >= 1024.0 {
        format!("{:.0}K", bps / 1024.0)
    } else {
        format!("{:.0}B", bps)
    }
}

fn format_compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1000 {
        format!("{:.1}K", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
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

fn fetch_weather_cached(inner: &mut CollectorInner, city: &str) -> String {
    let key = format!("weather:{city}");
    if let Some(c) = inner.online_cache.get(&key) {
        if c.fetched_at.elapsed() < c.ttl {
            return c.text.clone();
        }
    }

    let fetched = (|| -> Option<String> {
        let (lat, lon, short_name) = if let Some(geo) = inner.geo_cache.get(city) {
            geo.clone()
        } else {
            let resp: Value = inner
                .http
                .get("https://geocoding-api.open-meteo.com/v1/search")
                .query(&[("name", city), ("count", "1"), ("language", "en"), ("format", "json")])
                .send()
                .ok()?
                .json()
                .ok()?;
            let first = resp.get("results")?.as_array()?.first()?;
            let lat = first.get("latitude")?.as_f64()?;
            let lon = first.get("longitude")?.as_f64()?;
            let name = first
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("CITY")
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(8)
                .collect::<String>()
                .to_uppercase();
            let geo = (lat, lon, if name.is_empty() { "WX".into() } else { name });
            inner.geo_cache.insert(city.to_string(), geo.clone());
            geo
        };

        let wx: Value = inner
            .http
            .get("https://api.open-meteo.com/v1/forecast")
            .query(&[
                ("latitude", lat.to_string()),
                ("longitude", lon.to_string()),
                ("current", "temperature_2m,weather_code".to_string()),
            ])
            .send()
            .ok()?
            .json()
            .ok()?;
        let cur = wx.get("current")?;
        let temp = cur.get("temperature_2m")?.as_f64()?.round() as i64;
        let code = cur.get("weather_code")?.as_i64().unwrap_or(0);
        Some(format!("{short_name} {temp}C {}", weather_code_ascii(code)))
    })();

    let (text, ttl) = match fetched {
        Some(v) => (v, Duration::from_secs(15 * 60)),
        None => ("WX ERR".to_string(), Duration::from_secs(60)),
    };
    inner.online_cache.insert(
        key,
        CachedValue {
            text: text.clone(),
            fetched_at: Instant::now(),
            ttl,
        },
    );
    text
}

fn fetch_bilibili_cached(inner: &mut CollectorInner, uid: &str) -> String {
    let key = format!("bili:{uid}");
    if let Some(c) = inner.online_cache.get(&key) {
        if c.fetched_at.elapsed() < c.ttl {
            return c.text.clone();
        }
    }

    let fetched = (|| -> Option<String> {
        let resp: Value = inner
            .http
            .get("https://api.bilibili.com/x/relation/stat")
            .query(&[("vmid", uid)])
            .send()
            .ok()?
            .json()
            .ok()?;
        let follower = resp.get("data")?.get("follower")?.as_u64()?;
        Some(format!("BILI {}", format_compact_count(follower)))
    })();

    let (text, ttl) = match fetched {
        Some(v) => (v, Duration::from_secs(5 * 60)),
        None => ("BILI ERR".to_string(), Duration::from_secs(60)),
    };
    inner.online_cache.insert(
        key,
        CachedValue {
            text: text.clone(),
            fetched_at: Instant::now(),
            ttl,
        },
    );
    text
}

fn fetch_github_cached(inner: &mut CollectorInner, target: &str) -> String {
    let key = format!("gh:{target}");
    if let Some(c) = inner.online_cache.get(&key) {
        if c.fetched_at.elapsed() < c.ttl {
            return c.text.clone();
        }
    }

    let fetched = (|| -> Option<String> {
        let clean = target.trim_matches('/');
        if clean.contains('/') {
            let url = format!("https://api.github.com/repos/{clean}");
            let resp: Value = inner.http.get(&url).send().ok()?.json().ok()?;
            let stars = resp.get("stargazers_count")?.as_u64()?;
            Some(format!("GH {}*", format_compact_count(stars)))
        } else {
            let url = format!("https://api.github.com/users/{clean}");
            let resp: Value = inner.http.get(&url).send().ok()?.json().ok()?;
            let followers = resp.get("followers")?.as_u64()?;
            Some(format!("GH {}", format_compact_count(followers)))
        }
    })();

    let (text, ttl) = match fetched {
        Some(v) => (v, Duration::from_secs(10 * 60)),
        None => ("GH ERR".to_string(), Duration::from_secs(60)),
    };
    inner.online_cache.insert(
        key,
        CachedValue {
            text: text.clone(),
            fetched_at: Instant::now(),
            ttl,
        },
    );
    text
}

/// 将在线标签列表映射为固件 (tag_id, Option<dynamic_text>, bg_hex, fg_hex)
/// - date / week / lunar -> 原生 tag_id 1..=3（固件中文渲染）
/// - 其余所有动态标签（ip/net/sys_load/weather/bilibili/github/custom）-> tag_id 9..=13
///   使用 0x33 type=0x11 (ASCII_STYLED) 随包带 bg/fg 配色与任意 ASCII 文本，纯 RAM 零 Flash 擦写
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
            None // 日期/星期/农历由固件原生渲染
        } else {
            Some(previews.get(&item.id).cloned().unwrap_or_else(|| "--".into()))
        };
        out.push((tag_id, dynamic_text, item.bg_color.clone(), item.fg_color.clone()));
    }
    out
}
