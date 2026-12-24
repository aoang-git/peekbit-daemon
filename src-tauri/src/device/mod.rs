//! USB 串口枚举、UFW1 握手连接、心跳守护、手动断开锁存与连接提示音

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use serialport::{SerialPort, SerialPortType};
use thiserror::Error;
use tracing::{info, warn};

use crate::config::DaemonConfig;
use crate::protocol::bottom_canvas::{
    encode_rgba_to_bottom_canvas, EncodedBottomCanvas, BOTTOM_CANVAS_H, BOTTOM_CANVAS_W,
    BOTTOM_CANVAS_WRITE_CHUNK_MAX, FLAG_COMPOSITE_LOCAL, FLAG_PERSIST_FLASH, TARGET_AGENT,
    TARGET_FLASH, TARGET_HOME, WRITE_FLAG_FINAL,
};
use crate::protocol::crc32c::crc32c;
use crate::protocol::sgpk::{decode_sgpk_v3, encode_base64};
use crate::protocol::ufw1::{
    self, build_buzzer_play_payload, build_canvas_begin_payload_with_flags,
    build_canvas_clear_payload, build_canvas_write_payload, build_get_face_catalog_payload,
    build_get_font_charset_payload, build_hello_payload, build_media_info_payload,
    build_media_read_payload, build_set_brightness_payload, build_set_brightness_preview_payload,
    build_set_device_settings_payload, build_set_face_ext_payload, build_set_home_payload,
    build_set_persist_tag_payload, build_set_styled_tag_payload,
    build_set_tag_color_profile_payload, build_set_tag_payload, build_set_time_payload,
    build_status_clear_payload, build_status_set_v2_payload, cmd, connect_success_beep_payload,
    decode_response_frame, encode_wire_frame, hex_to_rgb565, parse_brightness_response,
    parse_caps_response, parse_clock_style_card_enabled, parse_device_settings_response,
    parse_face_ext_response, parse_font_charset_response, parse_get_face_catalog_response,
    parse_hello_response, parse_media_info_response, parse_media_read_response,
    parse_persist_tags_response, parse_tag_color_profile_response, rgb565_to_hex, BrightnessData,
    BuzzerStep, DeviceCaps, DeviceSettingsData, FaceExtData, HelloInfo, PersistTagSlot,
    PersistTagsData, ProtocolError, StatusSetV2Params, Ufw1Response, FACE_WIRE_CUSTOM_BASE,
    FEATURE_BOTTOM_CANVAS, FEATURE_BOTTOM_CANVAS_FLASH_PERSIST,
    FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM, RESOURCE_MAX_CHUNK_BYTES,
};
use crate::renderer::{
    format_today_lunar_label, hex_to_rgb8, render_agent_bottom_rgba, render_alert_takeover_rgba,
    render_home_footer_rgba, render_offline_custom_strip_rgba, rgb565_to_rgb8,
    AgentBottomRenderSpec, AgentChipRenderSpec, FooterChipRenderSpec,
};

pub const PEEKBIT_VID: u16 = 0x36B7;
pub const PEEKBIT_PID_APP: u16 = 0xFF10;
pub const PEEKBIT_PID_BOOT: u16 = 0xFF11;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialPortInfo {
    pub port_name: String,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub product: Option<String>,
    pub serial_number: Option<String>,
    pub is_peekbit: bool,
    pub mode_hint: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirmwareCapabilities {
    pub profile_id: String,
    pub profile_label: String,
    pub supports_clock_display: bool,
    pub supports_agent_status: bool,
    pub supports_online_tags: bool,
    pub supports_hw_monitor_stream: bool,
    pub supports_buzzer: bool,
}

/// 根据固件自动识别结果与用户手动选择，解析当前生效的能力画像
pub fn resolve_firmware_capabilities(
    detected_profile: Option<&str>,
    configured_profile: &str,
) -> FirmwareCapabilities {
    let effective = match configured_profile {
        "clock-agent" => "clock-agent",
        "hw-monitor" => "hw-monitor",
        _ => detected_profile.unwrap_or("clock-agent"),
    };
    match effective {
        "hw-monitor" => FirmwareCapabilities {
            profile_id: "hw-monitor".to_string(),
            profile_label: "性能监视器固件".to_string(),
            supports_clock_display: true,
            supports_agent_status: false,
            supports_online_tags: false,
            supports_hw_monitor_stream: true,
            supports_buzzer: false,
        },
        _ => FirmwareCapabilities {
            profile_id: "clock-agent".to_string(),
            profile_label: "Clock + Agent 固件".to_string(),
            supports_clock_display: true,
            supports_agent_status: true,
            supports_online_tags: true,
            supports_hw_monitor_stream: false,
            supports_buzzer: true,
        },
    }
}

#[derive(Debug, Clone)]
pub struct ConnectedDeviceSnapshot {
    pub port_name: String,
    pub uid_hex: String,
    pub mode: String, // "app" | "boot"
    pub board_id: String,
    pub detected_profile: String,
    pub detected_app_id: Option<String>,
    pub installed_build_ver: u32,
    pub board_name: String,
    pub board_resolution: String,
    pub firmware_label: String,
    pub caps: Option<DeviceCaps>,
}

#[derive(Debug, Error)]
pub enum DeviceError {
    #[error("串口操作失败: {0}")]
    Serial(#[from] serialport::Error),
    #[error("串口通信错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("协议解析失败: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("设备响应超时")]
    Timeout,
    #[error("设备返回错误状态码: {0}")]
    DeviceStatus(u8),
    #[error("当前未连接设备")]
    NotConnected,
    #[error("设备 UID ({actual}) 与已绑定 UID ({expected}) 不匹配")]
    UidMismatch { expected: String, actual: String },
    #[error("设备处于 Bootloader 模式，已发送 RUN_APP 等待切换至应用")]
    InBootloaderRedirecting,
}

/// 判断当前小时是否处于夜间静音时段 [start, end)
pub fn is_in_quiet_hours(hour: u8, start: u8, end: u8) -> bool {
    if start == end {
        return false;
    }
    if start < end {
        hour >= start && hour < end
    } else {
        // 跨午夜，例如 22:00 - 08:00
        hour >= start || hour < end
    }
}

/// 枚举本机所有串口，PeekBit 设备优先排在前面
pub fn scan_serial_ports() -> Vec<SerialPortInfo> {
    let ports = serialport::available_ports().unwrap_or_default();
    let mut list: Vec<SerialPortInfo> = ports
        .into_iter()
        .map(|p| match p.port_type {
            SerialPortType::UsbPort(usb) => {
                let is_peekbit = usb.vid == PEEKBIT_VID
                    && matches!(usb.pid, PEEKBIT_PID_APP | PEEKBIT_PID_BOOT);
                let mode_hint = if usb.vid == PEEKBIT_VID && usb.pid == PEEKBIT_PID_APP {
                    "app".to_string()
                } else if usb.vid == PEEKBIT_VID && usb.pid == PEEKBIT_PID_BOOT {
                    "boot".to_string()
                } else {
                    "other".to_string()
                };
                SerialPortInfo {
                    port_name: p.port_name,
                    vid: Some(usb.vid),
                    pid: Some(usb.pid),
                    product: usb.product,
                    serial_number: usb.serial_number,
                    is_peekbit,
                    mode_hint,
                }
            }
            _ => SerialPortInfo {
                port_name: p.port_name,
                vid: None,
                pid: None,
                product: None,
                serial_number: None,
                is_peekbit: false,
                mode_hint: "other".to_string(),
            },
        })
        .collect();

    list.sort_by(|a, b| {
        let rank = |item: &SerialPortInfo| match item.mode_hint.as_str() {
            "app" => 0,
            "boot" => 1,
            _ => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.port_name.cmp(&b.port_name))
    });
    list
}

fn default_offline_dim_delay() -> u16 {
    crate::protocol::ufw1::OFFLINE_DIM_DELAY_DEFAULT_SEC
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareDisplaySettings {
    pub synced_from_device: bool,
    pub default_brightness: u8,
    pub night_brightness: u8,
    pub night_start_hour: u8,
    pub night_end_hour: u8,
    pub night_dim_enabled: bool,
    pub offline_dim_supported: bool,
    pub offline_dim_enabled: bool,
    pub offline_dim_brightness: u8,
    pub offline_dim_delay_sec: u16,
    pub skin: u8,
    pub animation: u8,
    pub orientation: u8, // 0 = 0°, 1 = 180°
    pub minute_face_enabled: bool,
    pub startup_beep: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareDisplayPatch {
    pub default_brightness: u8,
    pub night_brightness: u8,
    pub night_start_hour: u8,
    pub night_end_hour: u8,
    pub night_dim_enabled: bool,
    #[serde(default)]
    pub offline_dim_enabled: bool,
    #[serde(default)]
    pub offline_dim_brightness: u8,
    #[serde(default = "default_offline_dim_delay")]
    pub offline_dim_delay_sec: u16,
    pub skin: u8,
    pub animation: u8,
    pub orientation: u8,
    pub minute_face_enabled: bool,
    pub startup_beep: bool,
}

impl Default for HardwareDisplaySettings {
    fn default() -> Self {
        Self {
            synced_from_device: false,
            default_brightness: 75,
            night_brightness: 15,
            night_start_hour: 22,
            night_end_hour: 7,
            night_dim_enabled: true,
            offline_dim_supported: true,
            offline_dim_enabled: false,
            offline_dim_brightness: 0,
            offline_dim_delay_sec: default_offline_dim_delay(),
            skin: 0,
            animation: 0,
            orientation: 0,
            minute_face_enabled: true,
            startup_beep: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineLocalTagView {
    pub tag_id: u8, // 1=日期, 2=星期, 3=农历
    pub enabled: bool,
    pub custom_color: bool,
    pub bg_color: String,
    pub fg_color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflinePersistSlotView {
    pub slot_index: u8, // 0 -> 14, 1 -> 15
    pub tag_id: u8,
    pub enabled: bool,
    pub bg_color: String,
    pub fg_color: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineTagsSettings {
    pub synced_from_device: bool,
    pub local_tags: Vec<OfflineLocalTagView>,
    pub persist_slots: Vec<OfflinePersistSlotView>,
}

impl Default for OfflineTagsSettings {
    fn default() -> Self {
        Self {
            synced_from_device: false,
            local_tags: vec![
                OfflineLocalTagView {
                    tag_id: 1,
                    enabled: true,
                    custom_color: false,
                    bg_color: "#E73831".into(),
                    fg_color: "#FFFFFF".into(),
                },
                OfflineLocalTagView {
                    tag_id: 2,
                    enabled: true,
                    custom_color: false,
                    bg_color: "#18AA5A".into(),
                    fg_color: "#FFFFFF".into(),
                },
                OfflineLocalTagView {
                    tag_id: 3,
                    enabled: true,
                    custom_color: false,
                    bg_color: "#219AFF".into(),
                    fg_color: "#FFFFFF".into(),
                },
            ],
            persist_slots: vec![
                OfflinePersistSlotView {
                    slot_index: 0,
                    tag_id: 14,
                    enabled: false,
                    bg_color: "#425963".into(),
                    fg_color: "#FFFFFF".into(),
                    text: String::new(),
                },
                OfflinePersistSlotView {
                    slot_index: 1,
                    tag_id: 15,
                    enabled: false,
                    bg_color: "#425963".into(),
                    fg_color: "#FFFFFF".into(),
                    text: String::new(),
                },
            ],
        }
    }
}

#[derive(Debug, Clone)]
struct HardwareSettingsCache {
    device_settings: Option<DeviceSettingsData>,
    brightness: Option<BrightnessData>,
    face_ext: Option<FaceExtData>,
    persist_tags: Option<PersistTagsData>,
    tag_colors: Option<[(u8, u16, u16); 8]>,
    clock_card_enabled: Option<bool>,
}

impl HardwareSettingsCache {
    fn offline_home_tag_ids(&self) -> Vec<u8> {
        let mut ids = Vec::with_capacity(5);
        if let Some(ref p) = self.persist_tags {
            if (p.offline_local_mask & 0x01) != 0 {
                ids.push(1);
            }
            if (p.offline_local_mask & 0x02) != 0 {
                ids.push(2);
            }
            if (p.offline_local_mask & 0x04) != 0 {
                ids.push(3);
            }
            for slot in &p.slots {
                if slot.enabled && !slot.text.is_empty() && ids.len() < 5 {
                    ids.push(14 + slot.slot_index);
                }
            }
        } else {
            ids.extend_from_slice(&[1, 2, 3]);
        }
        ids
    }

    fn to_offline_tags_view(&self) -> OfflineTagsSettings {
        let mut view = OfflineTagsSettings::default();
        let factory_colors = [("#E73831", "#FFFFFF"), ("#18AA5A", "#FFFFFF"), ("#219AFF", "#FFFFFF")];
        if let Some(ref colors) = self.tag_colors {
            for i in 0..3 {
                let (mode, bg, fg) = colors[i];
                view.local_tags[i].custom_color = mode != 0;
                if mode != 0 {
                    view.local_tags[i].bg_color = rgb565_to_hex(bg);
                    view.local_tags[i].fg_color = rgb565_to_hex(fg);
                } else {
                    view.local_tags[i].bg_color = factory_colors[i].0.into();
                    view.local_tags[i].fg_color = factory_colors[i].1.into();
                }
            }
        }
        if let Some(ref p) = self.persist_tags {
            view.synced_from_device = true;
            view.local_tags[0].enabled = (p.offline_local_mask & 0x01) != 0;
            view.local_tags[1].enabled = (p.offline_local_mask & 0x02) != 0;
            view.local_tags[2].enabled = (p.offline_local_mask & 0x04) != 0;
            for i in 0..2 {
                view.persist_slots[i].enabled = p.slots[i].enabled;
                view.persist_slots[i].bg_color = rgb565_to_hex(p.slots[i].bg_rgb565);
                view.persist_slots[i].fg_color = rgb565_to_hex(p.slots[i].fg_rgb565);
                view.persist_slots[i].text = p.slots[i].text.clone();
            }
        }
        view
    }

    fn to_view(&self) -> HardwareDisplaySettings {
        let mut view = HardwareDisplaySettings::default();
        let mut any = false;
        if let Some(ref b) = self.brightness {
            any = true;
            view.default_brightness = b.default_brightness;
            view.night_brightness = b.night_brightness;
            view.night_start_hour = b.night_start_hour;
            view.night_end_hour = b.night_end_hour;
            view.night_dim_enabled = b.night_start_hour != b.night_end_hour;
            view.offline_dim_supported = b.offline_dim_supported;
            view.offline_dim_enabled = b.offline_dim_enabled;
            view.offline_dim_brightness = b.offline_dim_brightness;
            view.offline_dim_delay_sec = b.offline_dim_delay_sec;
        }
        if let Some(ref d) = self.device_settings {
            any = true;
            view.skin = d.skin;
            view.animation = d.animation;
            view.orientation = if d.saved_orientation != 0 { 1 } else { 0 };
            view.minute_face_enabled = d.minute_face_enabled;
        }
        if let Some(ref f) = self.face_ext {
            any = true;
            view.startup_beep = f.startup_beep;
        }
        view.synced_from_device = any;
        view
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareMediaSlotView {
    pub slot_index: u8,
    pub wire_id: u32,
    pub frame_count: u8,
    pub fps: u8,
    pub is_gif: bool,
    pub encoded_bytes: usize,
    pub palette_rgb565: Vec<u16>,
    /// 每帧 5,733 B 紧凑 4bpp 的 Base64 编码，前端 canvas 还原 125x91 缩略图与 GIF 预览
    pub frames_4bpp_b64: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareFaceCatalogItemView {
    pub wire_id: u32,
    pub slot_handle: u8,
    pub caps: u8,
    pub key: String,
    /// "builtin-face" | "builtin-icon"
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HardwareFontSlotView {
    pub slot: u8,
    pub available: bool,
    pub incompatible: bool,
    pub crc32c: u32,
    pub sfnt_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HardwareFontResources {
    pub connected: bool,
    pub synced_from_device: bool,
    pub slots: Vec<HardwareFontSlotView>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HardwareFaceResources {
    pub connected: bool,
    pub synced_from_device: bool,
    pub media_available: bool,
    pub media_crc32c: Option<u32>,
    pub media_slot_count: u8,
    pub media_max_slots: u8,
    pub media_total_frames: u16,
    pub media_body_length: u32,
    pub media_body_max: u32,
    pub media_slots: Vec<HardwareMediaSlotView>,
    pub builtin_faces: Vec<HardwareFaceCatalogItemView>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceFontCharsetEntry {
    pub font_id: u8,
    pub font_height: u8,
    pub has_full_ascii: bool,
    pub extra_chars: String,
    pub total_glyphs: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceFontCharsetInfo {
    pub synced_from_device: bool,
    pub supports_utf8_and_custom_agent: bool,
    pub label_font: Option<DeviceFontCharsetEntry>,
    pub status_font: Option<DeviceFontCharsetEntry>,
}

struct DeviceInner {
    port: Option<Box<dyn SerialPort>>,
    snapshot: Option<ConnectedDeviceSnapshot>,
    hw_cache: Option<HardwareSettingsCache>,
    face_resources: Option<HardwareFaceResources>,
    font_resources: Option<HardwareFontResources>,
    font_charset: Option<DeviceFontCharsetInfo>,
    seq: u16,
    /// 手动点击断开连接后锁存，阻止自动重连，直至用户再次手动连接
    manual_disconnect_latched: bool,
    /// Web Studio 通过 Local Bridge 申请的串口让出租约（client_id -> 过期时间）
    bridge_yield_leases: std::collections::HashMap<String, Instant>,
    last_ping: Instant,
    /// 记录上次在线接管推过的动态 tag_id 与配色表（避免重复写 Flash）
    last_pushed_dynamic_ids: Vec<u8>,
    last_tag_color_entries: Option<[(u8, u16, u16); 8]>,
    /// 本次连接是否已进入在线接管态（关闭接管时仅当为 true 才恢复离线，避免初始未开启时多余覆盖）
    online_takeover_active: bool,
    /// 用户正在查看「离线标签」子页时暂停 5s 自动在线覆盖，切回在线标签或关窗后自动恢复
    offline_preview_hold: bool,
    /// 底栏像素画布去重与节流缓存：(crc32c, 上次发送时间)
    last_home_canvas: Option<(u32, Instant)>,
    /// Agent 底栏像素画布去重缓存：(bind_id, crc32c, 上次发送时间)
    last_agent_canvas: Option<(u32, u32, Instant)>,
    /// Agent 状态租约到期时刻：期间禁止 Home 在线底栏画布抢占固件 12 KiB 单活跃 RAM 槽
    agent_status_until: Option<Instant>,
}

impl Default for DeviceInner {
    fn default() -> Self {
        Self {
            port: None,
            snapshot: None,
            hw_cache: None,
            face_resources: None,
            font_resources: None,
            font_charset: None,
            seq: 1,
            manual_disconnect_latched: false,
            bridge_yield_leases: std::collections::HashMap::new(),
            last_ping: Instant::now(),
            last_pushed_dynamic_ids: Vec::new(),
            last_tag_color_entries: None,
            online_takeover_active: false,
            offline_preview_hold: false,
            last_home_canvas: None,
            last_agent_canvas: None,
            agent_status_until: None,
        }
    }
}

impl DeviceInner {
    fn bottom_canvas_budget(&self) -> Option<usize> {
        let caps = self.snapshot.as_ref()?.caps.as_ref()?;
        if (caps.features & FEATURE_BOTTOM_CANVAS) != 0 && caps.bottom_canvas_max_bytes >= 512 {
            Some(caps.bottom_canvas_max_bytes as usize)
        } else {
            None
        }
    }

    fn bottom_canvas_flash_persist_budget(&self) -> Option<usize> {
        let caps = self.snapshot.as_ref()?.caps.as_ref()?;
        if (caps.features & FEATURE_BOTTOM_CANVAS) != 0
            && (caps.features & FEATURE_BOTTOM_CANVAS_FLASH_PERSIST) != 0
            && caps.bottom_canvas_max_bytes >= 512
        {
            Some(caps.bottom_canvas_max_bytes as usize)
        } else {
            None
        }
    }

    fn effective_home_skin(&self) -> u8 {
        let raw_skin = self
            .hw_cache
            .as_ref()
            .and_then(|c| c.device_settings.as_ref())
            .map(|d| d.skin)
            .unwrap_or(0);
        resolve_effective_home_skin(raw_skin, self.font_resources.as_ref())
    }
}

/// 校验用于 0x32 SET_HOME 的时钟字体槽位：若指向未安装或不兼容的自定义字体槽 (2/3)，回退内置字体 0
fn resolve_effective_home_skin(raw_skin: u8, fonts: Option<&HardwareFontResources>) -> u8 {
    match raw_skin {
        0 | 1 => raw_skin,
        2 | 3 => {
            let slot_idx = raw_skin - 2;
            if let Some(res) = fonts {
                if res.synced_from_device {
                    let ok = res
                        .slots
                        .iter()
                        .any(|s| s.slot == slot_idx && s.available && !s.incompatible);
                    if !ok {
                        return 0;
                    }
                }
            }
            raw_skin
        }
        _ => 0,
    }
}

/// 发送 0x32 SET_HOME；若自定义字体槽被旧/异常状态拒绝，自动回退 skin=0 重试，避免标签推送被字库状态锁死
fn send_set_home_with_fallback(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    skin: u8,
    tag_ids: &[u8],
) -> Result<Ufw1Response, DeviceError> {
    let home_payload = build_set_home_payload(skin, tag_ids);
    let resp = exchange_on_port(port, seq, cmd::SET_HOME, &home_payload, 1000)?;
    if resp.status != 0 && skin >= 2 {
        warn!(
            "SET_HOME(skin={skin}) 被设备拒绝 (status={})，自动回退内置字体 skin=0 重试",
            resp.status
        );
        let fallback_payload = build_set_home_payload(0, tag_ids);
        return exchange_on_port(port, seq, cmd::SET_HOME, &fallback_payload, 1000);
    }
    Ok(resp)
}

pub struct DeviceManager {
    inner: Mutex<DeviceInner>,
}

impl DeviceManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(DeviceInner::default()),
        })
    }

    pub fn snapshot(&self) -> (Option<ConnectedDeviceSnapshot>, bool) {
        let guard = self.inner.lock().unwrap();
        (guard.snapshot.clone(), guard.manual_disconnect_latched)
    }

    pub fn get_font_charset(&self, refresh: bool) -> DeviceFontCharsetInfo {
        let mut guard = self.inner.lock().unwrap();
        let needs_read = refresh || guard.font_charset.is_none();
        if needs_read && guard.port.is_some() {
            let is_boot = guard
                .snapshot
                .as_ref()
                .map(|s| s.mode == "boot")
                .unwrap_or(false);
            if !is_boot {
                let supports_charset = guard
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.caps.as_ref())
                    .map(|c| (c.features & FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM) != 0)
                    .unwrap_or(false);
                let mut seq = guard.seq;
                let info = {
                    let port = guard.port.as_mut().unwrap();
                    read_device_font_charset(port.as_mut(), &mut seq, supports_charset)
                };
                guard.seq = seq;
                guard.font_charset = Some(info);
            }
        }
        guard.font_charset.clone().unwrap_or_default()
    }

    /// 供 Web Studio Local Bridge 申请/续期串口让出租约，并立即释放当前串口
    pub fn yield_for_bridge(&self, client_id: &str, ttl_ms: u64) -> Option<String> {
        let mut guard = self.inner.lock().unwrap();
        let now = Instant::now();
        guard.bridge_yield_leases.retain(|_, exp| *exp > now);
        let clamped_ms = ttl_ms.clamp(3_000, 60_000);
        guard
            .bridge_yield_leases
            .insert(client_id.to_string(), now + Duration::from_millis(clamped_ms));

        let released_port = guard.snapshot.as_ref().map(|s| s.port_name.clone());
        if guard.port.is_some() {
            guard.port = None;
            guard.snapshot = None;
            guard.hw_cache = None;
            guard.face_resources = None;
            guard.font_resources = None;
            guard.last_pushed_dynamic_ids.clear();
            guard.online_takeover_active = false;
            guard.last_home_canvas = None;
            guard.last_agent_canvas = None;
            guard.agent_status_until = None;
            info!(
                "已响应 PeekBit Studio 让出请求（client={}，释放端口={:?}，TTL={}ms）",
                client_id, released_port, clamped_ms
            );
        }
        released_port
    }

    /// 供 Web Studio 主动归还串口让出租约
    pub fn release_bridge_yield(&self, client_id: &str) -> bool {
        let mut guard = self.inner.lock().unwrap();
        let now = Instant::now();
        guard.bridge_yield_leases.remove(client_id);
        guard.bridge_yield_leases.retain(|_, exp| *exp > now);
        let still_yielded = !guard.bridge_yield_leases.is_empty();
        if !still_yielded {
            info!("PeekBit Studio 已归还串口（client={}），恢复自动连接", client_id);
        }
        still_yielded
    }

    /// 手动强制收回串口控制权（清空所有 Web Studio 让出租约）
    pub fn force_reclaim_from_bridge(&self) {
        let mut guard = self.inner.lock().unwrap();
        if !guard.bridge_yield_leases.is_empty() {
            guard.bridge_yield_leases.clear();
            info!("用户已手动收回串口控制权");
        }
    }

    /// 当前是否处于让出给 Web Studio 的状态（自动清理过期租约）
    pub fn is_yielded_to_bridge(&self) -> bool {
        let mut guard = self.inner.lock().unwrap();
        let now = Instant::now();
        guard.bridge_yield_leases.retain(|_, exp| *exp > now);
        !guard.bridge_yield_leases.is_empty()
    }

    /// 手动点击断开连接：关闭串口并置锁存（自动连接不对锁存生效）
    pub fn manual_disconnect(&self) {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_some() {
            let mut seq = guard.seq;
            if let Some(ref mut port) = guard.port {
                // 优雅退出前尝试清一次状态，不阻塞
                let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::STATUS_CLEAR, &[], 300);
            }
            guard.seq = seq;
        }
        guard.port = None;
        guard.snapshot = None;
        guard.hw_cache = None;
        guard.face_resources = None;
        guard.font_resources = None;
        guard.last_pushed_dynamic_ids.clear();
        guard.last_tag_color_entries = None;
        guard.online_takeover_active = false;
        guard.last_home_canvas = None;
        guard.last_agent_canvas = None;
        guard.agent_status_until = None;
        guard.manual_disconnect_latched = true;
        info!("已手动断开设备连接（自动连接已锁存）");
    }

    /// 读取当前缓存或实时回读设备 Flash 中的离线持久化标签设置（0x5C + 0x52）
    pub fn get_offline_tags_settings(&self, refresh: bool) -> OfflineTagsSettings {
        let mut guard = self.inner.lock().unwrap();
        if refresh && guard.port.is_some() {
            let is_boot = guard
                .snapshot
                .as_ref()
                .map(|s| s.mode == "boot")
                .unwrap_or(true);
            if !is_boot {
                let mut seq = guard.seq;
                let cache = {
                    let port = guard.port.as_mut().unwrap();
                    read_all_hardware_settings(port.as_mut(), &mut seq)
                };
                guard.seq = seq;
                guard.hw_cache = Some(cache);
            }
        }
        guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::to_offline_tags_view)
            .unwrap_or_default()
    }

    /// 立即在副屏恢复显示离线持久化标签（不写 Flash：清除动态槽 9..=13 并恢复离线 SET_HOME）
    pub fn preview_offline_tags_now(&self) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Ok(());
        }
        let is_boot = guard
            .snapshot
            .as_ref()
            .map(|s| s.mode == "boot")
            .unwrap_or(true);
        if is_boot {
            return Ok(());
        }
        let skin = guard.effective_home_skin();
        let offline_ids = guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::offline_home_tag_ids)
            .unwrap_or_else(|| vec![1, 2, 3]);
        let canvas_supported = guard.bottom_canvas_budget().is_some();
        let mut seq = guard.seq;
        {
            let port = guard.port.as_mut().unwrap();
            if canvas_supported {
                let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_HOME);
            }
            for id in 9u8..=13u8 {
                let clear_payload = build_set_tag_payload(id, 0x10, 0, "");
                let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &clear_payload, 800);
            }
            let _ = send_set_home_with_fallback(port.as_mut(), &mut seq, skin, &offline_ids);
        }
        guard.seq = seq;
        guard.last_pushed_dynamic_ids.clear();
        guard.online_takeover_active = false;
        guard.last_home_canvas = None;
        guard.offline_preview_hold = true;
        Ok(())
    }

    pub fn set_offline_preview_hold(&self, hold: bool) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.offline_preview_hold = hold;
        }
    }

    pub fn is_offline_preview_hold(&self) -> bool {
        self.inner
            .lock()
            .map(|g| g.offline_preview_hold)
            .unwrap_or(false)
    }

    pub fn cached_clock_card_enabled(&self) -> bool {
        self.inner
            .lock()
            .ok()
            .and_then(|g| g.hw_cache.as_ref().and_then(|c| c.clock_card_enabled))
            .unwrap_or(false)
    }

    pub fn invalidate_canvas_cache(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.last_home_canvas = None;
            g.last_agent_canvas = None;
        }
    }

    /// 将离线标签配置写入设备 Flash（0x5D SET_PERSIST_TAGS + 0x53 SET_TAG_COLOR_PROFILE）并立即刷新副屏
    pub fn save_offline_tags_settings(
        &self,
        settings: OfflineTagsSettings,
    ) -> Result<OfflineTagsSettings, DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let mut seq = guard.seq;
        let skin = guard.effective_home_skin();
        let mut color_entries = guard
            .hw_cache
            .as_ref()
            .and_then(|c| c.tag_colors)
            .unwrap_or([(0, 0, 0); 8]);

        let mut mask: u8 = 0;
        for local in &settings.local_tags {
            match local.tag_id {
                1 => {
                    if local.enabled {
                        mask |= 0x01;
                    }
                    color_entries[0] = if local.custom_color {
                        (1, hex_to_rgb565(&local.bg_color), hex_to_rgb565(&local.fg_color))
                    } else {
                        (0, 0, 0)
                    };
                }
                2 => {
                    if local.enabled {
                        mask |= 0x02;
                    }
                    color_entries[1] = if local.custom_color {
                        (1, hex_to_rgb565(&local.bg_color), hex_to_rgb565(&local.fg_color))
                    } else {
                        (0, 0, 0)
                    };
                }
                3 => {
                    if local.enabled {
                        mask |= 0x04;
                    }
                    color_entries[2] = if local.custom_color {
                        (1, hex_to_rgb565(&local.bg_color), hex_to_rgb565(&local.fg_color))
                    } else {
                        (0, 0, 0)
                    };
                }
                _ => {}
            }
        }

        let mut saved_slots: [PersistTagSlot; 2] = [
            PersistTagSlot {
                slot_index: 0,
                enabled: false,
                bg_rgb565: hex_to_rgb565("#425963"),
                fg_rgb565: hex_to_rgb565("#FFFFFF"),
                text: String::new(),
            },
            PersistTagSlot {
                slot_index: 1,
                enabled: false,
                bg_rgb565: hex_to_rgb565("#425963"),
                fg_rgb565: hex_to_rgb565("#FFFFFF"),
                text: String::new(),
            },
        ];

        {
            let port = guard.port.as_mut().unwrap();

            // 1. 写入 0x53 本地标签配色
            let color_payload = build_set_tag_color_profile_payload(&color_entries);
            let c_resp = exchange_on_port(
                port.as_mut(),
                &mut seq,
                cmd::SET_TAG_COLOR_PROFILE,
                &color_payload,
                1500,
            )?;
            if c_resp.status != 0 {
                guard.seq = seq;
                return Err(DeviceError::DeviceStatus(c_resp.status));
            }

            // 2. 写入 2 个离线持久槽 (0x5D SET_PERSIST_TAGS) 及 offline_local_mask
            for slot in settings.persist_slots.iter().take(2) {
                let idx = (slot.slot_index as usize).min(1);
                let bg = hex_to_rgb565(&slot.bg_color);
                let fg = hex_to_rgb565(&slot.fg_color);
                let clean_bytes =
                    crate::protocol::ufw1::sanitize_utf8_bmp_bytes(&slot.text, 40);
                let clean_text = String::from_utf8(clean_bytes).unwrap_or_default();
                let payload = build_set_persist_tag_payload(
                    idx as u8,
                    slot.enabled,
                    bg,
                    fg,
                    Some(mask),
                    &clean_text,
                );
                let p_resp = exchange_on_port(
                    port.as_mut(),
                    &mut seq,
                    cmd::SET_PERSIST_TAGS,
                    &payload,
                    1500,
                )?;
                if p_resp.status != 0 {
                    guard.seq = seq;
                    return Err(DeviceError::DeviceStatus(p_resp.status));
                }
                saved_slots[idx] = PersistTagSlot {
                    slot_index: idx as u8,
                    enabled: slot.enabled,
                    bg_rgb565: bg,
                    fg_rgb565: fg,
                    text: clean_text,
                };
            }
        }

        // 更新缓存并立即刷新副屏离线布局
        let persist_data = PersistTagsData {
            offline_local_mask: mask,
            slots: saved_slots,
        };
        if let Some(ref mut cache) = guard.hw_cache {
            cache.persist_tags = Some(persist_data);
            cache.tag_colors = Some(color_entries);
        }
        let offline_ids = guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::offline_home_tag_ids)
            .unwrap_or_else(|| vec![1, 2, 3]);
        let canvas_supported = guard.bottom_canvas_budget().is_some();
        let flash_persist_budget = guard.bottom_canvas_flash_persist_budget();
        // 构建离线自定义槽像素条（保留完整 Unicode / Emoji，用于 Flash XIP 混排落盘）
        let custom_offline_chips: Vec<FooterChipRenderSpec> = settings
            .persist_slots
            .iter()
            .take(2)
            .filter(|s| s.enabled && !s.text.trim().is_empty())
            .map(|s| FooterChipRenderSpec {
                text: s.text.trim().to_string(),
                bg_rgb: hex_to_rgb8(&s.bg_color),
                fg_rgb: hex_to_rgb8(&s.fg_color),
            })
            .collect();
        {
            let port = guard.port.as_mut().unwrap();
            if canvas_supported {
                let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_HOME);
            }
            if let Some(budget) = flash_persist_budget {
                if custom_offline_chips.is_empty() {
                    let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_FLASH);
                } else {
                    let rgba = render_offline_custom_strip_rgba(&custom_offline_chips);
                    let encoded = encode_rgba_to_bottom_canvas(
                        &rgba,
                        BOTTOM_CANVAS_W,
                        BOTTOM_CANVAS_H,
                        budget,
                        false,
                    );
                    if let Err(err) = send_bottom_canvas_with_flags_on_port(
                        port.as_mut(),
                        &mut seq,
                        TARGET_HOME,
                        FLAG_PERSIST_FLASH | FLAG_COMPOSITE_LOCAL,
                        &encoded,
                        0,
                        0,
                    ) {
                        warn!("写入离线 Flash XIP 底栏画布失败（回退本地字库）: {err}");
                    }
                }
            }
            for id in 9u8..=13u8 {
                let clear_payload = build_set_tag_payload(id, 0x10, 0, "");
                let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &clear_payload, 800);
            }
            let _ = send_set_home_with_fallback(port.as_mut(), &mut seq, skin, &offline_ids);
        }
        guard.seq = seq;
        guard.last_pushed_dynamic_ids.clear();
        guard.online_takeover_active = false;
        guard.last_home_canvas = None;

        let mut view = guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::to_offline_tags_view)
            .unwrap_or_else(|| settings.clone());
        if flash_persist_budget.is_some() {
            // Flash XIP 模式下保留用户输入的完整 Unicode / Emoji 文本以便界面继续编辑
            for (dst, src) in view.persist_slots.iter_mut().zip(settings.persist_slots.iter()) {
                dst.text = src.text.clone();
            }
        }
        Ok(view)
    }

    /// 在线接管底部标签推送（0x53 配色 + 0x33 动态文本 TTL=30s + 0x32 顺序）；
    /// 关闭接管时：若此前接管过则自动恢复离线 SET_HOME + 清动态槽；若从未接管则不发送任何覆盖命令！
    pub fn push_online_tags(
        &self,
        assignments: &[(u8, Option<String>, String, String)],
        active: bool,
    ) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Ok(());
        }
        let is_boot = guard
            .snapshot
            .as_ref()
            .map(|s| s.mode == "boot")
            .unwrap_or(true);
        if is_boot {
            return Ok(());
        }

        let skin = guard.effective_home_skin();
        let offline_ids = guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::offline_home_tag_ids)
            .unwrap_or_else(|| vec![1, 2, 3]);
        let canvas_budget = guard.bottom_canvas_budget();
        let mut seq = guard.seq;
        let prev_dynamic = guard.last_pushed_dynamic_ids.clone();
        let prev_colors = guard.last_tag_color_entries;

        if !active {
            // 未曾接管过时什么都不发，完全保持设备自身 Flash 离线状态！
            if !guard.online_takeover_active {
                return Ok(());
            }
            {
                let port = guard.port.as_mut().unwrap();
                if canvas_budget.is_some() {
                    let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_HOME);
                }
                for id in prev_dynamic {
                    let clear_payload = build_set_tag_payload(id, 0x10, 0, "");
                    let _ =
                        exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &clear_payload, 800);
                }
                let _ = send_set_home_with_fallback(port.as_mut(), &mut seq, skin, &offline_ids);
            }
            guard.seq = seq;
            guard.last_pushed_dynamic_ids.clear();
            guard.online_takeover_active = false;
            guard.last_home_canvas = None;
            return Ok(());
        }

        // 新固件具备 bit 17 BOTTOM_CANVAS：直接走 428x42 纯 RAM 像素画布（脱离本地字库，零 Flash 擦写）
        if let Some(budget) = canvas_budget {
            let now = Instant::now();
            if let Some(until) = guard.agent_status_until {
                if now < until {
                    // Agent 状态展示期间独占固件 12 KiB 单活跃 RAM 画布槽，避免 Home 在线标签抢占导致 Agent 回退固件内置字库
                    return Ok(());
                }
                guard.agent_status_until = None;
            }
            // 高频刷新防拥塞保护：相邻两次像素推帧间隔 < 250ms 时自动降频跳过
            if let Some((_, last_at)) = guard.last_home_canvas {
                if now.saturating_duration_since(last_at) < Duration::from_millis(250) {
                    return Ok(());
                }
            }
            let local_now = Local::now();
            let weekday_labels = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
            let mut chips = Vec::with_capacity(assignments.len());
            for (tag_id, text_opt, bg_hex, fg_hex) in assignments {
                let text = match text_opt {
                    Some(t) => t.clone(),
                    None => match *tag_id {
                        1 => format!("{:02}/{:02}", local_now.month(), local_now.day()),
                        2 => {
                            let wd = local_now.weekday().number_from_monday() as usize;
                            weekday_labels[wd.saturating_sub(1).min(6)].to_string()
                        }
                        3 => format_today_lunar_label(),
                        _ => continue,
                    },
                };
                if text.trim().is_empty() {
                    continue;
                }
                chips.push(FooterChipRenderSpec {
                    text,
                    bg_rgb: hex_to_rgb8(bg_hex),
                    fg_rgb: hex_to_rgb8(fg_hex),
                });
            }
            if chips.is_empty() {
                let port = guard.port.as_mut().unwrap();
                let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_HOME);
                guard.seq = seq;
                guard.last_home_canvas = None;
                guard.online_takeover_active = false;
                return Ok(());
            }
            let rgba = render_home_footer_rgba(&chips);
            let encoded =
                encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, budget, false);
            // CRC32C 去重：画面像素未变且距上次续期不足 20s 时零字节传输
            if let Some((prev_crc, last_at)) = guard.last_home_canvas {
                if prev_crc == encoded.crc32c
                    && now.saturating_duration_since(last_at) < Duration::from_secs(20)
                {
                    return Ok(());
                }
            }
            let send_res = {
                let port = guard.port.as_mut().unwrap();
                send_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_HOME, &encoded, 35, 0)
            };
            guard.seq = seq;
            return match send_res {
                Ok(()) => {
                    guard.last_home_canvas = Some((encoded.crc32c, now));
                    guard.online_takeover_active = true;
                    Ok(())
                }
                Err(err) => {
                    warn!("主页底栏像素画布下发失败: {err}");
                    Err(err)
                }
            };
        }

        let port = guard.port.as_mut().unwrap();

        // 1. 若原生日期/星期/农历 (1..=3) 配色有变化，下发 0x53 SET_TAG_COLOR_PROFILE
        let mut color_entries: [(u8, u16, u16); 8] = [(0, 0, 0); 8];
        let mut has_native_color = false;
        for (tag_id, _, bg_hex, fg_hex) in assignments {
            if (1..=3).contains(tag_id) {
                let idx = (*tag_id - 1) as usize;
                color_entries[idx] = (1, hex_to_rgb565(bg_hex), hex_to_rgb565(fg_hex));
                has_native_color = true;
            }
        }
        let mut updated_colors: Option<[(u8, u16, u16); 8]> = None;
        if has_native_color && prev_colors != Some(color_entries) {
            let color_payload = build_set_tag_color_profile_payload(&color_entries);
            match exchange_on_port(
                port.as_mut(),
                &mut seq,
                cmd::SET_TAG_COLOR_PROFILE,
                &color_payload,
                1200,
            ) {
                Ok(resp) if resp.status == 0 => {
                    updated_colors = Some(color_entries);
                }
                Ok(resp) => {
                    warn!("SET_TAG_COLOR_PROFILE 被设备拒绝: status={}", resp.status);
                }
                Err(err) => {
                    warn!("SET_TAG_COLOR_PROFILE 通信失败: {err}");
                }
            }
        }

        // 2. 先通过 0x33 SET_TAG (type=0x11 ASCII_STYLED) 填充动态槽 9..=13 的文本与配色（纯 RAM，零 Flash 擦写）
        let mut next_dynamic = Vec::new();
        for (tag_id, text_opt, bg_hex, fg_hex) in assignments {
            if let Some(text) = text_opt {
                let payload = build_set_styled_tag_payload(
                    *tag_id,
                    30,
                    hex_to_rgb565(bg_hex),
                    hex_to_rgb565(fg_hex),
                    text,
                );
                match exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &payload, 1000) {
                    Ok(resp) if resp.status == 0 => {}
                    Ok(resp) => {
                        warn!(
                            "SET_TAG(id={tag_id}) 被设备拒绝: status={} text={text:?}",
                            resp.status
                        );
                    }
                    Err(err) => {
                        warn!("SET_TAG(id={tag_id}) 通信失败: {err}");
                    }
                }
                next_dynamic.push(*tag_id);
            }
        }
        for old_id in prev_dynamic {
            if !next_dynamic.contains(&old_id) {
                let clear_payload = build_set_tag_payload(old_id, 0x10, 0, "");
                let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &clear_payload, 800);
            }
        }

        // 3. 下发 0x32 SET_HOME 指定在线标签列表与轮播顺序（自定义槽不可用时自动回退 skin=0）
        let tag_ids: Vec<u8> = assignments.iter().map(|(id, _, _, _)| *id).collect();
        let home_res = send_set_home_with_fallback(port.as_mut(), &mut seq, skin, &tag_ids);

        guard.seq = seq;
        if let Some(colors) = updated_colors {
            guard.last_tag_color_entries = Some(colors);
        }
        guard.last_pushed_dynamic_ids = next_dynamic;
        match home_res {
            Ok(resp) if resp.status == 0 => {
                guard.online_takeover_active = true;
                Ok(())
            }
            Ok(resp) => {
                warn!("SET_HOME 被设备拒绝: status={}", resp.status);
                Err(DeviceError::DeviceStatus(resp.status))
            }
            Err(err) => {
                warn!("SET_HOME 通信失败: {err}");
                Err(err)
            }
        }
    }

    /// 获取当前已回读的硬件显示设置（未连接时返回 syncedFromDevice=false 的默认值）
    pub fn get_hardware_display_settings(&self, refresh: bool) -> HardwareDisplaySettings {
        let mut guard = self.inner.lock().unwrap();
        let needs_device_settings = guard
            .hw_cache
            .as_ref()
            .and_then(|c| c.device_settings.as_ref())
            .is_none();
        if (refresh || needs_device_settings) && guard.port.is_some() {
            let is_boot = guard
                .snapshot
                .as_ref()
                .map(|s| s.mode == "boot")
                .unwrap_or(false);
            if !is_boot {
                let mut seq = guard.seq;
                let cache = {
                    let port = guard.port.as_mut().unwrap();
                    read_all_hardware_settings(port.as_mut(), &mut seq)
                };
                guard.seq = seq;
                guard.hw_cache = Some(cache);
            }
        }
        guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::to_view)
            .unwrap_or_default()
    }

    /// 拖动亮度滑块时实时预览（不写 Flash）
    pub fn preview_brightness(&self, percent: u8, enabled: bool) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let payload = build_set_brightness_preview_payload(percent, enabled);
        let mut seq = guard.seq;
        let res = {
            let port = guard.port.as_mut().unwrap();
            exchange_on_port(
                port.as_mut(),
                &mut seq,
                cmd::SET_BRIGHTNESS_PREVIEW,
                &payload,
                1000,
            )
        };
        guard.seq = seq;
        match res {
            Ok(resp) if resp.status == 0 => Ok(()),
            Ok(resp) => Err(DeviceError::DeviceStatus(resp.status)),
            Err(e) => Err(e),
        }
    }

    /// 将「显示」页配置写入硬件 Flash（保留 Studio 调好的字体/表情配色不被覆盖）
    pub fn apply_hardware_display_settings(
        &self,
        patch: HardwareDisplayPatch,
    ) -> Result<HardwareDisplaySettings, DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let mut seq = guard.seq;
        let mut cache = guard.hw_cache.clone().unwrap_or(HardwareSettingsCache {
            device_settings: None,
            brightness: None,
            face_ext: None,
            persist_tags: None,
            tag_colors: None,
            clock_card_enabled: None,
        });

        // 若尚未回读过，先回读一次以保护 Studio 颜色字段
        if cache.device_settings.is_none() || cache.brightness.is_none() || cache.face_ext.is_none()
        {
            let port = guard.port.as_mut().unwrap();
            let fresh = read_all_hardware_settings(port.as_mut(), &mut seq);
            if cache.device_settings.is_none() {
                cache.device_settings = fresh.device_settings;
            }
            if cache.brightness.is_none() {
                cache.brightness = fresh.brightness;
            }
            if cache.face_ext.is_none() {
                cache.face_ext = fresh.face_ext;
            }
        }

        let online_takeover_active = guard.online_takeover_active;
        let port = guard.port.as_mut().unwrap();

        // 1. 写入亮度 (0x55 SET_BRIGHTNESS) 并关闭预览
        let offline_dim_supported = cache
            .brightness
            .as_ref()
            .map(|b| b.offline_dim_supported)
            .unwrap_or(false);
        let next_brightness = BrightnessData {
            default_brightness: patch.default_brightness.clamp(1, 100),
            night_brightness: patch.night_brightness.min(100),
            night_start_hour: if patch.night_dim_enabled {
                patch.night_start_hour.min(23)
            } else {
                0
            },
            night_end_hour: if patch.night_dim_enabled {
                patch.night_end_hour.min(23)
            } else {
                0
            },
            active_brightness: patch.default_brightness.clamp(1, 100),
            offline_dim_supported,
            offline_dim_enabled: if offline_dim_supported {
                patch.offline_dim_enabled
            } else {
                false
            },
            offline_dim_brightness: patch.offline_dim_brightness.min(100),
            offline_dim_delay_sec: patch.offline_dim_delay_sec.clamp(
                crate::protocol::ufw1::OFFLINE_DIM_DELAY_MIN_SEC,
                crate::protocol::ufw1::OFFLINE_DIM_DELAY_MAX_SEC,
            ),
        };
        let b_payload = build_set_brightness_payload(&next_brightness);
        let b_resp = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_BRIGHTNESS, &b_payload, 1500)?;
        if b_resp.status != 0 {
            guard.seq = seq;
            return Err(DeviceError::DeviceStatus(b_resp.status));
        }
        let _ = exchange_on_port(
            port.as_mut(),
            &mut seq,
            cmd::SET_BRIGHTNESS_PREVIEW,
            &build_set_brightness_preview_payload(0, false),
            800,
        );
        cache.brightness = Some(next_brightness);

        // 2. 写入基础设备设置 (0x38 SET_DEVICE_SETTINGS)，保留原主色与触发秒
        //    选择自定义字库槽位 (skin=2/3) 时，协议要求 bytes 9..13 携带对应 SFNT 槽位的实时 CRC32C
        let font_crc = if patch.skin >= 2 {
            let slot_idx = patch.skin - 2;
            match query_sfnt_slot_crc(port.as_mut(), &mut seq, slot_idx) {
                Ok(crc) => crc,
                Err(e) => {
                    guard.seq = seq;
                    return Err(e);
                }
            }
        } else {
            0
        };
        let mut next_dev = cache.device_settings.clone().unwrap_or(DeviceSettingsData {
            minute_face_enabled: true,
            minute_trigger_second: 0,
            color_rgb565: 0xFFFF,
            skin: 0,
            animation: 0,
            saved_orientation: 0,
            duration_seconds: 5,
        });
        next_dev.skin = patch.skin;
        next_dev.animation = patch.animation;
        next_dev.saved_orientation = if patch.orientation != 0 { 1 } else { 0 };
        next_dev.minute_face_enabled = patch.minute_face_enabled;
        let d_payload = build_set_device_settings_payload(&next_dev, font_crc);
        let d_resp = exchange_on_port(
            port.as_mut(),
            &mut seq,
            cmd::SET_DEVICE_SETTINGS,
            &d_payload,
            1500,
        )?;
        if d_resp.status != 0 {
            guard.seq = seq;
            return Err(DeviceError::DeviceStatus(d_resp.status));
        }
        cache.device_settings = Some(next_dev.clone());

        // 若当前未启用在线标签接管，同步下发一次 0x32 SET_HOME 确保副屏立即切换新字体
        if !online_takeover_active {
            let offline_ids = cache.offline_home_tag_ids();
            let home_payload = build_set_home_payload(next_dev.skin, &offline_ids);
            let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_HOME, &home_payload, 1000);
        }

        // 3. 写入开机提示音 (0x59 SET_FACE_EXT)，保留原表情配色与角标位置
        if let Some(mut next_face) = cache.face_ext.clone() {
            if next_face.startup_beep != patch.startup_beep {
                next_face.startup_beep = patch.startup_beep;
                let f_payload = build_set_face_ext_payload(&next_face);
                let f_resp = exchange_on_port(
                    port.as_mut(),
                    &mut seq,
                    cmd::SET_FACE_EXT,
                    &f_payload,
                    1500,
                )?;
                if f_resp.status != 0 {
                    guard.seq = seq;
                    return Err(DeviceError::DeviceStatus(f_resp.status));
                }
                cache.face_ext = Some(next_face);
            }
        }

        guard.seq = seq;
        let view = cache.to_view();
        guard.hw_cache = Some(cache);
        Ok(view)
    }

    /// 下发 0x60 STATUS_SET v2（Agent 实时状态与 TLV 视觉样式）
    pub fn push_agent_status(&self, params: &StatusSetV2Params) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let canvas_budget = guard.bottom_canvas_budget();
        let card_enabled = guard
            .hw_cache
            .as_ref()
            .and_then(|c| c.clock_card_enabled)
            .unwrap_or(false);
        let mut seq = guard.seq;

        // 具备 bit 17 BOTTOM_CANVAS 且非待机/无任务态时，先发 Agent 底栏像素画布再发 0x60，避免滑入首帧闪现旧字库
        let mut updated_agent_canvas: Option<(u32, u32, Instant)> = None;
        if let Some(budget) = canvas_budget {
            if params.state_id != 0 && params.state_id != 9 {
                let spec = build_agent_render_spec(params, card_enabled);
                let rgba = render_agent_bottom_rgba(&spec);
                let encoded = encode_rgba_to_bottom_canvas(
                    &rgba,
                    BOTTOM_CANVAS_W,
                    BOTTOM_CANVAS_H,
                    budget,
                    false,
                );
                let now = Instant::now();
                // 比 0x60 状态租约多留 2 秒余量，防止状态退出前夕像素画布提前过期闪回内置字库
                let ttl_sec = ((params.lease_ms as u32 + 999) / 1000 + 2).clamp(5, 3600) as u16;
                let need_upload = match guard.last_agent_canvas {
                    Some((prev_bind, prev_crc, last_at)) => {
                        prev_bind != params.status_instance_id
                            || prev_crc != encoded.crc32c
                            || now.saturating_duration_since(last_at)
                                >= Duration::from_secs((ttl_sec / 2).max(3) as u64)
                    }
                    None => true,
                };
                if need_upload {
                    let port = guard.port.as_mut().unwrap();
                    if let Err(err) = send_bottom_canvas_on_port(
                        port.as_mut(),
                        &mut seq,
                        TARGET_AGENT,
                        &encoded,
                        ttl_sec,
                        params.status_instance_id,
                    ) {
                        warn!("Agent 底栏像素画布下发失败，将回退固件本地渲染: {err}");
                    } else {
                        updated_agent_canvas =
                            Some((params.status_instance_id, encoded.crc32c, now));
                    }
                }
            }
        }

        let payload = build_status_set_v2_payload(params);
        let res = {
            let port = guard.port.as_mut().unwrap();
            exchange_on_port(port.as_mut(), &mut seq, cmd::STATUS_SET, &payload, 1500)
        };
        guard.seq = seq;
        if let Some(entry) = updated_agent_canvas {
            guard.last_agent_canvas = Some(entry);
        }
        match res {
            Ok(resp) if resp.status == 0 => {
                if params.state_id != 0 && params.state_id != 9 {
                    guard.agent_status_until =
                        Some(Instant::now() + Duration::from_millis(params.lease_ms as u64));
                    // 租约结束后让下一次在线标签立即补推 Home 画布，无需等 20s CRC 去重窗口
                    guard.last_home_canvas = None;
                } else {
                    guard.agent_status_until = None;
                }
                Ok(())
            }
            Ok(resp) => Err(DeviceError::DeviceStatus(resp.status)),
            Err(e) => Err(e),
        }
    }

    /// 下发 0x61 STATUS_CLEAR（清除当前 Agent 状态，退回主时钟）
    pub fn clear_agent_status(
        &self,
        source_epoch: u32,
        status_instance_id: u32,
        reason: u8,
    ) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let canvas_supported = guard.bottom_canvas_budget().is_some();
        let payload = build_status_clear_payload(source_epoch, status_instance_id, reason);
        let mut seq = guard.seq;
        let res = {
            let port = guard.port.as_mut().unwrap();
            if canvas_supported {
                let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_AGENT);
            }
            exchange_on_port(port.as_mut(), &mut seq, cmd::STATUS_CLEAR, &payload, 1500)
        };
        guard.seq = seq;
        guard.last_agent_canvas = None;
        guard.agent_status_until = None;
        // 固件使用 12 KiB 零拷贝单活跃 RAM 槽，Agent 退场后清掉 Home 缓存促使下一周期立即补推在线底栏
        guard.last_home_canvas = None;
        match res {
            Ok(resp) if resp.status == 0 => Ok(()),
            Ok(resp) => Err(DeviceError::DeviceStatus(resp.status)),
            Err(e) => Err(e),
        }
    }

    /// 获取已回读的硬件图片/GIF 槽位与内置表情目录（refresh=true 时强制重读）
    pub fn get_hardware_face_resources(&self, refresh: bool) -> HardwareFaceResources {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return HardwareFaceResources::default();
        }
        let is_boot = guard
            .snapshot
            .as_ref()
            .map(|s| s.mode == "boot")
            .unwrap_or(true);
        if is_boot {
            return HardwareFaceResources {
                connected: true,
                ..Default::default()
            };
        }
        if refresh || guard.face_resources.is_none() {
            let mut seq = guard.seq;
            let resources = {
                let port = guard.port.as_mut().unwrap();
                read_hardware_face_resources(port.as_mut(), &mut seq)
            };
            guard.seq = seq;
            guard.face_resources = Some(resources);
        }
        guard
            .face_resources
            .clone()
            .unwrap_or_else(|| HardwareFaceResources {
                connected: true,
                ..Default::default()
            })
    }

    /// 获取已回读的硬件自定义字体槽位（SFNT v2，refresh=true 时强制重读）
    pub fn get_hardware_font_resources(&self, refresh: bool) -> HardwareFontResources {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return HardwareFontResources::default();
        }
        let is_boot = guard
            .snapshot
            .as_ref()
            .map(|s| s.mode == "boot")
            .unwrap_or(true);
        if is_boot {
            return HardwareFontResources {
                connected: true,
                ..Default::default()
            };
        }
        let needs_read = refresh
            || guard.font_resources.as_ref().map_or(true, |res| {
                !res.synced_from_device
                    || res
                        .slots
                        .iter()
                        .any(|s| s.available && !s.incompatible && s.sfnt_bytes.is_none())
            });
        if needs_read {
            let mut seq = guard.seq;
            let resources = {
                let port = guard.port.as_mut().unwrap();
                read_hardware_font_resources(port.as_mut(), &mut seq)
            };
            guard.seq = seq;
            guard.font_resources = Some(resources);
        }
        guard
            .font_resources
            .clone()
            .unwrap_or_else(|| HardwareFontResources {
                connected: true,
                ..Default::default()
            })
    }

    /// 在实机上临时预览指定 wire_id（8 秒租约，不写入 Flash）
    pub fn preview_hardware_face(&self, wire_id: u32, lease_ms: u16) -> Result<(), DeviceError> {
        self.preview_hardware_face_playlist(&[wire_id], lease_ms)
    }

    /// 在实机上临时播放表情/图片播放列表（0x60 STANDBY=9，按 lease_ms 定时退回主时钟，不写 Flash）
    pub fn preview_hardware_face_playlist(
        &self,
        wire_ids: &[u32],
        lease_ms: u16,
    ) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let actions: Vec<u32> = if wire_ids.is_empty() {
            vec![0x0000_0000]
        } else {
            wire_ids.iter().copied().take(16).collect()
        };
        let mut seq = guard.seq;
        let status_payload = build_status_set_v2_payload(&StatusSetV2Params {
            source_epoch: 1,
            status_instance_id: (seq as u32).max(1),
            agent_instance_id: 2,
            elapsed_sec: 0,
            lease_ms: lease_ms.clamp(3000, 30000),
            state_id: 9, // STANDBY（无 TLV，按 lease_ms 定时退回时钟）
            confidence: 100,
            face_repeat: if actions.len() > 1 { 1 } else { 0 },
            action_ids: actions.clone(),
            source_label: None,
            source_dot_rgb565: None,
            chip_style: None,
            status_bar: None,
            status_text: None,
            custom_title: None,
            custom_chips: None,
        });
        let res = {
            let port = guard.port.as_mut().unwrap();
            match exchange_on_port(
                port.as_mut(),
                &mut seq,
                cmd::STATUS_SET,
                &status_payload,
                1500,
            ) {
                Ok(resp) if resp.status == 0 => Ok(()),
                _ => {
                    // 回退至 0x43 FACE_PLAY
                    let fallback = actions[0].to_le_bytes();
                    match exchange_on_port(port.as_mut(), &mut seq, cmd::FACE_PLAY, &fallback, 1500)
                    {
                        Ok(resp) if resp.status == 0 => Ok(()),
                        Ok(resp) => Err(DeviceError::DeviceStatus(resp.status)),
                        Err(e) => Err(e),
                    }
                }
            }
        };
        guard.seq = seq;
        res
    }

    /// 0x57 BUZZER_PLAY：播放无源蜂鸣器音序（steps 为空时立即静音）
    pub fn play_buzzer(&self, repeat: u8, steps: &[BuzzerStep]) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let payload = build_buzzer_play_payload(repeat, steps);
        let mut seq = guard.seq;
        let res = {
            let port = guard.port.as_mut().unwrap();
            exchange_on_port(port.as_mut(), &mut seq, cmd::BUZZER_PLAY, &payload, 1500)
        };
        guard.seq = seq;
        match res {
            Ok(resp) if resp.status == 0 => Ok(()),
            Ok(resp) => Err(DeviceError::DeviceStatus(resp.status)),
            Err(e) => Err(e),
        }
    }

    /// 0x57 BUZZER_PLAY (count=0)：立即静音停止蜂鸣器
    pub fn stop_buzzer(&self) -> Result<(), DeviceError> {
        self.play_buzzer(1, &[])
    }

    /// 提醒触发时临时接管主页胶囊标签（纯 RAM 动态槽 13，零 Flash 擦写）
    pub fn push_temporary_alert_tag(
        &self,
        text: &str,
        bg_hex: &str,
        fg_hex: &str,
        ttl_sec: u16,
    ) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let mut seq = guard.seq;
        if let Some(budget) = guard.bottom_canvas_budget() {
            let rgba = render_alert_takeover_rgba(trimmed, bg_hex, fg_hex);
            let encoded =
                encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, budget, false);
            let res = {
                let port = guard.port.as_mut().unwrap();
                send_bottom_canvas_on_port(
                    port.as_mut(),
                    &mut seq,
                    TARGET_HOME,
                    &encoded,
                    ttl_sec.clamp(3, 120),
                    0,
                )
            };
            guard.seq = seq;
            if res.is_ok() {
                guard.last_home_canvas = Some((encoded.crc32c, Instant::now()));
            }
            return res;
        }
        let clean_bytes = crate::protocol::ufw1::sanitize_utf8_bmp_bytes(trimmed, 40);
        let clean = String::from_utf8(clean_bytes).unwrap_or_default();
        if clean.trim().is_empty() {
            return Ok(());
        }
        let skin = guard.effective_home_skin();
        let tag_payload = build_set_styled_tag_payload(
            13,
            ttl_sec.clamp(3, 120),
            hex_to_rgb565(bg_hex),
            hex_to_rgb565(fg_hex),
            &clean,
        );
        {
            let port = guard.port.as_mut().unwrap();
            let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &tag_payload, 1000)?;
            let _ = send_set_home_with_fallback(port.as_mut(), &mut seq, skin, &[13])?;
        }
        guard.seq = seq;
        Ok(())
    }

    /// 临时提醒胶囊到期后清除槽 13 并恢复离线主页标签（若在线标签开启，守护循环随后自动接管）
    pub fn clear_temporary_alert_tag(&self) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Ok(());
        }
        let canvas_supported = guard.bottom_canvas_budget().is_some();
        let skin = guard.effective_home_skin();
        let offline_ids = guard
            .hw_cache
            .as_ref()
            .map(HardwareSettingsCache::offline_home_tag_ids)
            .unwrap_or_else(|| vec![1, 2, 3]);
        let mut seq = guard.seq;
        {
            let port = guard.port.as_mut().unwrap();
            if canvas_supported {
                let _ = clear_bottom_canvas_on_port(port.as_mut(), &mut seq, TARGET_HOME);
            }
            let clear_payload = build_set_tag_payload(13, 0x10, 0, "");
            let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TAG, &clear_payload, 800);
            let _ = send_set_home_with_fallback(port.as_mut(), &mut seq, skin, &offline_ids);
        }
        guard.seq = seq;
        guard.last_home_canvas = None;
        Ok(())
    }

    /// 手动连接指定串口：连接成功后解除手动断开锁存
    pub fn manual_connect(
        &self,
        port_name: &str,
        config: &DaemonConfig,
    ) -> Result<ConnectedDeviceSnapshot, DeviceError> {
        self.connect_internal(port_name, config, false)
    }

    /// 立即向当前连接设备同步本地时间 (0x30 SET_TIME)
    pub fn sync_time_now(&self) -> Result<(), DeviceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.port.is_none() {
            return Err(DeviceError::NotConnected);
        }
        let payload = build_set_time_payload(Local::now());
        let mut seq = guard.seq;
        let res = {
            let port = guard.port.as_mut().unwrap();
            exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TIME, &payload, 1500)
        };
        guard.seq = seq;
        match res {
            Ok(resp) if resp.status == 0 => Ok(()),
            Ok(resp) => Err(DeviceError::DeviceStatus(resp.status)),
            Err(e) => Err(e),
        }
    }

    /// 后台守护周期调用：已连接则做心跳检测；未连接且未锁存且开启自动连接时自动扫描连接
    /// 返回值表示连接状态是否发生变化（便于通知托盘与 UI 刷新）
    pub fn daemon_tick(&self, config: &DaemonConfig) -> bool {
        // 1. 已连接：每 3s 发一次 GET_STATUS（应用态）或 HELLO（Bootloader 态）保活
        {
            let mut guard = self.inner.lock().unwrap();
            if guard.port.is_some() {
                if guard.last_ping.elapsed() < Duration::from_secs(3) {
                    return false;
                }
                let is_boot = guard
                    .snapshot
                    .as_ref()
                    .map(|s| s.mode == "boot")
                    .unwrap_or(false);
                let mut seq = guard.seq;
                let ping_res = {
                    let port = guard.port.as_mut().unwrap();
                    if is_boot {
                        exchange_on_port(
                            port.as_mut(),
                            &mut seq,
                            cmd::HELLO,
                            &build_hello_payload(0x5049_4E47),
                            1200,
                        )
                    } else {
                        exchange_on_port(port.as_mut(), &mut seq, cmd::GET_STATUS, &[], 1200)
                    }
                };
                guard.seq = seq;
                match ping_res {
                    // 只要收到合法 UFW1 响应即代表链路存活
                    Ok(_) => {
                        guard.last_ping = Instant::now();
                        return false;
                    }
                    err => {
                        warn!("设备心跳超时或已拔出，自动断开: {:?}", err);
                        guard.port = None;
                        guard.snapshot = None;
                        guard.hw_cache = None;
                        guard.face_resources = None;
                        guard.font_resources = None;
                        // 注意：非手动断开不置 manual_disconnect_latched！
                        return true;
                    }
                }
            }
            // 未连接时检查是否被手动锁存、让出给 Studio 或关闭了自动连接
            let now = Instant::now();
            guard.bridge_yield_leases.retain(|_, exp| *exp > now);
            if guard.manual_disconnect_latched
                || !guard.bridge_yield_leases.is_empty()
                || !config.device.auto_connect
            {
                return false;
            }
        }

        // 2. 自动扫描 PeekBit 应用态串口尝试连接
        let candidates: Vec<SerialPortInfo> = scan_serial_ports()
            .into_iter()
            .filter(|p| p.mode_hint == "app")
            .collect();

        for cand in candidates {
            match self.connect_internal(&cand.port_name, config, true) {
                Ok(snap) => {
                    info!(
                        "自动连接成功: {} (UID={})",
                        snap.port_name, snap.uid_hex
                    );
                    return true;
                }
                Err(DeviceError::UidMismatch { .. }) => {
                    // 绑定了其他 UID，继续尝试下一个口
                    continue;
                }
                Err(DeviceError::InBootloaderRedirecting) => {
                    info!(
                        "自动扫描在 {} 检测到 Bootloader，已发送 0x09 RUN_APP 等待跳转至应用",
                        cand.port_name
                    );
                    return false;
                }
                Err(err) => {
                    warn!("自动连接 {} 失败: {}", cand.port_name, err);
                }
            }
        }

        false
    }

    fn connect_internal(
        &self,
        port_name: &str,
        config: &DaemonConfig,
        enforce_preferred_uid: bool,
    ) -> Result<ConnectedDeviceSnapshot, DeviceError> {
        let mut port = serialport::new(port_name, 115_200)
            .timeout(Duration::from_millis(80))
            .open()?;

        // USB CDC-ACM 必须拉高 DTR，否则 MCU 固件可能不回发数据
        let _ = port.write_data_terminal_ready(true);
        let _ = port.write_request_to_send(true);
        let _ = port.clear(serialport::ClearBuffer::All);

        let mut seq: u16 = 1;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0x1234_5678);

        // 1. 握手 0x01 HELLO
        let hello_resp = exchange_on_port(
            port.as_mut(),
            &mut seq,
            cmd::HELLO,
            &build_hello_payload(nonce),
            1500,
        )?;
        if hello_resp.status != 0 {
            return Err(DeviceError::DeviceStatus(hello_resp.status));
        }
        let hello = parse_hello_response(&hello_resp.data)?;

        // 自动连接模式下如果绑定了 preferredUid，必须精确匹配
        if enforce_preferred_uid {
            if let Some(ref preferred) = config.device.preferred_uid {
                if !preferred.is_empty() && !hello.uid_hex.eq_ignore_ascii_case(preferred) {
                    return Err(DeviceError::UidMismatch {
                        expected: preferred.clone(),
                        actual: hello.uid_hex,
                    });
                }
            }
        }

        let is_boot = hello.role == 0;
        // 自动连接绝不占用 Bootloader 会话：若误触 2s 窗口期内的 Bootloader，
        // 立刻发送 0x09 RUN_APP 让其直接跳转回应用固件，避免被 HELLO 锁死在 Bootloader
        if enforce_preferred_uid && is_boot {
            let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::RUN_APP, &[], 800);
            return Err(DeviceError::InBootloaderRedirecting);
        }

        let mode = if is_boot { "boot" } else { "app" }.to_string();

        // 2. 应用模式下读取 0x20 GET_CAPS
        let caps = if !is_boot {
            match exchange_on_port(port.as_mut(), &mut seq, cmd::GET_CAPS, &[], 1500) {
                Ok(resp) if resp.status == 0 => parse_caps_response(&resp.data).ok(),
                _ => None,
            }
        } else {
            None
        };

        // 3. 若开启自动校时，发送 0x30 SET_TIME
        if !is_boot && config.device.auto_time_sync {
            let time_payload = build_set_time_payload(Local::now());
            let _ = exchange_on_port(port.as_mut(), &mut seq, cmd::SET_TIME, &time_payload, 1200);
        }

        // 4. 若开启连接提示音，且当前不在夜间静音时段，发送 0x57 BUZZER_PLAY
        if !is_boot && config.device.play_connect_beep {
            let now_hour = Local::now().hour() as u8;
            let quiet = is_in_quiet_hours(
                now_hour,
                config.alerts.quiet_start_hour,
                config.alerts.quiet_end_hour,
            );
            if !quiet {
                let beep_payload = connect_success_beep_payload();
                let _ = exchange_on_port(
                    port.as_mut(),
                    &mut seq,
                    cmd::BUZZER_PLAY,
                    &beep_payload,
                    1200,
                );
            }
        }

        // 5. 应用模式下自动回读硬件持久化显示设置、自定义字库、图片/GIF 资源与内置字符集能力（单命令容错，不影响连接本身）
        let supports_charset = caps
            .as_ref()
            .map(|c| (c.features & FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM) != 0)
            .unwrap_or(false);
        let (hw_cache, font_resources, face_resources, font_charset) = if !is_boot {
            let cache = read_all_hardware_settings(port.as_mut(), &mut seq);
            let fonts = read_hardware_font_resources(port.as_mut(), &mut seq);
            let faces = read_hardware_face_resources(port.as_mut(), &mut seq);
            let charset = read_device_font_charset(port.as_mut(), &mut seq, supports_charset);
            (Some(cache), Some(fonts), Some(faces), Some(charset))
        } else {
            (None, None, None, None)
        };

        let snapshot = build_snapshot(port_name, &hello, caps, mode);

        let mut guard = self.inner.lock().unwrap();
        guard.port = Some(port);
        guard.snapshot = Some(snapshot.clone());
        guard.hw_cache = hw_cache;
        guard.font_resources = font_resources;
        guard.face_resources = face_resources;
        guard.font_charset = font_charset;
        guard.seq = seq;
        guard.last_ping = Instant::now();
        // 无论是手动连接还是自动连接成功，锁存态、让出态与旧会话标签缓存此时必清空
        guard.manual_disconnect_latched = false;
        guard.bridge_yield_leases.clear();
        guard.offline_preview_hold = false;
        guard.online_takeover_active = false;
        guard.last_pushed_dynamic_ids.clear();
        guard.last_tag_color_entries = None;
        guard.last_home_canvas = None;
        guard.last_agent_canvas = None;
        guard.agent_status_until = None;

        Ok(snapshot)
    }
}

fn read_single_font_charset(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    font_id: u8,
) -> Option<DeviceFontCharsetEntry> {
    let mut start_index: u16 = 0;
    let mut font_height: u8 = 0;
    let mut has_full_ascii = false;
    let mut extra_chars = String::new();
    for _ in 0..16 {
        let req = build_get_font_charset_payload(font_id, start_index);
        let resp = exchange_on_port(port, seq, cmd::GET_FONT_CHARSET, &req, 1000).ok()?;
        if resp.status != 0 {
            return None;
        }
        let page = parse_font_charset_response(&resp.data).ok()?;
        font_height = page.font_height;
        has_full_ascii = (page.flags & 0x01) != 0;
        for cp in page.codepoints {
            if let Some(ch) = char::from_u32(cp as u32) {
                if !has_full_ascii || cp >= 0x80 {
                    extra_chars.push(ch);
                }
            }
        }
        if page.next_index == 0xFFFF {
            break;
        }
        start_index = page.next_index;
    }
    let total_glyphs = extra_chars.chars().count() + if has_full_ascii { 95 } else { 0 };
    Some(DeviceFontCharsetEntry {
        font_id,
        font_height,
        has_full_ascii,
        extra_chars,
        total_glyphs,
    })
}

fn read_device_font_charset(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    supports_utf8_and_custom_agent: bool,
) -> DeviceFontCharsetInfo {
    if !supports_utf8_and_custom_agent {
        return DeviceFontCharsetInfo {
            synced_from_device: true,
            supports_utf8_and_custom_agent: false,
            label_font: None,
            status_font: None,
        };
    }
    let label_font = read_single_font_charset(port, seq, 0);
    let status_font = read_single_font_charset(port, seq, 1);
    DeviceFontCharsetInfo {
        synced_from_device: label_font.is_some() || status_font.is_some(),
        supports_utf8_and_custom_agent: true,
        label_font,
        status_font,
    }
}

fn sgpk_cache_path(crc: u32) -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?;
    Some(
        base.config_dir()
            .join("PeekBit")
            .join("daemon")
            .join("cache")
            .join(format!("sgpk_{crc:08X}.bin")),
    )
}

fn load_cached_sgpk(crc: u32) -> Option<Vec<u8>> {
    if crc == 0 {
        return None;
    }
    let path = sgpk_cache_path(crc)?;
    let bytes = std::fs::read(&path).ok()?;
    if crc32c(&bytes) == crc {
        Some(bytes)
    } else {
        None
    }
}

fn save_cached_sgpk(crc: u32, body: &[u8]) {
    if crc == 0 || body.is_empty() {
        return;
    }
    if let Some(path) = sgpk_cache_path(crc) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, body);
    }
}

fn sfnt_cache_path(crc: u32) -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?;
    Some(
        base.config_dir()
            .join("PeekBit")
            .join("daemon")
            .join("cache")
            .join(format!("sfnt_{crc:08X}.bin")),
    )
}

fn load_cached_sfnt(crc: u32, expected_len: usize) -> Option<Vec<u8>> {
    if crc == 0 {
        return None;
    }
    let path = sfnt_cache_path(crc)?;
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() == expected_len && crc32c(&bytes) == crc {
        Some(bytes)
    } else {
        None
    }
}

fn save_cached_sfnt(crc: u32, body: &[u8]) {
    if crc == 0 || body.is_empty() {
        return;
    }
    if let Some(path) = sfnt_cache_path(crc) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, body);
    }
}

fn query_sfnt_slot_crc(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    slot_idx: u8,
) -> Result<u32, DeviceError> {
    const RESOURCE_KIND_SFNT: u8 = 2;
    if slot_idx >= 2 {
        return Err(DeviceError::Protocol(ProtocolError::InvalidResponse(format!(
            "无效的自定义字库槽位索引: {slot_idx}"
        ))));
    }
    let resp = exchange_on_port(
        port,
        seq,
        cmd::RESOURCE_INFO,
        &[RESOURCE_KIND_SFNT],
        1500,
    )?;
    if resp.status != 0 {
        return Err(DeviceError::DeviceStatus(resp.status));
    }
    if resp.data.len() < 28 {
        return Err(DeviceError::Protocol(ProtocolError::InvalidResponse(format!(
            "SFNT RESOURCE_INFO 响应长度不足: {} B",
            resp.data.len()
        ))));
    }
    let base = 8 + (slot_idx as usize) * 10;
    let available = resp.data[base] != 0;
    let incompatible = resp.data[base + 1] != 0;
    let crc32c_val = u32::from_le_bytes([
        resp.data[base + 6],
        resp.data[base + 7],
        resp.data[base + 8],
        resp.data[base + 9],
    ]);
    if !available || incompatible || crc32c_val == 0 {
        return Err(DeviceError::Protocol(ProtocolError::InvalidResponse(format!(
            "自定义字库 {} 尚未写入或版本不兼容，无法切换",
            slot_idx + 1
        ))));
    }
    Ok(crc32c_val)
}

fn read_hardware_font_resources(
    port: &mut dyn SerialPort,
    seq: &mut u16,
) -> HardwareFontResources {
    const RESOURCE_KIND_SFNT: u8 = 2;
    const SFNT_TOTAL_BYTES: usize = 5740;

    let mut out = HardwareFontResources {
        connected: true,
        synced_from_device: false,
        slots: vec![
            HardwareFontSlotView {
                slot: 0,
                ..Default::default()
            },
            HardwareFontSlotView {
                slot: 1,
                ..Default::default()
            },
        ],
    };

    // 1. 查询 0x70 RESOURCE_INFO (kind=2 SFNT v2)
    let info_resp = match exchange_on_port(
        port,
        seq,
        cmd::RESOURCE_INFO,
        &[RESOURCE_KIND_SFNT],
        1500,
    ) {
        Ok(resp) if resp.status == 0 && resp.data.len() >= 28 => resp.data,
        _ => return out,
    };

    let font_bytes = u16::from_le_bytes([info_resp[2], info_resp[3]]) as usize;
    let chunk_max = (u16::from_le_bytes([info_resp[4], info_resp[5]]) as usize)
        .clamp(1, RESOURCE_MAX_CHUNK_BYTES);
    let target_len = if font_bytes == SFNT_TOTAL_BYTES {
        SFNT_TOTAL_BYTES
    } else {
        SFNT_TOTAL_BYTES
    };

    for slot_idx in 0u8..2u8 {
        let base = 8 + (slot_idx as usize) * 10;
        let available = info_resp[base] != 0;
        let incompatible = info_resp[base + 1] != 0;
        let crc = u32::from_le_bytes([
            info_resp[base + 6],
            info_resp[base + 7],
            info_resp[base + 8],
            info_resp[base + 9],
        ]);

        let mut sfnt_bytes: Option<Vec<u8>> = None;
        if available && !incompatible {
            if let Some(hit) = load_cached_sfnt(crc, target_len) {
                sfnt_bytes = Some(hit);
            } else {
                let mut buf = Vec::with_capacity(target_len);
                let mut offset = 0usize;
                let mut ok = true;
                while offset < target_len {
                    let count = (target_len - offset).min(chunk_max) as u8;
                    let off_le = (offset as u16).to_le_bytes();
                    let req = [RESOURCE_KIND_SFNT, slot_idx, off_le[0], off_le[1], count];
                    let mut chunk_data: Option<Vec<u8>> = None;
                    for _attempt in 0..3 {
                        match exchange_on_port(port, seq, cmd::RESOURCE_READ, &req, 2000) {
                            Ok(resp) if resp.status == 0 && resp.data.len() >= 5 => {
                                let resp_off =
                                    u16::from_le_bytes([resp.data[2], resp.data[3]]) as usize;
                                let resp_cnt = resp.data[4] as usize;
                                if resp_off == offset
                                    && resp_cnt > 0
                                    && resp.data.len() >= 5 + resp_cnt
                                {
                                    chunk_data = Some(resp.data[5..5 + resp_cnt].to_vec());
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(chunk) = chunk_data {
                        offset += chunk.len();
                        buf.extend_from_slice(&chunk);
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok && buf.len() == target_len {
                    if crc == 0 || crc32c(&buf) == crc {
                        save_cached_sfnt(crc, &buf);
                        sfnt_bytes = Some(buf);
                    }
                }
            }
        }

        out.slots[slot_idx as usize] = HardwareFontSlotView {
            slot: slot_idx,
            available,
            incompatible,
            crc32c: crc,
            sfnt_bytes,
        };
    }

    out.synced_from_device = true;
    out
}

fn read_hardware_face_resources(
    port: &mut dyn SerialPort,
    seq: &mut u16,
) -> HardwareFaceResources {
    let mut out = HardwareFaceResources {
        connected: true,
        synced_from_device: false,
        media_available: false,
        media_crc32c: None,
        media_slot_count: 0,
        media_max_slots: 32,
        media_total_frames: 0,
        media_body_length: 0,
        media_body_max: 98048,
        media_slots: Vec::new(),
        builtin_faces: Vec::new(),
        last_error: None,
    };

    // 1. 回读 0x41 GET_FACE_CATALOG 内置表情/图标目录（分页读取）
    let mut cursor: u8 = 0;
    let mut catalog_ok = false;
    for _ in 0..16 {
        let req = build_get_face_catalog_payload(cursor);
        match exchange_on_port(port, seq, cmd::GET_FACE_CATALOG, &req, 1500) {
            Ok(resp) if resp.status == 0 => {
                if let Ok(page) = parse_get_face_catalog_response(&resp.data) {
                    catalog_ok = true;
                    for item in page.entries {
                        if item.kind == "builtin-face" || item.kind == "builtin-icon" {
                            out.builtin_faces.push(HardwareFaceCatalogItemView {
                                wire_id: item.wire_id,
                                slot_handle: item.slot_handle,
                                caps: item.caps,
                                key: item.key,
                                kind: item.kind,
                            });
                        }
                    }
                    if page.next_cursor == 0 || page.next_cursor == cursor {
                        break;
                    }
                    cursor = page.next_cursor;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }

    // 2. 查询 0x70 RESOURCE_INFO (kind=1 SGPK v3)
    let media_info = match exchange_on_port(
        port,
        seq,
        cmd::RESOURCE_INFO,
        &build_media_info_payload(),
        1500,
    ) {
        Ok(resp) if resp.status == 0 => parse_media_info_response(&resp.data).ok(),
        _ => None,
    };

    if let Some(info) = media_info {
        out.synced_from_device = true;
        out.media_available = info.available && info.body_length > 0;
        out.media_crc32c = if info.available {
            Some(info.crc32c)
        } else {
            None
        };
        out.media_slot_count = info.slot_count;
        out.media_max_slots = info.max_slots.max(1);
        out.media_total_frames = info.total_frames;
        out.media_body_length = info.body_length;
        out.media_body_max = info.body_max.max(1);

        if info.available && info.body_length > 0 {
            let cached = load_cached_sgpk(info.crc32c);
            let body_res: Result<Vec<u8>, String> = if let Some(hit) = cached {
                info!(
                    "SGPK v3 命中本地 CRC 缓存 (0x{:08X}, {} B)",
                    info.crc32c,
                    hit.len()
                );
                Ok(hit)
            } else {
                let total = info.body_length as usize;
                let chunk_max = (info.chunk_max as usize)
                    .clamp(1, RESOURCE_MAX_CHUNK_BYTES);
                let mut body = vec![0u8; total];
                let mut offset = 0usize;
                let mut read_err: Option<String> = None;

                while offset < total {
                    let count = (total - offset).min(chunk_max) as u8;
                    let req = build_media_read_payload(offset as u32, count);
                    let mut chunk_ok = None;
                    for _attempt in 0..3 {
                        match exchange_on_port(port, seq, cmd::RESOURCE_READ, &req, 2000) {
                            Ok(resp) if resp.status == 0 => {
                                if let Ok(chunk) = parse_media_read_response(&resp.data) {
                                    if chunk.offset as usize == offset && chunk.count > 0 {
                                        chunk_ok = Some(chunk);
                                        break;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(chunk) = chunk_ok {
                        let end = (offset + chunk.data.len()).min(total);
                        body[offset..end].copy_from_slice(&chunk.data[..end - offset]);
                        offset = end;
                    } else {
                        read_err = Some(format!("回读设备媒体包分片失败 (offset={offset})"));
                        break;
                    }
                }

                if let Some(err) = read_err {
                    Err(err)
                } else {
                    let actual_crc = crc32c(&body);
                    if info.crc32c != 0 && actual_crc != info.crc32c {
                        Err(format!(
                            "媒体包回读 CRC32C 校验失败: 期望 0x{:08X}，实际 0x{:08X}",
                            info.crc32c, actual_crc
                        ))
                    } else {
                        save_cached_sgpk(info.crc32c, &body);
                        info!(
                            "已从设备回读 SGPK v3 媒体包 ({} 槽 / {} 帧 / {} B, CRC=0x{:08X})",
                            info.slot_count, info.total_frames, total, actual_crc
                        );
                        Ok(body)
                    }
                }
            };

            match body_res.and_then(|body| decode_sgpk_v3(&body)) {
                Ok(decoded_slots) => {
                    out.media_slots = decoded_slots
                        .into_iter()
                        .map(|s| HardwareMediaSlotView {
                            slot_index: s.slot_index,
                            wire_id: FACE_WIRE_CUSTOM_BASE + (s.slot_index as u32),
                            frame_count: s.frame_count,
                            fps: s.fps,
                            is_gif: s.frame_count > 1,
                            encoded_bytes: s.encoded_bytes,
                            palette_rgb565: s.palette_rgb565.to_vec(),
                            frames_4bpp_b64: s
                                .frames_raw_4bpp
                                .iter()
                                .map(|f| encode_base64(f))
                                .collect(),
                        })
                        .collect();
                }
                Err(err) => {
                    warn!("回读/解码设备 SGPK v3 媒体包失败: {err}");
                    out.last_error = Some(err);
                }
            }
        }
    } else if catalog_ok {
        out.synced_from_device = true;
    }

    out
}

fn read_all_hardware_settings(
    port: &mut dyn SerialPort,
    seq: &mut u16,
) -> HardwareSettingsCache {
    let device_settings =
        match exchange_on_port(port, seq, cmd::GET_DEVICE_SETTINGS, &[], 1200) {
            Ok(resp) if resp.status == 0 => parse_device_settings_response(&resp.data).ok(),
            _ => None,
        };
    let brightness = match exchange_on_port(port, seq, cmd::GET_BRIGHTNESS, &[], 1200) {
        Ok(resp) if resp.status == 0 => parse_brightness_response(&resp.data).ok(),
        _ => None,
    };
    let face_ext = match exchange_on_port(port, seq, cmd::GET_FACE_EXT, &[], 1200) {
        Ok(resp) if resp.status == 0 => parse_face_ext_response(&resp.data).ok(),
        _ => None,
    };
    let persist_tags = match exchange_on_port(port, seq, cmd::GET_PERSIST_TAGS, &[], 1200) {
        Ok(resp) if resp.status == 0 => parse_persist_tags_response(&resp.data).ok(),
        _ => None,
    };
    let tag_colors = match exchange_on_port(port, seq, cmd::GET_TAG_COLOR_PROFILE, &[], 1200) {
        Ok(resp) if resp.status == 0 => parse_tag_color_profile_response(&resp.data).ok(),
        _ => None,
    };
    let clock_card_enabled = match exchange_on_port(port, seq, cmd::GET_CLOCK_STYLE, &[], 1200) {
        Ok(resp) if resp.status == 0 => parse_clock_style_card_enabled(&resp.data),
        _ => None,
    };
    HardwareSettingsCache {
        device_settings,
        brightness,
        face_ext,
        persist_tags,
        tag_colors,
        clock_card_enabled,
    }
}

fn default_state_bar_rgb565(state_id: u8) -> u16 {
    match state_id {
        2 => 0xFC80,
        3 => 0x5E69,
        4 | 5 | 7 | 13 => 0xE8A4,
        1 | 12 => 0x45BF,
        _ => 0x9CF3,
    }
}

fn default_state_zh_title(state_id: u8) -> &'static str {
    match state_id {
        1 => "工作中",
        2 => "需要确认",
        3 => "已完成",
        4 => "任务中断",
        5 => "执行失败",
        6 => "工具关闭",
        7 => "网络异常",
        10 => "等待指令",
        11 => "未激活",
        12 => "已激活",
        13 => "通信异常",
        _ => "未知状态",
    }
}

fn build_agent_render_spec(
    params: &StatusSetV2Params,
    card_mode_enabled: bool,
) -> AgentBottomRenderSpec {
    let title = params
        .custom_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_state_zh_title(params.state_id))
        .to_string();
    let (top_rgb, bottom_rgb) = match params.status_text {
        Some((top, bot)) => (rgb565_to_rgb8(top), rgb565_to_rgb8(bot)),
        None => ([255, 255, 255], [255, 255, 255]),
    };
    let bar_rgb565 = params
        .status_bar
        .map(|(c, _, _)| c)
        .unwrap_or_else(|| default_state_bar_rgb565(params.state_id));
    let bar_rgb = rgb565_to_rgb8(bar_rgb565);

    let chips = if let Some(ref custom) = params.custom_chips {
        custom
            .iter()
            .take(3)
            .map(|c| AgentChipRenderSpec {
                icon_kind: c.icon_kind,
                bg_rgb: rgb565_to_rgb8(c.bg_rgb565),
                fg_rgb: rgb565_to_rgb8(c.fg_rgb565),
                accent_rgb: rgb565_to_rgb8(c.accent_rgb565),
                text: c.text.clone(),
            })
            .collect()
    } else {
        let (bg565, fg565) = params.chip_style.unwrap_or((0x2124, 0xFFFF));
        let dot565 = params.source_dot_rgb565.unwrap_or(bar_rgb565);
        let clk565 = if params.chip_style.is_some() { fg565 } else { 0xA514 };
        let src_text = params
            .source_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("SRC UNKNOWN")
            .to_string();
        let dur_text = if params.elapsed_sec < 60 {
            format!("{} s", params.elapsed_sec)
        } else {
            format!("{} min", (params.elapsed_sec / 60).min(99))
        };
        vec![
            AgentChipRenderSpec {
                icon_kind: 1,
                bg_rgb: rgb565_to_rgb8(bg565),
                fg_rgb: rgb565_to_rgb8(fg565),
                accent_rgb: rgb565_to_rgb8(dot565),
                text: src_text,
            },
            AgentChipRenderSpec {
                icon_kind: 2,
                bg_rgb: rgb565_to_rgb8(bg565),
                fg_rgb: rgb565_to_rgb8(fg565),
                accent_rgb: rgb565_to_rgb8(clk565),
                text: dur_text,
            },
        ]
    };

    AgentBottomRenderSpec {
        title,
        title_top_rgb: top_rgb,
        title_bottom_rgb: bottom_rgb,
        bar_rgb,
        card_mode_enabled,
        chips,
    }
}

fn send_bottom_canvas_on_port(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    target: u8,
    encoded: &EncodedBottomCanvas,
    ttl_sec: u16,
    bind_id: u32,
) -> Result<(), DeviceError> {
    send_bottom_canvas_with_flags_on_port(port, seq, target, 0, encoded, ttl_sec, bind_id)
}

fn send_bottom_canvas_with_flags_on_port(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    target: u8,
    canvas_flags: u8,
    encoded: &EncodedBottomCanvas,
    ttl_sec: u16,
    bind_id: u32,
) -> Result<(), DeviceError> {
    let begin_payload = build_canvas_begin_payload_with_flags(
        target,
        encoded.format,
        canvas_flags,
        encoded.x,
        encoded.y,
        encoded.w,
        encoded.h,
        ttl_sec,
        encoded.body.len() as u16,
        encoded.crc32c,
        bind_id,
    );
    let b_resp = exchange_on_port(port, seq, cmd::CANVAS_BEGIN, &begin_payload, 1500)?;
    if b_resp.status != 0 {
        return Err(DeviceError::DeviceStatus(b_resp.status));
    }

    let mut offset = 0usize;
    while offset < encoded.body.len() {
        let end = (offset + BOTTOM_CANVAS_WRITE_CHUNK_MAX).min(encoded.body.len());
        let flags = if end == encoded.body.len() {
            WRITE_FLAG_FINAL
        } else {
            0
        };
        let w_payload =
            build_canvas_write_payload(target, flags, offset as u16, &encoded.body[offset..end]);
        // PERSIST_FLASH 的 FINAL 帧需要擦写最多 25 页 Flash（~40 ms），预留 2500 ms 超时余量
        let timeout_ms = if (canvas_flags & FLAG_PERSIST_FLASH) != 0 && flags == WRITE_FLAG_FINAL {
            2500
        } else {
            1200
        };
        let w_resp = exchange_on_port(port, seq, cmd::CANVAS_WRITE, &w_payload, timeout_ms)?;
        if w_resp.status != 0 {
            return Err(DeviceError::DeviceStatus(w_resp.status));
        }
        offset = end;
    }
    Ok(())
}

fn clear_bottom_canvas_on_port(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    target: u8,
) -> Result<(), DeviceError> {
    let payload = build_canvas_clear_payload(target);
    let resp = exchange_on_port(port, seq, cmd::CANVAS_CLEAR, &payload, 800)?;
    if resp.status != 0 {
        return Err(DeviceError::DeviceStatus(resp.status));
    }
    Ok(())
}

fn build_snapshot(
    port_name: &str,
    hello: &HelloInfo,
    caps: Option<DeviceCaps>,
    mode: String,
) -> ConnectedDeviceSnapshot {
    let (board_id, board_name, board_resolution) = match &caps {
        Some(c) if c.width == 428 && c.height == 142 => (
            "bar-279".to_string(),
            "PeekBit Bar 2.79\"".to_string(),
            format!("2.79 英寸 {}x{}", c.width, c.height),
        ),
        Some(c) if c.width == 240 && c.height == 280 => (
            "mini-169".to_string(),
            "PeekBit Mini 1.69\"".to_string(),
            format!("1.69 英寸 {}x{}", c.width, c.height),
        ),
        Some(c) => (
            "bar-279".to_string(),
            "PeekBit Device".to_string(),
            format!("{}x{}", c.width, c.height),
        ),
        None => (
            "bar-279".to_string(),
            "PeekBit Device".to_string(),
            if mode == "boot" {
                "Bootloader 恢复模式".to_string()
            } else {
                "2.79 英寸 428x142".to_string()
            },
        ),
    };

    // 根据 GET_CAPS.profile 自动识别固件家族与具体形态：
    // profile=1 -> clock-agent-frames, profile=2 -> clock-agent-proc, profile=3 -> hw-monitor
    let detected_app_id = match &caps {
        Some(c) if c.profile == 1 => Some("clock-agent-frames".to_string()),
        Some(c) if c.profile == 2 => Some("clock-agent-proc".to_string()),
        Some(c) if c.profile == 3 => Some("hw-monitor".to_string()),
        _ => None,
    };
    let detected_profile = match &caps {
        Some(c) if c.profile == 3 => "hw-monitor".to_string(),
        _ => "clock-agent".to_string(),
    };

    let installed_build_ver = if mode == "boot" {
        hello.installed_app_ver
    } else if hello.installed_app_ver != 0 {
        hello.installed_app_ver
    } else {
        hello.fw_ver
    };
    let display_ver = if mode == "boot" {
        hello.boot_ver
    } else {
        installed_build_ver
    };
    let fw_major = (display_ver >> 16) & 0xFF;
    let fw_minor = (display_ver >> 8) & 0xFF;
    let fw_patch = display_ver & 0xFF;
    let firmware_label = if mode == "boot" {
        format!("Bootloader v{fw_major}.{fw_minor}.{fw_patch}")
    } else {
        format!(
            "{} v{fw_major}.{fw_minor}.{fw_patch}",
            detected_app_id.as_deref().unwrap_or(&detected_profile)
        )
    };

    ConnectedDeviceSnapshot {
        port_name: port_name.to_string(),
        uid_hex: hello.uid_hex.clone(),
        mode,
        board_id,
        detected_profile,
        detected_app_id,
        installed_build_ver,
        board_name,
        board_resolution,
        firmware_label,
        caps,
    }
}

fn next_seq(seq: &mut u16) -> u16 {
    let cur = *seq;
    *seq = if *seq == u16::MAX { 1 } else { *seq + 1 };
    cur
}

fn exchange_on_port(
    port: &mut dyn SerialPort,
    seq: &mut u16,
    command: u8,
    payload: &[u8],
    timeout_ms: u64,
) -> Result<Ufw1Response, DeviceError> {
    let req_seq = next_seq(seq);
    let wire = encode_wire_frame(command, req_seq, payload)?;

    // 先清陈旧 RX 并前置 0x00 定界符
    let _ = port.clear(serialport::ClearBuffer::Input);
    let mut tx = Vec::with_capacity(1 + wire.len());
    tx.push(0x00);
    tx.extend_from_slice(&wire);
    port.write_all(&tx)?;
    port.flush()?;

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut rx_frame: Vec<u8> = Vec::with_capacity(128);
    let mut buf = [0u8; 256];

    while Instant::now() < deadline {
        match port.read(&mut buf) {
            Ok(0) => continue,
            Ok(n) => {
                for &b in &buf[..n] {
                    if b == 0x00 {
                        if !rx_frame.is_empty() {
                            if let Ok(resp) = decode_response_frame(&rx_frame) {
                                if resp.seq == req_seq && resp.request_cmd == command {
                                    return Ok(resp);
                                }
                            }
                            rx_frame.clear();
                        }
                    } else {
                        rx_frame.push(b);
                        if rx_frame.len() > ufw1::UFW1_MAX_PAYLOAD + 64 {
                            rx_frame.clear();
                        }
                    }
                }
            }
            Err(ref e) if e.kind() == ErrorKind::TimedOut => continue,
            Err(e) => return Err(DeviceError::Io(e)),
        }
    }

    Err(DeviceError::Timeout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_hours_handles_overnight_and_daytime() {
        // 跨午夜 22:00 - 08:00
        assert!(is_in_quiet_hours(22, 22, 8));
        assert!(is_in_quiet_hours(23, 22, 8));
        assert!(is_in_quiet_hours(0, 22, 8));
        assert!(is_in_quiet_hours(7, 22, 8));
        assert!(!is_in_quiet_hours(8, 22, 8));
        assert!(!is_in_quiet_hours(14, 22, 8));
        assert!(!is_in_quiet_hours(21, 22, 8));

        // 同日 01:00 - 06:00
        assert!(is_in_quiet_hours(1, 1, 6));
        assert!(is_in_quiet_hours(5, 1, 6));
        assert!(!is_in_quiet_hours(6, 1, 6));
        assert!(!is_in_quiet_hours(0, 1, 6));

        // 起止相等表示不静音
        assert!(!is_in_quiet_hours(22, 22, 22));
    }

    #[test]
    fn firmware_capabilities_respects_auto_and_override() {
        let auto_default = resolve_firmware_capabilities(None, "auto");
        assert_eq!(auto_default.profile_id, "clock-agent");
        assert!(auto_default.supports_agent_status);
        assert!(auto_default.supports_online_tags);

        let auto_hw = resolve_firmware_capabilities(Some("hw-monitor"), "auto");
        assert_eq!(auto_hw.profile_id, "hw-monitor");
        assert!(!auto_hw.supports_agent_status);
        assert!(auto_hw.supports_hw_monitor_stream);

        let manual_override = resolve_firmware_capabilities(Some("clock-agent"), "hw-monitor");
        assert_eq!(manual_override.profile_id, "hw-monitor");
        assert!(!manual_override.supports_agent_status);
    }

    #[test]
    fn effective_home_skin_falls_back_when_custom_slot_missing() {
        let fonts = HardwareFontResources {
            connected: true,
            synced_from_device: true,
            slots: vec![
                HardwareFontSlotView {
                    slot: 0,
                    available: true,
                    incompatible: false,
                    crc32c: 0x1234_5678,
                    sfnt_bytes: None,
                },
                HardwareFontSlotView {
                    slot: 1,
                    available: false,
                    incompatible: false,
                    crc32c: 0,
                    sfnt_bytes: None,
                },
            ],
        };
        assert_eq!(resolve_effective_home_skin(0, Some(&fonts)), 0);
        assert_eq!(resolve_effective_home_skin(1, Some(&fonts)), 1);
        assert_eq!(resolve_effective_home_skin(2, Some(&fonts)), 2);
        assert_eq!(resolve_effective_home_skin(3, Some(&fonts)), 0);
        assert_eq!(resolve_effective_home_skin(9, Some(&fonts)), 0);
    }
}
