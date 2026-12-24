//! 底栏 428×42 RAM 压缩像素画布编码器（8bpp 变长调色板 PackBits Row-RLE + 4bpp Row-RLE）

use std::collections::HashMap;

use super::crc32c::crc32c;

pub const BOTTOM_CANVAS_W: u16 = 428;
pub const BOTTOM_CANVAS_H: u16 = 42;
pub const BOTTOM_CANVAS_DEFAULT_MAX_BYTES: usize = 6144;
pub const BOTTOM_CANVAS_WRITE_CHUNK_MAX: usize = 248;

pub const TARGET_HOME: u8 = 0;
pub const TARGET_AGENT: u8 = 1;
pub const TARGET_FLASH: u8 = 2;
pub const TARGET_ALL: u8 = 0xFF;

pub const FLAG_PERSIST_FLASH: u8 = 0x01;
pub const FLAG_COMPOSITE_LOCAL: u8 = 0x02;

pub const FMT_4BPP_RLE: u8 = 0;
pub const FMT_8BPP_PACKBITS: u8 = 1;
pub const WRITE_FLAG_FINAL: u8 = 0x01;

#[derive(Debug, Clone)]
pub struct EncodedBottomCanvas {
    pub format: u8,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub body: Vec<u8>,
    pub crc32c: u32,
}

#[inline]
fn rgba_to_rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) & 0xF8) << 8) | (((g as u16) & 0xFC) << 3) | ((b as u16) >> 3)
}

#[inline]
fn quantize_rgb565(c: u16, sr: u8, sg: u8, sb: u8) -> u16 {
    let r = (((c >> 11) & 0x1F) >> sr) << sr;
    let g = (((c >> 5) & 0x3F) >> sg) << sg;
    let b = ((c & 0x1F) >> sb) << sb;
    (r << 11) | (g << 5) | b
}

fn build_palette(pixels: &[u16], max_colors: usize) -> Option<(Vec<u16>, Vec<u8>)> {
    let mut palette = Vec::with_capacity(max_colors.min(256));
    palette.push(0x0000u16);
    let mut map: HashMap<u16, u8> = HashMap::with_capacity(max_colors.min(256));
    map.insert(0x0000u16, 0);
    let mut indices = Vec::with_capacity(pixels.len());

    for &c in pixels {
        let idx = if let Some(&existing) = map.get(&c) {
            existing
        } else {
            if palette.len() >= max_colors {
                return None;
            }
            let next = palette.len() as u8;
            palette.push(c);
            map.insert(c, next);
            next
        };
        indices.push(idx);
    }
    Some((palette, indices))
}

fn encode_packbits_row(row: &[u8], out: &mut Vec<u8>) {
    let w = row.len();
    let mut i = 0;
    while i < w {
        let mut run = 1;
        while i + run < w && run < 129 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 2 {
            out.push((128 + (run - 2)) as u8);
            out.push(row[i]);
            i += run;
        } else {
            let start = i;
            let mut lit = 1;
            i += 1;
            while i < w && lit < 128 {
                if i + 1 < w && row[i] == row[i + 1] {
                    break;
                }
                lit += 1;
                i += 1;
            }
            out.push((lit - 1) as u8);
            out.extend_from_slice(&row[start..start + lit]);
        }
    }
}

fn encode_4bpp_rle_row(row: &[u8], out: &mut Vec<u8>) {
    let w = row.len();
    let mut i = 0;
    while i < w {
        let idx = row[i] & 0x0F;
        let mut run = 1;
        while i + run < w && run < 16 && (row[i + run] & 0x0F) == idx {
            run += 1;
        }
        out.push((idx << 4) | ((run - 1) as u8));
        i += run;
    }
}

fn pack_body(format: u8, w: usize, h: usize, palette: &[u16], indices: &[u8]) -> Vec<u8> {
    let mut row_offsets = Vec::with_capacity(h);
    let mut row_data = Vec::with_capacity(w * h / 2);

    for r in 0..h {
        let row = &indices[r * w..(r + 1) * w];
        if row.iter().all(|&b| b == 0) {
            row_offsets.push(0xFFFFu16);
            continue;
        }
        if row_data.len() >= 0xFFFF {
            // 极端越界保护
            return vec![0u8; BOTTOM_CANVAS_DEFAULT_MAX_BYTES + 1];
        }
        row_offsets.push(row_data.len() as u16);
        if format == FMT_4BPP_RLE {
            encode_4bpp_rle_row(row, &mut row_data);
        } else {
            encode_packbits_row(row, &mut row_data);
        }
    }

    let mut body = Vec::with_capacity(2 + palette.len() * 2 + h * 2 + row_data.len());
    body.extend_from_slice(&(palette.len() as u16).to_le_bytes());
    for &c in palette {
        body.extend_from_slice(&c.to_le_bytes());
    }
    for &off in &row_offsets {
        body.extend_from_slice(&off.to_le_bytes());
    }
    body.extend_from_slice(&row_data);
    body
}

/// 将 RGBA 像素缓冲区编码为固件底栏像素载荷（自动裁剪非黑包围盒并自适应降色保证 <= max_bytes）
pub fn encode_rgba_to_bottom_canvas(
    rgba: &[u8],
    canvas_w: u16,
    canvas_h: u16,
    max_bytes: usize,
    prefer_4bpp: bool,
) -> EncodedBottomCanvas {
    let cw = canvas_w as usize;
    let ch = canvas_h as usize;
    let budget = max_bytes.clamp(64, BOTTOM_CANVAS_DEFAULT_MAX_BYTES);

    let mut full565 = vec![0u16; cw * ch];
    let mut min_x = cw;
    let mut min_y = ch;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any_non_black = false;

    for y in 0..ch {
        for x in 0..cw {
            let off = (y * cw + x) * 4;
            if off + 3 >= rgba.len() {
                continue;
            }
            let a = rgba[off + 3] as u16;
            let r = if a == 255 {
                rgba[off]
            } else {
                ((rgba[off] as u16 * a + 127) / 255) as u8
            };
            let g = if a == 255 {
                rgba[off + 1]
            } else {
                ((rgba[off + 1] as u16 * a + 127) / 255) as u8
            };
            let b = if a == 255 {
                rgba[off + 2]
            } else {
                ((rgba[off + 2] as u16 * a + 127) / 255) as u8
            };
            let c = rgba_to_rgb565(r, g, b);
            full565[y * cw + x] = c;
            if c != 0 {
                any_non_black = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }

    if !any_non_black {
        let body = pack_body(FMT_8BPP_PACKBITS, 1, 1, &[0x0000], &[0]);
        let crc = crc32c(&body);
        return EncodedBottomCanvas {
            format: FMT_8BPP_PACKBITS,
            x: 0,
            y: 0,
            w: 1,
            h: 1,
            body,
            crc32c: crc,
        };
    }

    let x0 = min_x;
    let y0 = min_y;
    let w = max_x - min_x + 1;
    let h = max_y - min_y + 1;
    let mut cropped = Vec::with_capacity(w * h);
    for r in 0..h {
        let row_start = (y0 + r) * cw + x0;
        cropped.extend_from_slice(&full565[row_start..row_start + w]);
    }

    let attempts: &[(u8, usize, u8, u8, u8)] = if prefer_4bpp {
        &[
            (FMT_4BPP_RLE, 16, 1, 2, 1),
            (FMT_4BPP_RLE, 16, 2, 3, 2),
            (FMT_4BPP_RLE, 16, 3, 4, 3),
            (FMT_4BPP_RLE, 16, 4, 5, 4),
        ]
    } else {
        &[
            (FMT_8BPP_PACKBITS, 256, 0, 0, 0),
            (FMT_8BPP_PACKBITS, 256, 1, 1, 1),
            (FMT_8BPP_PACKBITS, 128, 1, 2, 1),
            (FMT_8BPP_PACKBITS, 64, 2, 2, 2),
            (FMT_4BPP_RLE, 16, 2, 3, 2),
            (FMT_4BPP_RLE, 16, 3, 4, 3),
            (FMT_4BPP_RLE, 16, 4, 5, 4),
        ]
    };

    let mut qbuf = vec![0u16; w * h];
    for &(fmt, max_c, sr, sg, sb) in attempts {
        if sr == 0 && sg == 0 && sb == 0 {
            qbuf.copy_from_slice(&cropped);
        } else {
            for (dst, &src) in qbuf.iter_mut().zip(cropped.iter()) {
                *dst = quantize_rgb565(src, sr, sg, sb);
            }
        }
        let Some((palette, indices)) = build_palette(&qbuf, max_c) else {
            continue;
        };
        let body = pack_body(fmt, w, h, &palette, &indices);
        if body.len() <= budget {
            let crc = crc32c(&body);
            return EncodedBottomCanvas {
                format: fmt,
                x: x0 as u16,
                y: y0 as u16,
                w: w as u16,
                h: h as u16,
                body,
                crc32c: crc,
            };
        }
    }

    // 极端兜底：强制二值化（黑/白）走 4bpp RLE
    let bw: Vec<u8> = cropped.iter().map(|&c| if c != 0 { 1 } else { 0 }).collect();
    let body = pack_body(FMT_4BPP_RLE, w, h, &[0x0000, 0xFFFF], &bw);
    let crc = crc32c(&body);
    EncodedBottomCanvas {
        format: FMT_4BPP_RLE,
        x: x0 as u16,
        y: y0 as u16,
        w: w as u16,
        h: h as u16,
        body,
        crc32c: crc,
    }
}

/// 将压缩画布解压回 428×42 整带 RGB565 缓冲（用于前端 1:1 实机像素级所见即所得预览）
pub fn decode_bottom_canvas_to_full_rgb565(enc: &EncodedBottomCanvas) -> Vec<u16> {
    let mut full = vec![0u16; (BOTTOM_CANVAS_W as usize) * (BOTTOM_CANVAS_H as usize)];
    let data = &enc.body;
    if data.len() < 4 || enc.w == 0 || enc.h == 0 {
        return full;
    }
    let pcnt = u16::from_le_bytes([data[0], data[1]]) as usize;
    let rt_off = 2 + pcnt * 2;
    let rd_off = rt_off + (enc.h as usize) * 2;
    if pcnt == 0 || rd_off > data.len() {
        return full;
    }
    let mut pal = Vec::with_capacity(pcnt);
    for i in 0..pcnt {
        pal.push(u16::from_le_bytes([data[2 + i * 2], data[3 + i * 2]]));
    }
    let rdata = &data[rd_off..];
    for r in 0..(enc.h as usize) {
        let dy = enc.y as usize + r;
        if dy >= BOTTOM_CANVAS_H as usize {
            break;
        }
        let off = u16::from_le_bytes([data[rt_off + r * 2], data[rt_off + r * 2 + 1]]);
        if off == 0xFFFF || (off as usize) >= rdata.len() {
            continue;
        }
        let mut pos = off as usize;
        let mut px = 0usize;
        while px < enc.w as usize && pos < rdata.len() {
            if enc.format == FMT_4BPP_RLE {
                let cmd = rdata[pos];
                pos += 1;
                let idx = ((cmd >> 4) & 0x0F) as usize;
                let run = ((cmd & 0x0F) + 1) as usize;
                let col = *pal.get(idx).unwrap_or(&0);
                for _ in 0..run {
                    let dx = enc.x as usize + px;
                    if px < enc.w as usize && dx < BOTTOM_CANVAS_W as usize {
                        full[dy * BOTTOM_CANVAS_W as usize + dx] = col;
                    }
                    px += 1;
                }
            } else {
                let ctrl = rdata[pos];
                pos += 1;
                if ctrl < 128 {
                    let run = (ctrl as usize) + 1;
                    for _ in 0..run {
                        if pos >= rdata.len() {
                            break;
                        }
                        let idx = rdata[pos] as usize;
                        pos += 1;
                        let dx = enc.x as usize + px;
                        if px < enc.w as usize && dx < BOTTOM_CANVAS_W as usize {
                            full[dy * BOTTOM_CANVAS_W as usize + dx] = *pal.get(idx).unwrap_or(&0);
                        }
                        px += 1;
                    }
                } else {
                    if pos >= rdata.len() {
                        break;
                    }
                    let run = (ctrl as usize - 128) + 2;
                    let idx = rdata[pos] as usize;
                    pos += 1;
                    let col = *pal.get(idx).unwrap_or(&0);
                    for _ in 0..run {
                        let dx = enc.x as usize + px;
                        if px < enc.w as usize && dx < BOTTOM_CANVAS_W as usize {
                            full[dy * BOTTOM_CANVAS_W as usize + dx] = col;
                        }
                        px += 1;
                    }
                }
            }
        }
    }
    full
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_for_test(enc: &EncodedBottomCanvas) -> Vec<u16> {
        let data = &enc.body;
        let pcnt = u16::from_le_bytes([data[0], data[1]]) as usize;
        let mut pal = Vec::with_capacity(pcnt);
        for i in 0..pcnt {
            pal.push(u16::from_le_bytes([data[2 + i * 2], data[3 + i * 2]]));
        }
        let rt_off = 2 + pcnt * 2;
        let rd_off = rt_off + (enc.h as usize) * 2;
        let rdata = &data[rd_off..];
        let mut out = vec![0u16; (enc.w as usize) * (enc.h as usize)];
        for r in 0..(enc.h as usize) {
            let off = u16::from_le_bytes([data[rt_off + r * 2], data[rt_off + r * 2 + 1]]);
            if off == 0xFFFF {
                continue;
            }
            let mut pos = off as usize;
            let mut px = 0usize;
            while px < enc.w as usize {
                if enc.format == FMT_4BPP_RLE {
                    let cmd = rdata[pos];
                    pos += 1;
                    let idx = ((cmd >> 4) & 0x0F) as usize;
                    let run = ((cmd & 0x0F) + 1) as usize;
                    for _ in 0..run {
                        out[r * (enc.w as usize) + px] = pal[idx];
                        px += 1;
                    }
                } else {
                    let ctrl = rdata[pos];
                    pos += 1;
                    if ctrl < 128 {
                        let run = (ctrl as usize) + 1;
                        for _ in 0..run {
                            let idx = rdata[pos] as usize;
                            pos += 1;
                            out[r * (enc.w as usize) + px] = pal[idx];
                            px += 1;
                        }
                    } else {
                        let run = (ctrl as usize - 128) + 2;
                        let idx = rdata[pos] as usize;
                        pos += 1;
                        for _ in 0..run {
                            out[r * (enc.w as usize) + px] = pal[idx];
                            px += 1;
                        }
                    }
                }
            }
            assert_eq!(px, enc.w as usize);
        }
        out
    }

    #[test]
    fn roundtrip_8bpp_and_4bpp_crop_and_pixels_match() {
        let mut rgba = vec![0u8; (BOTTOM_CANVAS_W as usize) * (BOTTOM_CANVAS_H as usize) * 4];
        for y in 10..30 {
            for x in 15..95 {
                let off = (y * BOTTOM_CANVAS_W as usize + x) * 4;
                rgba[off] = if (x + y) % 3 == 0 { 255 } else { 32 };
                rgba[off + 1] = 160;
                rgba[off + 2] = 240;
                rgba[off + 3] = 255;
            }
        }
        let enc8 = encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, 6144, false);
        assert_eq!(enc8.format, FMT_8BPP_PACKBITS);
        assert_eq!((enc8.x, enc8.y, enc8.w, enc8.h), (15, 10, 80, 20));
        assert!(enc8.body.len() <= 6144);
        let dec8 = decode_for_test(&enc8);
        for r in 0..20 {
            for c in 0..80 {
                let off = ((10 + r) * BOTTOM_CANVAS_W as usize + (15 + c)) * 4;
                let expect = rgba_to_rgb565(rgba[off], rgba[off + 1], rgba[off + 2]);
                assert_eq!(dec8[r * 80 + c], expect);
            }
        }

        let enc4 = encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, 6144, true);
        assert_eq!(enc4.format, FMT_4BPP_RLE);
        assert!(enc4.body.len() <= 6144);
        let _ = decode_for_test(&enc4);
    }
}
