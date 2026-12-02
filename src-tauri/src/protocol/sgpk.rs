//! SGPK v3 自定义图片 / GIF 媒体包解码（严格对齐 peekbit-studio/packages/peekbit-protocol/src/sgpk.ts）

pub const SGPK_SCHEMA: u8 = 3;
pub const SGPK_WIDTH: usize = 125;
pub const SGPK_HEIGHT: usize = 91;
pub const SGPK_ROW_BYTES: usize = 63; // ceil(125 / 2)
pub const SGPK_FRAME_RAW_BYTES: usize = SGPK_ROW_BYTES * SGPK_HEIGHT; // 5,733 B
pub const SGPK_PALETTE_COLORS: usize = 16;
pub const SGPK_PALETTE_BYTES: usize = 32;
pub const SGPK_MAX_SLOTS: usize = 32;
pub const SGPK_ENC_RAW: u8 = 0;
pub const SGPK_ENC_ROW_RLE: u8 = 1;
pub const SGPK_RLE_HEADER_BYTES: usize = SGPK_HEIGHT * 2; // 182 B

#[derive(Debug, Clone)]
pub struct SgpkDecodedSlot {
    pub slot_index: u8,
    pub fps: u8,
    pub frame_count: u8,
    pub palette_rgb565: [u16; SGPK_PALETTE_COLORS],
    /// 每帧均为 5,733 B 紧凑 4bpp（每字节高 4 位为左像素，低 4 位为右像素）
    pub frames_raw_4bpp: Vec<Vec<u8>>,
    pub encoded_bytes: usize,
}

/// 将 ROW_RLE_4BPP 单帧解码并重新打包为 5,733 B 紧凑 4bpp
pub fn decode_row_rle_to_raw_4bpp(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < SGPK_RLE_HEADER_BYTES + SGPK_HEIGHT {
        return Err(format!("ROW_RLE_4BPP 帧长度过短: {} B", data.len()));
    }
    let rle_len = data.len() - SGPK_RLE_HEADER_BYTES;
    let mut out = vec![0u8; SGPK_FRAME_RAW_BYTES];

    for y in 0..SGPK_HEIGHT {
        let off0 = u16::from_le_bytes([data[y * 2], data[y * 2 + 1]]) as usize;
        let off1 = if y + 1 < SGPK_HEIGHT {
            u16::from_le_bytes([data[(y + 1) * 2], data[(y + 1) * 2 + 1]]) as usize
        } else {
            rle_len
        };
        if off0 > off1 || off1 > rle_len {
            return Err(format!(
                "ROW_RLE_4BPP 第 {y} 行偏移非法: {off0}..{off1} (rle_len={rle_len})"
            ));
        }

        let mut x = 0usize;
        let row_dst = y * SGPK_ROW_BYTES;
        for p in off0..off1 {
            let cmd = data[SGPK_RLE_HEADER_BYTES + p];
            let color = (cmd >> 4) & 0x0F;
            let run = ((cmd & 0x0F) as usize) + 1;
            for _ in 0..run {
                if x >= SGPK_WIDTH {
                    break;
                }
                let dst_idx = row_dst + (x >> 1);
                if (x & 1) == 0 {
                    out[dst_idx] = (color << 4) | (out[dst_idx] & 0x0F);
                } else {
                    out[dst_idx] = (out[dst_idx] & 0xF0) | color;
                }
                x += 1;
            }
        }
        if x != SGPK_WIDTH {
            return Err(format!(
                "ROW_RLE_4BPP 第 {y} 行像素数异常: {x} (期望 {SGPK_WIDTH})"
            ));
        }
    }
    Ok(out)
}

/// 解码完整 SGPK v3 正文
pub fn decode_sgpk_v3(body: &[u8]) -> Result<Vec<SgpkDecodedSlot>, String> {
    if body.len() < 4 {
        return Err("SGPK v3 正文过短".to_string());
    }
    let slot_count = body[0] as usize;
    if slot_count < 1 || slot_count > SGPK_MAX_SLOTS {
        return Err(format!("SGPK v3 槽数量非法: {slot_count}"));
    }
    let dir_end = 4 + slot_count * 12;
    if body.len() < dir_end {
        return Err(format!(
            "SGPK v3 目录表截断: {} B < {} B",
            body.len(),
            dir_end
        ));
    }

    let mut slots = Vec::with_capacity(slot_count);
    for i in 0..slot_count {
        let base = 4 + i * 12;
        let slot_index = body[base];
        let frame_count = body[base + 1];
        let fps = body[base + 2];
        let pal_off = u32::from_le_bytes([
            body[base + 4],
            body[base + 5],
            body[base + 6],
            body[base + 7],
        ]) as usize;
        let ft_off = u32::from_le_bytes([
            body[base + 8],
            body[base + 9],
            body[base + 10],
            body[base + 11],
        ]) as usize;

        if slot_index as usize >= SGPK_MAX_SLOTS {
            return Err(format!("SGPK v3 槽位号越界: {slot_index}"));
        }
        if pal_off + SGPK_PALETTE_BYTES > body.len() {
            return Err(format!("SGPK v3 槽 #{slot_index} 调色板越界"));
        }
        let ft_end = ft_off + (frame_count as usize) * 8;
        if ft_end > body.len() {
            return Err(format!("SGPK v3 槽 #{slot_index} 帧表越界"));
        }

        let mut palette_rgb565 = [0u16; SGPK_PALETTE_COLORS];
        for (c, item) in palette_rgb565.iter_mut().enumerate() {
            let off = pal_off + c * 2;
            *item = u16::from_le_bytes([body[off], body[off + 1]]);
        }

        let mut frames_raw_4bpp = Vec::with_capacity(frame_count as usize);
        let mut encoded_bytes = SGPK_PALETTE_BYTES + (frame_count as usize) * 8;
        for f in 0..(frame_count as usize) {
            let fd = ft_off + f * 8;
            let data_off = u32::from_le_bytes([
                body[fd],
                body[fd + 1],
                body[fd + 2],
                body[fd + 3],
            ]) as usize;
            let data_size = u16::from_le_bytes([body[fd + 4], body[fd + 5]]) as usize;
            let enc = body[fd + 6];
            if data_off + data_size > body.len() {
                return Err(format!("SGPK v3 槽 #{slot_index} 第 {f} 帧数据越界"));
            }
            let slice = &body[data_off..data_off + data_size];
            encoded_bytes += data_size;
            let raw_4bpp = match enc {
                SGPK_ENC_ROW_RLE => decode_row_rle_to_raw_4bpp(slice)?,
                SGPK_ENC_RAW => {
                    if slice.len() != SGPK_FRAME_RAW_BYTES {
                        return Err(format!(
                            "RAW_4BPP 帧长度异常: {} B (期望 {SGPK_FRAME_RAW_BYTES} B)",
                            slice.len()
                        ));
                    }
                    slice.to_vec()
                }
                other => return Err(format!("不支持的 SGPK 帧编码类型: {other}")),
            };
            frames_raw_4bpp.push(raw_4bpp);
        }

        slots.push(SgpkDecodedSlot {
            slot_index,
            fps,
            frame_count,
            palette_rgb565,
            frames_raw_4bpp,
            encoded_bytes,
        });
    }

    Ok(slots)
}

/// 轻量标准 Base64 编码（零额外依赖）
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() {
            input[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < input.len() {
            input[i + 2] as u32
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        i += 3;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn decode_sgpk_v3_row_rle_and_raw() {
        // 构造单槽单帧 ROW_RLE（每行 125 个像素全为颜色 3：7 次 16 像素 + 1 次 13 像素）
        let mut rle_stream: Vec<u8> = Vec::new();
        let mut row_offsets = [0u16; SGPK_HEIGHT];
        for y in 0..SGPK_HEIGHT {
            row_offsets[y] = rle_stream.len() as u16;
            for _ in 0..7 {
                rle_stream.push((3 << 4) | 15); // color=3, run=16
            }
            rle_stream.push((3 << 4) | 12); // color=3, run=13 => 112+13=125
        }
        let mut rle_frame = Vec::with_capacity(SGPK_RLE_HEADER_BYTES + rle_stream.len());
        for off in row_offsets {
            rle_frame.extend_from_slice(&off.to_le_bytes());
        }
        rle_frame.extend_from_slice(&rle_stream);

        let pal_off = 4 + 12;
        let ft_off = pal_off + SGPK_PALETTE_BYTES;
        let data_off = ft_off + 8;

        let mut body = vec![0u8; data_off + rle_frame.len()];
        body[0] = 1; // slot_count
        body[4] = 2; // slot_index = 2 (#03)
        body[5] = 1; // frame_count = 1
        body[6] = 0; // fps = 0
        body[8..12].copy_from_slice(&(pal_off as u32).to_le_bytes());
        body[12..16].copy_from_slice(&(ft_off as u32).to_le_bytes());
        body[pal_off + 6..pal_off + 8].copy_from_slice(&0xF800u16.to_le_bytes()); // color 3 = red
        body[ft_off..ft_off + 4].copy_from_slice(&(data_off as u32).to_le_bytes());
        body[ft_off + 4..ft_off + 6].copy_from_slice(&(rle_frame.len() as u16).to_le_bytes());
        body[ft_off + 6] = SGPK_ENC_ROW_RLE;
        body[data_off..].copy_from_slice(&rle_frame);

        let decoded = decode_sgpk_v3(&body).expect("sgpk decode ok");
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].slot_index, 2);
        assert_eq!(decoded[0].palette_rgb565[3], 0xF800);
        assert_eq!(decoded[0].frames_raw_4bpp.len(), 1);
        assert_eq!(decoded[0].frames_raw_4bpp[0].len(), SGPK_FRAME_RAW_BYTES);
        // 第 0 字节为 (3<<4)|3 = 0x33，第 62 字节（第 125 像素，高 4 位有效）为 0x30
        assert_eq!(decoded[0].frames_raw_4bpp[0][0], 0x33);
        assert_eq!(decoded[0].frames_raw_4bpp[0][62], 0x30);
    }
}
