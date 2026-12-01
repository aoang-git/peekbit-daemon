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
    pub const BUZZER_PLAY: u8 = 0x57;
    pub const STATUS_CLEAR: u8 = 0x61;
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
    pub lease_min_ms: u16,
    pub lease_max_ms: u16,
    pub lease_default_ms: u16,
    pub renew_default_ms: u16,
    pub status_mask: u16,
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
        lease_min_ms: rd_u16(30, 3000),
        lease_max_ms: rd_u16(32, 30000),
        lease_default_ms: rd_u16(34, 10000),
        renew_default_ms: rd_u16(36, 4000),
        status_mask: rd_u16(38, 0),
    })
}

pub fn build_set_time_payload(now: DateTime<Local>) -> [u8; 8] {
    let year = now.year().saturating_sub(2000).clamp(0, 99) as u8;
    let weekday = now.weekday().number_from_monday() as u8; // 1=Mon .. 7=Sun
    [
        year,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
        weekday,
        0,
    ]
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
}
