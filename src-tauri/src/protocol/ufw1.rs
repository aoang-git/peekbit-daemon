//! UFW1 帧编解码与基础连接指令载荷（对齐 peekbit-spec/contracts/UFW1_PROTOCOL.md）

use chrono::{DateTime, Datelike, Local, Timelike};
use thiserror::Error;

use super::cobs::{self, CobsError};
use super::crc32c::crc32c;

pub const UFW1_MAGIC: [u8; 4] = *b"UFW1";
pub const UFW1_HEADER_BYTES: usize = 9;
pub const UFW1_CRC_BYTES: usize = 4;
pub const UFW1_MAX_PAYLOAD: usize = 260;

pub mod cmd {
    pub const HELLO: u8 = 0x01;
    pub const RUN_APP: u8 = 0x09;
    pub const GET_CAPS: u8 = 0x20;
    pub const GET_STATUS: u8 = 0x21;
    pub const PING: u8 = 0x25;
    pub const SET_TIME: u8 = 0x30;
    pub const SET_HOME: u8 = 0x32;
    pub const SET_TAG: u8 = 0x33;
    pub const GET_DEVICE_SETTINGS: u8 = 0x37;
    pub const SET_DEVICE_SETTINGS: u8 = 0x38;
    pub const GET_FACE_CATALOG: u8 = 0x41;
    pub const FACE_PLAY: u8 = 0x43;
    pub const GET_CLOCK_STYLE: u8 = 0x50;
    pub const GET_TAG_COLOR_PROFILE: u8 = 0x52;
    pub const SET_TAG_COLOR_PROFILE: u8 = 0x53;
    pub const GET_BRIGHTNESS: u8 = 0x54;
    pub const SET_BRIGHTNESS: u8 = 0x55;
    pub const SET_BRIGHTNESS_PREVIEW: u8 = 0x56;
    pub const BUZZER_PLAY: u8 = 0x57;
    pub const GET_FACE_EXT: u8 = 0x58;
    pub const SET_FACE_EXT: u8 = 0x59;
    pub const GET_PERSIST_TAGS: u8 = 0x5C;
    pub const SET_PERSIST_TAGS: u8 = 0x5D;
    pub const GET_FONT_CHARSET: u8 = 0x5E;
    pub const STATUS_SET: u8 = 0x60;
    pub const STATUS_CLEAR: u8 = 0x61;
    pub const CANVAS_BEGIN: u8 = 0x64;
    pub const CANVAS_WRITE: u8 = 0x65;
    pub const CANVAS_COMMIT: u8 = 0x66;
    pub const CANVAS_CLEAR: u8 = 0x67;
    pub const RESOURCE_INFO: u8 = 0x70;
    pub const RESOURCE_READ: u8 = 0x75;
}

pub const FEATURE_SGPK3_SFNT2: u32 = 1 << 11;
pub const FEATURE_AGENT_GROUP_V2: u32 = 1 << 13;
pub const FEATURE_PERSIST_TAGS: u32 = 1 << 14;
pub const FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM: u32 = 1 << 15;
pub const FEATURE_OFFLINE_DIM: u32 = 1 << 16;
pub const FEATURE_BOTTOM_CANVAS: u32 = 1 << 17;
pub const FEATURE_BOTTOM_CANVAS_FLASH_PERSIST: u32 = 1 << 18;

/// 过滤为合法 BMP UTF-8（保留可打印 ASCII 0x20..=0x7E 与 >= U+00A0 的 BMP 字符），按字符边界截断至 max_bytes。
pub fn sanitize_utf8_bmp_bytes(text: &str, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len().min(max_bytes));
    let mut buf = [0u8; 4];
    for ch in text.chars() {
        let cp = ch as u32;
        let valid = (0x20..=0x7E).contains(&cp)
            || ((0x00A0..=0xFFFF).contains(&cp) && !(0xD800..=0xDFFF).contains(&cp));
        if !valid {
            continue;
        }
        let encoded = ch.encode_utf8(&mut buf).as_bytes();
        if out.len() + encoded.len() > max_bytes {
            break;
        }
        out.extend_from_slice(encoded);
    }
    out
}

pub const FACE_WIRE_AUTO: u32 = 0x0000_0000;
pub const FACE_WIRE_RANDOM: u32 = 0xFFFF_FFFF;
pub const FACE_WIRE_CUSTOM_BASE: u32 = 0x0300_0001;
pub const RESOURCE_KIND_SGPK: u8 = 1;
pub const RESOURCE_MAX_CHUNK_BYTES: usize = 248;

/// 将配置中保存的 faceId 归一化为固件 0x60 wire_id：
/// - 兼容旧配置中的短槽位号 1..=32 -> 0x0300_0001..=0x0300_0020
/// - 支持 AUTO(0)、RANDOM(0xFFFFFFFF)、内置表情(0x01xxxxxx)、内置图标(0x02xxxxxx)、自定义槽(0x03000001..=0x03000020)
pub fn normalize_face_wire_id(raw: u32) -> Option<u32> {
    if raw == FACE_WIRE_AUTO || raw == FACE_WIRE_RANDOM {
        return Some(raw);
    }
    if (1..=32).contains(&raw) {
        return Some(0x0300_0000 + raw);
    }
    if (FACE_WIRE_CUSTOM_BASE..FACE_WIRE_CUSTOM_BASE + 32).contains(&raw) {
        return Some(raw);
    }
    let kind = (raw >> 24) & 0xFF;
    if kind == 0x01 || kind == 0x02 {
        return Some(raw);
    }
    None
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("UFW1 载荷超长: {0} B（上限 260 B）")]
    PayloadTooLarge(usize),
    #[error("COBS 解码失败: {0}")]
    Cobs(#[from] CobsError),
    #[error("UFW1 帧长度不足: {0} B")]
    FrameTooShort(usize),
    #[error("UFW1 魔数不匹配")]
    BadMagic,
    #[error("UFW1 声明载荷长度与实际长度不符")]
    LengthMismatch,
    #[error("UFW1 CRC32C 校验失败")]
    BadCrc,
    #[error("UFW1 响应载荷不足: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ufw1Response {
    pub cmd: u8,
    pub request_cmd: u8,
    pub seq: u16,
    pub status: u8,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct HelloInfo {
    pub role: u8,
    pub valid: bool,
    pub uid_hex: String,
    pub product: u32,
    pub hardware: u32,
    pub fw_ver: u32,
    pub boot_ver: u32,
    pub installed_app_ver: u32,
}

#[derive(Debug, Clone)]
pub struct DeviceCaps {
    pub version: u8,
    pub profile: u8,
    pub width: u16,
    pub height: u16,
    pub max_payload: u16,
    pub features: u32,
    pub features_hi: u32,
    pub bottom_canvas_max_bytes: u16,
    pub bottom_canvas_formats: u8,
    pub lease_min_ms: u16,
    pub lease_max_ms: u16,
    pub lease_default_ms: u16,
    pub renew_default_ms: u16,
    pub status_mask: u16,
}

#[derive(Debug, Clone)]
pub struct DeviceSettingsData {
    pub minute_face_enabled: bool,
    pub minute_trigger_second: u8,
    pub color_rgb565: u16,
    pub skin: u8,
    pub animation: u8,
    pub saved_orientation: u8,
    pub duration_seconds: u8,
}

#[derive(Debug, Clone)]
pub struct BrightnessData {
    pub default_brightness: u8,
    pub night_brightness: u8,
    pub night_start_hour: u8,
    pub night_end_hour: u8,
    pub active_brightness: u8,
    pub offline_dim_supported: bool,
    pub offline_dim_enabled: bool,
    pub offline_dim_brightness: u8,
    pub offline_dim_delay_sec: u16,
}

#[derive(Debug, Clone)]
pub struct FaceExtData {
    pub face_fg_rgb565: u16,
    pub face_eye_rgb565: u16,
    pub face_badge_rgb565: u16,
    pub badge_visible: bool,
    pub badge_pos: u8,
    pub startup_beep: bool,
}

#[derive(Debug, Clone)]
pub struct PersistTagSlot {
    pub slot_index: u8, // 0 -> tag_id 14, 1 -> tag_id 15
    pub enabled: bool,
    pub bg_rgb565: u16,
    pub fg_rgb565: u16,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct PersistTagsData {
    pub offline_local_mask: u8, // bit0=日期(1), bit1=星期(2), bit2=农历(3)
    pub slots: [PersistTagSlot; 2],
}

#[derive(Debug, Clone, Copy)]
pub struct BuzzerStep {
    pub start_hz: u16,
    pub end_hz: u16,
    pub duty_permille: u16,
    pub duration_ms: u16,
}

/// 编码 UFW1 完整线缆帧（COBS + 尾随 0x00 定界符）
pub fn encode_wire_frame(cmd: u8, seq: u16, payload: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    if payload.len() > UFW1_MAX_PAYLOAD {
        return Err(ProtocolError::PayloadTooLarge(payload.len()));
    }
    let mut raw = Vec::with_capacity(UFW1_HEADER_BYTES + payload.len() + UFW1_CRC_BYTES);
    raw.extend_from_slice(&UFW1_MAGIC);
    raw.push(cmd);
    raw.extend_from_slice(&seq.to_le_bytes());
    raw.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    raw.extend_from_slice(payload);
    let crc = crc32c(&raw);
    raw.extend_from_slice(&crc.to_le_bytes());

    let mut wire = cobs::encode(&raw);
    wire.push(0x00);
    Ok(wire)
}

/// 解码去掉尾随 0x00 后的 COBS 响应帧
pub fn decode_response_frame(cobs_frame: &[u8]) -> Result<Ufw1Response, ProtocolError> {
    let raw = cobs::decode(cobs_frame)?;
    if raw.len() < UFW1_HEADER_BYTES + UFW1_CRC_BYTES {
        return Err(ProtocolError::FrameTooShort(raw.len()));
    }
    if raw[0..4] != UFW1_MAGIC {
        return Err(ProtocolError::BadMagic);
    }
    let payload_len = u16::from_le_bytes([raw[7], raw[8]]) as usize;
    if raw.len() != UFW1_HEADER_BYTES + payload_len + UFW1_CRC_BYTES {
        return Err(ProtocolError::LengthMismatch);
    }
    let crc_offset = UFW1_HEADER_BYTES + payload_len;
    let expected_crc = u32::from_le_bytes([
        raw[crc_offset],
        raw[crc_offset + 1],
        raw[crc_offset + 2],
        raw[crc_offset + 3],
    ]);
    let actual_crc = crc32c(&raw[..crc_offset]);
    if expected_crc != actual_crc {
        return Err(ProtocolError::BadCrc);
    }

    let resp_cmd = raw[4];
    let seq = u16::from_le_bytes([raw[5], raw[6]]);
    let payload = &raw[UFW1_HEADER_BYTES..crc_offset];
    if payload.is_empty() {
        return Err(ProtocolError::InvalidResponse("缺少 status 字节".into()));
    }
    Ok(Ufw1Response {
        cmd: resp_cmd,
        request_cmd: resp_cmd & 0x7F,
        seq,
        status: payload[0],
        data: payload[1..].to_vec(),
    })
}

pub fn build_hello_payload(nonce: u32) -> [u8; 4] {
    nonce.to_le_bytes()
}

pub fn parse_hello_response(data: &[u8]) -> Result<HelloInfo, ProtocolError> {
    if data.len() < 50 {
        return Err(ProtocolError::InvalidResponse(format!(
            "HELLO 响应长度不足: {} B (期望 >= 50 B)",
            data.len()
        )));
    }
    let uid_hex = data[2..14]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<String>();
    let rd_u32 = |off: usize| -> u32 {
        u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
    };
    Ok(HelloInfo {
        role: data[0],
        valid: data[1] != 0,
        uid_hex,
        product: rd_u32(14),
        hardware: rd_u32(18),
        fw_ver: rd_u32(22),
        boot_ver: rd_u32(38),
        installed_app_ver: rd_u32(46),
    })
}

pub fn parse_caps_response(data: &[u8]) -> Result<DeviceCaps, ProtocolError> {
    if data.len() < 8 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_CAPS 响应长度不足: {} B (期望 >= 8 B)",
            data.len()
        )));
    }
    let rd_u16 = |off: usize, default: u16| -> u16 {
        if off + 2 <= data.len() {
            u16::from_le_bytes([data[off], data[off + 1]])
        } else {
            default
        }
    };
    let rd_u32 = |off: usize, default: u32| -> u32 {
        if off + 4 <= data.len() {
            u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
        } else {
            default
        }
    };
    Ok(DeviceCaps {
        version: data[0],
        profile: data[1],
        width: rd_u16(2, 428),
        height: rd_u16(4, 142),
        max_payload: rd_u16(6, 260),
        features: rd_u32(18, 0),
        features_hi: rd_u32(40, 0),
        bottom_canvas_max_bytes: rd_u16(44, 0),
        bottom_canvas_formats: if data.len() > 46 { data[46] } else { 0 },
        lease_min_ms: rd_u16(30, 3000),
        lease_max_ms: rd_u16(32, 30000),
        lease_default_ms: rd_u16(34, 10000),
        renew_default_ms: rd_u16(36, 4000),
        status_mask: rd_u16(38, 0),
    })
}

pub fn hex_to_rgb565(hex: &str) -> u16 {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return 0xFFFF;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(255) as u16;
    let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(255) as u16;
    let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(255) as u16;
    ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
}

pub fn rgb565_to_hex(v: u16) -> String {
    let r5 = (v >> 11) & 0x1F;
    let g6 = (v >> 5) & 0x3F;
    let b5 = v & 0x1F;
    let r = (r5 << 3) | (r5 >> 2);
    let g = (g6 << 2) | (g6 >> 4);
    let b = (b5 << 3) | (b5 >> 2);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// 0x52 GET_TAG_COLOR_PROFILE（46 B -> 8 项 (mode, bg_rgb565, fg_rgb565)）
pub fn parse_tag_color_profile_response(data: &[u8]) -> Result<[(u8, u16, u16); 8], ProtocolError> {
    if data.len() < 42 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_TAG_COLOR_PROFILE 响应长度不足: {} B",
            data.len()
        )));
    }
    let mut entries = [(0u8, 0u16, 0u16); 8];
    for (i, item) in entries.iter_mut().enumerate() {
        let base = 2 + i * 5;
        let mode = if data[base] != 0 { 1 } else { 0 };
        let bg = u16::from_le_bytes([data[base + 1], data[base + 2]]);
        let fg = u16::from_le_bytes([data[base + 3], data[base + 4]]);
        *item = (mode, bg, fg);
    }
    Ok(entries)
}

/// 0x5C GET_PERSIST_TAGS（102 B）
pub fn parse_persist_tags_response(data: &[u8]) -> Result<PersistTagsData, ProtocolError> {
    if data.len() < 102 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_PERSIST_TAGS 响应长度不足: {} B (期望 >= 102 B)",
            data.len()
        )));
    }
    let mask = data[6] & 0x07;
    let mut slots: Vec<PersistTagSlot> = Vec::with_capacity(2);
    for i in 0..2usize {
        let base = 8 + i * 47;
        let enabled = data[base] != 0;
        let bg_rgb565 = u16::from_le_bytes([data[base + 1], data[base + 2]]);
        let fg_rgb565 = u16::from_le_bytes([data[base + 3], data[base + 4]]);
        let text_len = (data[base + 5] as usize).min(40);
        let text = String::from_utf8_lossy(&data[base + 6..base + 6 + text_len]).to_string();
        slots.push(PersistTagSlot {
            slot_index: i as u8,
            enabled,
            bg_rgb565,
            fg_rgb565,
            text,
        });
    }
    Ok(PersistTagsData {
        offline_local_mask: mask,
        slots: [slots[0].clone(), slots[1].clone()],
    })
}

/// 0x5D SET_PERSIST_TAGS（9 + text_len B，支持 UTF-8）
pub fn build_set_persist_tag_payload(
    slot_index: u8,
    enabled: bool,
    bg_rgb565: u16,
    fg_rgb565: u16,
    offline_local_mask: Option<u8>,
    text: &str,
) -> Vec<u8> {
    let bytes: Vec<u8> = if slot_index == 0xFF {
        Vec::new()
    } else {
        sanitize_utf8_bmp_bytes(text, 40)
    };
    let mut buf = Vec::with_capacity(9 + bytes.len());
    buf.push(1); // wire schema 1
    buf.push(slot_index);
    buf.push(if enabled { 1 } else { 0 });
    buf.extend_from_slice(&bg_rgb565.to_le_bytes());
    buf.extend_from_slice(&fg_rgb565.to_le_bytes());
    buf.push(offline_local_mask.map(|m| m & 0x07).unwrap_or(0xFF));
    buf.push(bytes.len() as u8);
    buf.extend_from_slice(&bytes);
    buf
}

/// 0x32 SET_HOME：skin(u8) + count(u8, 0..5) + tags[count]
pub fn build_set_home_payload(skin: u8, tag_ids: &[u8]) -> Vec<u8> {
    let mut unique: Vec<u8> = Vec::with_capacity(5);
    for &id in tag_ids {
        if !unique.contains(&id) && unique.len() < 5 {
            unique.push(id);
        }
    }
    let mut buf = Vec::with_capacity(2 + unique.len());
    buf.push(skin);
    buf.push(unique.len() as u8);
    buf.extend_from_slice(&unique);
    buf
}

/// 0x33 SET_TAG（纯文本）：tag_id(u8) + type(u8, 0x10=UTF-8/ASCII) + ttl_s(u16 LE) + text_utf8
pub fn build_set_tag_payload(tag_id: u8, tag_type: u8, ttl_sec: u16, text: &str) -> Vec<u8> {
    let bytes = sanitize_utf8_bmp_bytes(text, 40);
    let mut buf = Vec::with_capacity(4 + bytes.len());
    buf.push(tag_id);
    buf.push(tag_type);
    buf.extend_from_slice(&ttl_sec.to_le_bytes());
    buf.extend_from_slice(&bytes);
    buf
}

/// 0x33 SET_TAG（带配色 STYLED = 0x11，适用于 tag_id 9..=13，纯 RAM 零 Flash 写入）：
/// tag_id(u8) + 0x11(u8) + ttl_s(u16 LE) + bg_rgb565(u16 LE) + fg_rgb565(u16 LE) + text_utf8
pub fn build_set_styled_tag_payload(
    tag_id: u8,
    ttl_sec: u16,
    bg_rgb565: u16,
    fg_rgb565: u16,
    text: &str,
) -> Vec<u8> {
    let bytes = sanitize_utf8_bmp_bytes(text, 40);
    let mut buf = Vec::with_capacity(8 + bytes.len());
    buf.push(tag_id);
    buf.push(0x11);
    buf.extend_from_slice(&ttl_sec.to_le_bytes());
    buf.extend_from_slice(&bg_rgb565.to_le_bytes());
    buf.extend_from_slice(&fg_rgb565.to_le_bytes());
    buf.extend_from_slice(&bytes);
    buf
}

/// 0x53 SET_TAG_COLOR_PROFILE（41 B，schema 1 + 8 × (mode:u8, bg:u16 LE, fg:u16 LE)）
pub fn build_set_tag_color_profile_payload(entries: &[(u8, u16, u16); 8]) -> [u8; 41] {
    let mut buf = [0u8; 41];
    buf[0] = 1;
    for (i, &(mode, bg, fg)) in entries.iter().enumerate() {
        let base = 1 + i * 5;
        buf[base] = if mode != 0 { 1 } else { 0 };
        if mode != 0 {
            buf[base + 1..base + 3].copy_from_slice(&bg.to_le_bytes());
            buf[base + 3..base + 5].copy_from_slice(&fg.to_le_bytes());
        }
    }
    buf
}

/// 0x30 SET_TIME（8 B）：[year-2000, month, day, weekday(1..7), hour, minute, second, 0]
pub fn build_set_time_payload(now: DateTime<Local>) -> [u8; 8] {
    let year = now.year().saturating_sub(2000).clamp(0, 99) as u8;
    let weekday = now.weekday().number_from_monday() as u8; // 1=Mon .. 7=Sun
    [
        year,
        now.month() as u8,
        now.day() as u8,
        weekday,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
        0,
    ]
}

pub fn parse_device_settings_response(data: &[u8]) -> Result<DeviceSettingsData, ProtocolError> {
    if data.len() < 15 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_DEVICE_SETTINGS 响应长度不足: {} B (期望 >= 15 B)",
            data.len()
        )));
    }
    Ok(DeviceSettingsData {
        minute_face_enabled: data[2] != 0,
        minute_trigger_second: data[3],
        color_rgb565: u16::from_le_bytes([data[4], data[5]]),
        skin: data[6],
        animation: data[7],
        saved_orientation: data[8],
        duration_seconds: data[10],
    })
}

pub fn build_set_device_settings_payload(s: &DeviceSettingsData, font_crc: u32) -> [u8; 13] {
    let mut buf = [0u8; 13];
    buf[0] = 4; // wire schema 4
    buf[1] = if s.minute_face_enabled { 1 } else { 0 };
    buf[2] = s.minute_trigger_second.min(59);
    buf[3..5].copy_from_slice(&s.color_rgb565.to_le_bytes());
    buf[5] = s.skin;
    buf[6] = s.animation;
    buf[7] = if s.saved_orientation != 0 { 1 } else { 0 };
    buf[8] = s.duration_seconds.clamp(1, 60);
    let effective_crc = if s.skin >= 2 { font_crc } else { 0 };
    buf[9..13].copy_from_slice(&effective_crc.to_le_bytes());
    buf
}

pub const OFFLINE_DIM_DELAY_MIN_SEC: u16 = 10;
pub const OFFLINE_DIM_DELAY_MAX_SEC: u16 = 3600;
pub const OFFLINE_DIM_DELAY_DEFAULT_SEC: u16 = 30;

pub fn parse_brightness_response(data: &[u8]) -> Result<BrightnessData, ProtocolError> {
    if data.len() < 12 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_BRIGHTNESS 响应长度不足: {} B (期望 >= 12 B)",
            data.len()
        )));
    }
    let has_v2 = data[0] >= 2 && data.len() >= 16;
    Ok(BrightnessData {
        default_brightness: data[2],
        night_brightness: data[3],
        night_start_hour: data[4],
        night_end_hour: data[5],
        active_brightness: data[6],
        offline_dim_supported: has_v2,
        offline_dim_enabled: has_v2 && data[12] != 0,
        offline_dim_brightness: if has_v2 { data[13].min(100) } else { 0 },
        offline_dim_delay_sec: if has_v2 {
            u16::from_le_bytes([data[14], data[15]])
                .clamp(OFFLINE_DIM_DELAY_MIN_SEC, OFFLINE_DIM_DELAY_MAX_SEC)
        } else {
            OFFLINE_DIM_DELAY_DEFAULT_SEC
        },
    })
}

pub fn build_set_brightness_payload(b: &BrightnessData) -> Vec<u8> {
    if b.offline_dim_supported {
        let delay = b
            .offline_dim_delay_sec
            .clamp(OFFLINE_DIM_DELAY_MIN_SEC, OFFLINE_DIM_DELAY_MAX_SEC)
            .to_le_bytes();
        vec![
            2, // schema 2
            b.default_brightness.clamp(1, 100),
            b.night_brightness.min(100),
            b.night_start_hour.min(23),
            b.night_end_hour.min(23),
            if b.offline_dim_enabled { 1 } else { 0 },
            b.offline_dim_brightness.min(100),
            delay[0],
            delay[1],
        ]
    } else {
        vec![
            1, // schema 1 (legacy firmware)
            b.default_brightness.clamp(1, 100),
            b.night_brightness.min(100),
            b.night_start_hour.min(23),
            b.night_end_hour.min(23),
        ]
    }
}

pub fn build_set_brightness_preview_payload(percent: u8, enabled: bool) -> [u8; 2] {
    if !enabled {
        [0, 0]
    } else {
        [1, percent.min(100)]
    }
}

pub fn parse_face_ext_response(data: &[u8]) -> Result<FaceExtData, ProtocolError> {
    if data.len() < 15 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_FACE_EXT 响应长度不足: {} B (期望 >= 15 B)",
            data.len()
        )));
    }
    Ok(FaceExtData {
        face_fg_rgb565: u16::from_le_bytes([data[2], data[3]]),
        face_eye_rgb565: u16::from_le_bytes([data[4], data[5]]),
        face_badge_rgb565: u16::from_le_bytes([data[6], data[7]]),
        badge_visible: data[8] != 0,
        badge_pos: data[9],
        startup_beep: data[10] != 0,
    })
}

pub fn build_set_face_ext_payload(f: &FaceExtData) -> [u8; 10] {
    let mut buf = [0u8; 10];
    buf[0] = 1; // schema 1
    buf[1..3].copy_from_slice(&f.face_fg_rgb565.to_le_bytes());
    buf[3..5].copy_from_slice(&f.face_eye_rgb565.to_le_bytes());
    buf[5..7].copy_from_slice(&f.face_badge_rgb565.to_le_bytes());
    buf[7] = if f.badge_visible { 1 } else { 0 };
    buf[8] = f.badge_pos;
    buf[9] = if f.startup_beep { 1 } else { 0 };
    buf
}

pub fn build_buzzer_play_payload(repeat: u8, steps: &[BuzzerStep]) -> Vec<u8> {
    let clamped_repeat = repeat.clamp(1, 5);
    let count = steps.len().min(16);
    let mut buf = Vec::with_capacity(2 + count * 8);
    buf.push(clamped_repeat);
    buf.push(count as u8);
    for step in steps.iter().take(count) {
        let start = if step.start_hz == 0 {
            0
        } else {
            step.start_hz.clamp(20, 20000)
        };
        let end = if step.end_hz == 0 {
            0
        } else {
            step.end_hz.clamp(20, 20000)
        };
        let duty = if start == 0 && end == 0 {
            0
        } else {
            step.duty_permille.min(500)
        };
        let duration = step.duration_ms.clamp(1, 15000);
        buf.extend_from_slice(&start.to_le_bytes());
        buf.extend_from_slice(&end.to_le_bytes());
        buf.extend_from_slice(&duty.to_le_bytes());
        buf.extend_from_slice(&duration.to_le_bytes());
    }
    buf
}

/// 连接成功时的轻快双音提示预设（两声清脆上扬短音）
pub fn connect_success_beep_payload() -> Vec<u8> {
    build_buzzer_play_payload(
        1,
        &[
            BuzzerStep {
                start_hz: 1800,
                end_hz: 1800,
                duty_permille: 220,
                duration_ms: 55,
            },
            BuzzerStep {
                start_hz: 0,
                end_hz: 0,
                duty_permille: 0,
                duration_ms: 35,
            },
            BuzzerStep {
                start_hz: 2400,
                end_hz: 2400,
                duty_permille: 220,
                duration_ms: 75,
            },
        ],
    )
}

/// 0x60 STATUS_SET v2 TLV 0x08 单个右侧自定义胶囊条目
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusChipSpec {
    /// 0=无图标, 1=圆点, 2=时钟图标
    pub icon_kind: u8,
    pub bg_rgb565: u16,
    pub fg_rgb565: u16,
    pub accent_rgb565: u16,
    pub text: String,
}

/// 0x60 STATUS_SET v2 载荷参数（22 B 核心头 + 4*count B 动作 ID + TLV 0x01..0x08）
#[derive(Debug, Clone)]
pub struct StatusSetV2Params {
    pub source_epoch: u32,
    pub status_instance_id: u32,
    pub agent_instance_id: u32,
    pub elapsed_sec: u32,
    pub lease_ms: u16,
    /// 1=WORKING, 2=WAITING_CONFIRMATION, 3=COMPLETED, 4=FAILED, 5=INTERRUPTED, 6=UNKNOWN, 7=WAITING, 9=STANDBY
    pub state_id: u8,
    pub confidence: u8,
    /// 0=LOOP_LAST, 1=LOOP_ALL
    pub face_repeat: u8,
    pub action_ids: Vec<u32>,
    /// TLV 0x01: 1..16 B UTF-8/ASCII（省略时固件兜底 SRC UNKNOWN）
    pub source_label: Option<String>,
    /// TLV 0x02: 来源圆点 RGB565
    pub source_dot_rgb565: Option<u16>,
    /// TLV 0x03: 胶囊底色 + 字色 RGB565
    pub chip_style: Option<(u16, u16)>,
    /// TLV 0x04: 状态提示条 (bar_rgb565, effect, param)
    pub status_bar: Option<(u16, u8, u8)>,
    /// TLV 0x05: 状态主字渐变 (top_rgb565, bottom_rgb565)
    pub status_text: Option<(u16, u16)>,
    /// TLV 0x07: 自定义左下主状态标题（1..24 B UTF-8，需固件 features bit 15）
    pub custom_title: Option<String>,
    /// TLV 0x08: 自定义右侧胶囊列表（1..3 项，纯上位机推送，需固件 features bit 15）
    pub custom_chips: Option<Vec<StatusChipSpec>>,
}

/// 构造 0x60 STATUS_SET v2 载荷（对齐 peekbit-spec/contracts/UFW1_PROTOCOL.md 与黄金向量 seq9/seq10）
pub fn build_status_set_v2_payload(params: &StatusSetV2Params) -> Vec<u8> {
    let mut tlvs: Vec<u8> = Vec::new();
    // state_id == 9 (STANDBY) 规范禁止携带任何 TLV
    if params.state_id != 9 {
        if let Some(ref label) = params.source_label {
            let bytes = sanitize_utf8_bmp_bytes(label, 16);
            if !bytes.is_empty() && bytes.iter().any(|&b| b != 0x20) {
                tlvs.push(0x01);
                tlvs.push(bytes.len() as u8);
                tlvs.extend_from_slice(&bytes);
            }
        }
        if let Some(dot) = params.source_dot_rgb565 {
            tlvs.push(0x02);
            tlvs.push(2);
            tlvs.extend_from_slice(&dot.to_le_bytes());
        }
        if let Some((bg, fg)) = params.chip_style {
            tlvs.push(0x03);
            tlvs.push(4);
            tlvs.extend_from_slice(&bg.to_le_bytes());
            tlvs.extend_from_slice(&fg.to_le_bytes());
        }
        if let Some((bar, effect, param)) = params.status_bar {
            tlvs.push(0x04);
            tlvs.push(4);
            tlvs.extend_from_slice(&bar.to_le_bytes());
            tlvs.push(effect);
            tlvs.push(param);
        }
        if let Some((top, bottom)) = params.status_text {
            tlvs.push(0x05);
            tlvs.push(4);
            tlvs.extend_from_slice(&top.to_le_bytes());
            tlvs.extend_from_slice(&bottom.to_le_bytes());
        }
        if let Some(ref title) = params.custom_title {
            let bytes = sanitize_utf8_bmp_bytes(title, 24);
            if !bytes.is_empty() && bytes.iter().any(|&b| b != 0x20) {
                tlvs.push(0x07);
                tlvs.push(bytes.len() as u8);
                tlvs.extend_from_slice(&bytes);
            }
        }
        if let Some(ref chips) = params.custom_chips {
            let mut body: Vec<u8> = Vec::new();
            let mut encoded_count = 0u8;
            body.push(0); // placeholder for count
            for chip in chips.iter().take(3) {
                let text_bytes = sanitize_utf8_bmp_bytes(&chip.text, 28);
                if text_bytes.is_empty() || !text_bytes.iter().any(|&b| b != 0x20) {
                    continue;
                }
                body.push(chip.icon_kind.min(2));
                body.extend_from_slice(&chip.bg_rgb565.to_le_bytes());
                body.extend_from_slice(&chip.fg_rgb565.to_le_bytes());
                body.extend_from_slice(&chip.accent_rgb565.to_le_bytes());
                body.push(text_bytes.len() as u8);
                body.extend_from_slice(&text_bytes);
                encoded_count += 1;
            }
            if encoded_count > 0 && body.len() <= 200 {
                body[0] = encoded_count;
                tlvs.push(0x08);
                tlvs.push(body.len() as u8);
                tlvs.extend_from_slice(&body);
            }
        }
    }

    let actions: &[u32] = if params.action_ids.is_empty() {
        &[0x0000_0000]
    } else {
        &params.action_ids[..params.action_ids.len().min(16)]
    };

    let mut buf = Vec::with_capacity(22 + actions.len() * 4 + tlvs.len());
    buf.extend_from_slice(&params.source_epoch.to_le_bytes());
    buf.extend_from_slice(&params.status_instance_id.to_le_bytes());
    buf.extend_from_slice(&params.agent_instance_id.to_le_bytes());
    buf.extend_from_slice(&params.elapsed_sec.to_le_bytes());
    buf.extend_from_slice(&params.lease_ms.to_le_bytes());
    buf.push(params.state_id);
    buf.push(params.confidence);
    buf.push(params.face_repeat);
    buf.push(actions.len() as u8);
    for &id in actions {
        buf.extend_from_slice(&id.to_le_bytes());
    }
    buf.extend_from_slice(&tlvs);
    buf
}

/// 构造 0x61 STATUS_CLEAR 载荷（12 B：epoch:u32, status_instance_id:u32, reason:u8, 0, 0, 0）
pub fn build_status_clear_payload(
    source_epoch: u32,
    status_instance_id: u32,
    reason: u8,
) -> [u8; 12] {
    let mut buf = [0u8; 12];
    buf[0..4].copy_from_slice(&source_epoch.to_le_bytes());
    buf[4..8].copy_from_slice(&status_instance_id.to_le_bytes());
    buf[8] = reason;
    buf
}

#[derive(Debug, Clone)]
pub struct FaceCatalogItem {
    pub wire_id: u32,
    pub slot_handle: u8,
    pub caps: u8,
    pub key: String,
    /// "auto" | "builtin-face" | "builtin-icon" | "custom"
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct FaceCatalogPage {
    pub next_cursor: u8,
    pub entries: Vec<FaceCatalogItem>,
}

/// 0x41 GET_FACE_CATALOG 请求（1 B）：cursor(u8)
pub fn build_get_face_catalog_payload(cursor: u8) -> [u8; 1] {
    [cursor]
}

/// 0x41 GET_FACE_CATALOG 响应：[next_cursor:u8, count:u8, (wire_id:u32, handle:u8, caps:u8, key_len:u8, key[])*]
pub fn parse_get_face_catalog_response(data: &[u8]) -> Result<FaceCatalogPage, ProtocolError> {
    if data.len() < 2 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_FACE_CATALOG 响应长度不足: {} B (期望 >= 2 B)",
            data.len()
        )));
    }
    let next_cursor = data[0];
    let count = data[1] as usize;
    let mut entries = Vec::with_capacity(count);
    let mut off = 2usize;
    for i in 0..count {
        if off + 7 > data.len() {
            return Err(ProtocolError::InvalidResponse(format!(
                "GET_FACE_CATALOG 第 {i} 项头部截断"
            )));
        }
        let wire_id = u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
        let slot_handle = data[off + 4];
        let caps = data[off + 5];
        let key_len = data[off + 6] as usize;
        off += 7;
        if off + key_len > data.len() {
            return Err(ProtocolError::InvalidResponse(format!(
                "GET_FACE_CATALOG 第 {i} 项 key 截断"
            )));
        }
        let key = String::from_utf8_lossy(&data[off..off + key_len]).to_string();
        off += key_len;

        let kind_byte = (wire_id >> 24) & 0xFF;
        let kind = if wire_id == FACE_WIRE_AUTO {
            "auto"
        } else if (FACE_WIRE_CUSTOM_BASE..FACE_WIRE_CUSTOM_BASE + 32).contains(&wire_id) {
            "custom"
        } else if kind_byte == 0x02 {
            "builtin-icon"
        } else {
            "builtin-face"
        }
        .to_string();

        entries.push(FaceCatalogItem {
            wire_id,
            slot_handle,
            caps,
            key,
            kind,
        });
    }
    Ok(FaceCatalogPage {
        next_cursor,
        entries,
    })
}

#[derive(Debug, Clone)]
pub struct MediaResourceInfo {
    pub schema: u8,
    pub available: bool,
    pub uploading: bool,
    pub width: u8,
    pub height: u8,
    pub max_slots: u8,
    pub slot_count: u8,
    pub chunk_max: u8,
    pub total_frames: u16,
    pub slot_mask: u32,
    pub body_length: u32,
    pub crc32c: u32,
    pub generation: u32,
    pub body_max: u32,
}

#[derive(Debug, Clone)]
pub struct MediaReadChunk {
    pub schema: u8,
    pub offset: u32,
    pub count: u8,
    pub data: Vec<u8>,
}

/// 0x70 RESOURCE_INFO (kind=1 SGPK) 请求：1 B
pub fn build_media_info_payload() -> [u8; 1] {
    [RESOURCE_KIND_SGPK]
}

/// 0x70 RESOURCE_INFO (kind=1 SGPK) 响应：32 B
pub fn parse_media_info_response(data: &[u8]) -> Result<MediaResourceInfo, ProtocolError> {
    if data.len() < 32 {
        return Err(ProtocolError::InvalidResponse(format!(
            "SGPK RESOURCE_INFO 响应长度不足: {} B (期望 32 B)",
            data.len()
        )));
    }
    let rd_u32 = |off: usize| -> u32 {
        u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
    };
    Ok(MediaResourceInfo {
        schema: data[0],
        available: data[1] != 0,
        uploading: data[2] != 0,
        width: data[3],
        height: data[4],
        max_slots: data[5],
        slot_count: data[6],
        chunk_max: data[7],
        total_frames: u16::from_le_bytes([data[8], data[9]]),
        slot_mask: rd_u32(12),
        body_length: rd_u32(16),
        crc32c: rd_u32(20),
        generation: rd_u32(24),
        body_max: rd_u32(28),
    })
}

/// 0x75 RESOURCE_READ (kind=1 SGPK) 请求：6 B = [kind=1, offset:u32, count:u8]
pub fn build_media_read_payload(offset: u32, count: u8) -> [u8; 6] {
    let mut buf = [0u8; 6];
    buf[0] = RESOURCE_KIND_SGPK;
    buf[1..5].copy_from_slice(&offset.to_le_bytes());
    buf[5] = count.clamp(1, RESOURCE_MAX_CHUNK_BYTES as u8);
    buf
}

/// 0x75 RESOURCE_READ (kind=1 SGPK) 响应：[schema:u8, offset:u32, count:u8, data[count]]
pub fn parse_media_read_response(data: &[u8]) -> Result<MediaReadChunk, ProtocolError> {
    if data.len() < 6 {
        return Err(ProtocolError::InvalidResponse(format!(
            "SGPK RESOURCE_READ 响应过短: {} B",
            data.len()
        )));
    }
    let schema = data[0];
    let offset = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
    let count = data[5] as usize;
    if data.len() < 6 + count {
        return Err(ProtocolError::InvalidResponse(format!(
            "SGPK RESOURCE_READ 数据截断: 声明 {count} B，实际 {} B",
            data.len() - 6
        )));
    }
    Ok(MediaReadChunk {
        schema,
        offset,
        count: count as u8,
        data: data[6..6 + count].to_vec(),
    })
}

/// 0x5E GET_FONT_CHARSET 单页响应
#[derive(Debug, Clone)]
pub struct FontCharsetPage {
    pub font_id: u8,
    pub font_height: u8,
    /// bit 0: has_full_ascii (0x20..=0x7E); bit 1: codepoints 仅列出非 ASCII (>= 0x80)
    pub flags: u8,
    pub total_count: u16,
    pub next_index: u16,
    pub codepoints: Vec<u16>,
}

/// 0x5E GET_FONT_CHARSET 请求（3 B）：[font_id:u8, start_index:u16 LE]
pub fn build_get_font_charset_payload(font_id: u8, start_index: u16) -> [u8; 3] {
    let idx = start_index.to_le_bytes();
    [font_id, idx[0], idx[1]]
}

/// 0x5E GET_FONT_CHARSET 响应（8 + 2*returned_count B）
pub fn parse_font_charset_response(data: &[u8]) -> Result<FontCharsetPage, ProtocolError> {
    if data.len() < 8 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_FONT_CHARSET 响应过短: {} B",
            data.len()
        )));
    }
    let font_id = data[0];
    let font_height = data[1];
    let flags = data[2];
    let returned = data[3] as usize;
    let total_count = u16::from_le_bytes([data[4], data[5]]);
    let next_index = u16::from_le_bytes([data[6], data[7]]);
    if data.len() < 8 + returned * 2 {
        return Err(ProtocolError::InvalidResponse(format!(
            "GET_FONT_CHARSET 码点截断: 声明 {returned} 项，实际 {} B",
            data.len() - 8
        )));
    }
    let mut codepoints = Vec::with_capacity(returned);
    for i in 0..returned {
        let off = 8 + i * 2;
        codepoints.push(u16::from_le_bytes([data[off], data[off + 1]]));
    }
    Ok(FontCharsetPage {
        font_id,
        font_height,
        flags,
        total_count,
        next_index,
        codepoints,
    })
}

/// 0x50 GET_CLOCK_STYLE（9 B -> card_enabled）
pub fn parse_clock_style_card_enabled(data: &[u8]) -> Option<bool> {
    if data.len() < 3 {
        return None;
    }
    Some(data[2] != 0)
}

/// 0x64 CANVAS_BEGIN（24 B，带 flags：bit0=PERSIST_FLASH, bit1=COMPOSITE_LOCAL）
#[allow(clippy::too_many_arguments)]
pub fn build_canvas_begin_payload_with_flags(
    target: u8,
    format: u8,
    flags: u8,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    ttl_sec: u16,
    total_bytes: u16,
    crc32c_val: u32,
    bind_id: u32,
) -> [u8; 24] {
    let mut out = [0u8; 24];
    out[0] = target;
    out[1] = format;
    out[2] = flags;
    out[3] = 0;
    out[4..6].copy_from_slice(&x.to_le_bytes());
    out[6..8].copy_from_slice(&y.to_le_bytes());
    out[8..10].copy_from_slice(&w.to_le_bytes());
    out[10..12].copy_from_slice(&h.to_le_bytes());
    out[12..14].copy_from_slice(&ttl_sec.to_le_bytes());
    out[14..16].copy_from_slice(&total_bytes.to_le_bytes());
    out[16..20].copy_from_slice(&crc32c_val.to_le_bytes());
    out[20..24].copy_from_slice(&bind_id.to_le_bytes());
    out
}

/// 0x64 CANVAS_BEGIN（24 B，flags=0）
#[allow(clippy::too_many_arguments)]
pub fn build_canvas_begin_payload(
    target: u8,
    format: u8,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    ttl_sec: u16,
    total_bytes: u16,
    crc32c_val: u32,
    bind_id: u32,
) -> [u8; 24] {
    build_canvas_begin_payload_with_flags(
        target,
        format,
        0,
        x,
        y,
        w,
        h,
        ttl_sec,
        total_bytes,
        crc32c_val,
        bind_id,
    )
}

/// 0x65 CANVAS_WRITE（4 + N B）
pub fn build_canvas_write_payload(target: u8, flags: u8, offset: u16, chunk: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + chunk.len());
    out.push(target);
    out.push(flags);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(chunk);
    out
}

/// 0x67 CANVAS_CLEAR（1 B）
pub fn build_canvas_clear_payload(target: u8) -> [u8; 1] {
    [target]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_to_bytes(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|h| u8::from_str_radix(h, 16).unwrap())
            .collect()
    }

    #[test]
    fn hello_seq1_matches_golden_vector() {
        let wire = encode_wire_frame(cmd::HELLO, 1, &build_hello_payload(0x1234_5678)).unwrap();
        let expected =
            hex_to_bytes("07 55 46 57 31 01 01 02 04 09 78 56 34 12 82 53 B1 EA 00");
        assert_eq!(wire, expected);
    }

    #[test]
    fn get_caps_seq2_matches_golden_vector() {
        let wire = encode_wire_frame(cmd::GET_CAPS, 2, &[]).unwrap();
        let expected = hex_to_bytes("07 55 46 57 31 20 02 01 01 05 B2 F3 B6 69 00");
        assert_eq!(wire, expected);
    }

    #[test]
    fn decode_playlist_ok_response_golden_vector() {
        let frame = hex_to_bytes("07 55 46 57 31 C4 03 02 01 01 05 89 D7 67 B9");
        let resp = decode_response_frame(&frame).unwrap();
        assert_eq!(resp.cmd, 0xC4);
        assert_eq!(resp.request_cmd, 0x44);
        assert_eq!(resp.seq, 3);
        assert_eq!(resp.status, 0);
        assert!(resp.data.is_empty());
    }

    #[test]
    fn set_time_payload_matches_firmware_layout() {
        use chrono::TimeZone;
        // 2026-12-02 02:10:32（周三，weekday=3）
        let dt = Local.with_ymd_and_hms(2026, 12, 2, 2, 10, 32).unwrap();
        assert_eq!(build_set_time_payload(dt), [26, 12, 2, 3, 2, 10, 32, 0]);
        // 2026-12-06 23:59:58（周日，weekday=7）
        let sun = Local.with_ymd_and_hms(2026, 12, 6, 23, 59, 58).unwrap();
        assert_eq!(build_set_time_payload(sun), [26, 12, 6, 7, 23, 59, 58, 0]);
    }

    #[test]
    fn status_set_v2_fallback_seq9_matches_golden_vector() {
        let payload = build_status_set_v2_payload(&StatusSetV2Params {
            source_epoch: 1,
            status_instance_id: 1,
            agent_instance_id: 1,
            elapsed_sec: 0,
            lease_ms: 60000,
            state_id: 1,
            confidence: 100,
            face_repeat: 0,
            action_ids: vec![0],
            source_label: None,
            source_dot_rgb565: None,
            chip_style: None,
            status_bar: None,
            status_text: None,
            custom_title: None,
            custom_chips: None,
        });
        let wire = encode_wire_frame(cmd::STATUS_SET, 9, &payload).unwrap();
        let expected = hex_to_bytes(
            "07 55 46 57 31 60 09 02 1A 02 01 01 01 02 01 01 01 02 01 01 01 01 01 01 01 05 60 EA 01 64 02 01 01 01 01 05 29 6F 43 29 00",
        );
        assert_eq!(wire, expected);
    }

    #[test]
    fn status_set_v2_tlv_seq10_matches_golden_vector() {
        let payload = build_status_set_v2_payload(&StatusSetV2Params {
            source_epoch: 1,
            status_instance_id: 2,
            agent_instance_id: 1,
            elapsed_sec: 0,
            lease_ms: 60000,
            state_id: 1,
            confidence: 100,
            face_repeat: 0,
            action_ids: vec![0],
            source_label: Some("DeepSeek DSH".to_string()),
            source_dot_rgb565: Some(0x05DF),
            chip_style: Some((0x2124, 0xFFFF)),
            status_bar: Some((0x45BF, 0, 0)),
            status_text: Some((0xFFFF, 0x867F)),
            custom_title: None,
            custom_chips: None,
        });
        let wire = encode_wire_frame(cmd::STATUS_SET, 10, &payload).unwrap();
        let expected = hex_to_bytes(
            "07 55 46 57 31 60 0A 02 3E 02 01 01 01 02 02 01 01 02 01 01 01 01 01 01 01 05 60 EA 01 64 02 01 01 01 01 1D 01 0C 44 65 65 70 53 65 65 6B 20 44 53 48 02 02 DF 05 03 04 24 21 FF FF 04 04 BF 45 01 0B 05 04 FF FF 7F 86 E5 1A 96 DD 00",
        );
        assert_eq!(wire, expected);
    }

    #[test]
    fn set_device_settings_payload_sets_font_crc_only_for_custom_skin() {
        let mut dev = DeviceSettingsData {
            minute_face_enabled: true,
            minute_trigger_second: 0,
            color_rgb565: 0xFFFF,
            skin: 1,
            animation: 2,
            saved_orientation: 0,
            duration_seconds: 5,
        };
        let builtin = build_set_device_settings_payload(&dev, 0xAABB_CCDD);
        assert_eq!(builtin[5], 1);
        assert_eq!(&builtin[9..13], &[0, 0, 0, 0]);

        dev.skin = 2;
        let custom = build_set_device_settings_payload(&dev, 0xAABB_CCDD);
        assert_eq!(custom[5], 2);
        assert_eq!(&custom[9..13], &0xAABB_CCDDu32.to_le_bytes());
    }

    #[test]
    fn canvas_golden_vectors_seq11_to_seq13_match_spec() {
        let begin_payload = build_canvas_begin_payload(0, 1, 10, 10, 4, 2, 30, 12, 0x14B9_195C, 0);
        let wire11 = encode_wire_frame(cmd::CANVAS_BEGIN, 11, &begin_payload).unwrap();
        assert_eq!(
            wire11,
            hex_to_bytes("07 55 46 57 31 64 0B 02 18 01 02 01 01 02 0A 02 0A 02 04 02 02 02 1E 02 0C 05 5C 19 B9 14 01 01 01 05 0E 78 67 7E 00")
        );

        let body: [u8; 12] = [
            0x02, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x82, 0x01,
        ];
        let write_payload = build_canvas_write_payload(0, 0x01, 0, &body);
        let wire12 = encode_wire_frame(cmd::CANVAS_WRITE, 12, &write_payload).unwrap();
        assert_eq!(
            wire12,
            hex_to_bytes("07 55 46 57 31 65 0C 02 10 01 02 01 01 02 02 01 01 05 FF FF FF FF 01 07 82 01 C6 26 C3 6F 00")
        );

        let clear_payload = build_canvas_clear_payload(0xFF);
        let wire13 = encode_wire_frame(cmd::CANVAS_CLEAR, 13, &clear_payload).unwrap();
        assert_eq!(
            wire13,
            hex_to_bytes("07 55 46 57 31 67 0D 02 01 06 FF 20 84 5A EC 00")
        );

        let begin_flash =
            build_canvas_begin_payload_with_flags(0, 1, 0x03, 0, 0, 4, 2, 0, 12, 0x14B9_195C, 0);
        let wire14 = encode_wire_frame(cmd::CANVAS_BEGIN, 14, &begin_flash).unwrap();
        assert_eq!(
            wire14,
            hex_to_bytes("07 55 46 57 31 64 0E 02 18 01 03 01 03 01 01 01 01 02 04 02 02 01 01 02 0C 05 5C 19 B9 14 01 01 01 05 7B C7 43 3F 00")
        );

        let clear_flash = build_canvas_clear_payload(0x02);
        let wire15 = encode_wire_frame(cmd::CANVAS_CLEAR, 15, &clear_flash).unwrap();
        assert_eq!(
            wire15,
            hex_to_bytes("07 55 46 57 31 67 0F 02 01 06 02 DE 78 3E D0 00")
        );
    }

    #[test]
    fn parse_caps_supports_legacy_40b_and_extended_48b() {
        let mut legacy = vec![0u8; 40];
        legacy[0] = 1; // version
        legacy[1] = 2; // profile = PROC
        legacy[2..4].copy_from_slice(&428u16.to_le_bytes());
        legacy[4..6].copy_from_slice(&142u16.to_le_bytes());
        legacy[18..22].copy_from_slice(&0x0000_FFFFu32.to_le_bytes());
        let c40 = parse_caps_response(&legacy).unwrap();
        assert_eq!(c40.profile, 2);
        assert_eq!(c40.features, 0x0000_FFFF);
        assert_eq!(c40.bottom_canvas_max_bytes, 0);
        assert_eq!(c40.features & FEATURE_BOTTOM_CANVAS, 0);

        let mut ext = legacy.clone();
        ext.resize(48, 0);
        ext[18..22].copy_from_slice(&0x0003_FFFFu32.to_le_bytes());
        ext[44..46].copy_from_slice(&6144u16.to_le_bytes());
        ext[46] = 0x03;
        let c48 = parse_caps_response(&ext).unwrap();
        assert_ne!(c48.features & FEATURE_OFFLINE_DIM, 0);
        assert_ne!(c48.features & FEATURE_BOTTOM_CANVAS, 0);
        assert_eq!(c48.bottom_canvas_max_bytes, 6144);
        assert_eq!(c48.bottom_canvas_formats, 0x03);
    }
}
