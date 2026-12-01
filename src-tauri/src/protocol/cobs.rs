//! COBS (Consistent Overhead Byte Stuffing) 编解码（不含尾随 0x00 定界符）

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CobsError {
    #[error("COBS 数据中包含非法 0x00 字节")]
    UnexpectedZero,
    #[error("COBS 块长度越界")]
    Truncated,
}

pub fn encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + input.len() / 254 + 2);
    let mut code_idx = 0usize;
    out.push(0);
    let mut code: u8 = 1;

    for &byte in input {
        if byte == 0 {
            out[code_idx] = code;
            code_idx = out.len();
            out.push(0);
            code = 1;
        } else {
            out.push(byte);
            code += 1;
            if code == 0xFF {
                out[code_idx] = code;
                code_idx = out.len();
                out.push(0);
                code = 1;
            }
        }
    }
    out[code_idx] = code;
    out
}

pub fn decode(input: &[u8]) -> Result<Vec<u8>, CobsError> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(input.len());
    let mut idx = 0usize;
    while idx < input.len() {
        let code = input[idx] as usize;
        if code == 0 {
            return Err(CobsError::UnexpectedZero);
        }
        idx += 1;
        let copy_len = code - 1;
        if idx + copy_len > input.len() {
            return Err(CobsError::Truncated);
        }
        for &b in &input[idx..idx + copy_len] {
            if b == 0 {
                return Err(CobsError::UnexpectedZero);
            }
            out.push(b);
        }
        idx += copy_len;
        if code < 0xFF && idx < input.len() {
            out.push(0);
        }
    }
    Ok(out)
}
