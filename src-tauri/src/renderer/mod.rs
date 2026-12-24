//! 纯 Rust 428×42 底栏胶囊与 Agent 状态光栅化引擎（托盘隐藏窗口时完全可用）
//!
//! - 内嵌 Quantico-Bold.ttf 与 ZCOOLKuaiLe-Regular.ttf 保持与原厂一致的视觉风格；
//! - 自动加载操作系统字体作为 fallback，支持任意汉字、日韩文、扩展符号与 Emoji；
//! - 严格对齐 page_face_clock.c 坐标系（主页底栏居中 <=408px、Agent 状态左标题 + 右侧胶囊按卡片模式对齐 x=153/162）。

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use chrono::{Datelike, Local};
use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Stretch, Style, SwashCache, Weight,
    Wrap,
};
use serde::Serialize;

use crate::protocol::bottom_canvas::{BOTTOM_CANVAS_H, BOTTOM_CANVAS_W};

const FONT_QUANTICO_BOLD: &[u8] = include_bytes!("../../../public/fonts/Quantico-Bold.ttf");
const FONT_ZCOOL_KUAILE: &[u8] = include_bytes!("../../../public/fonts/ZCOOLKuaiLe-Regular.ttf");

const SCREEN_W: i32 = BOTTOM_CANVAS_W as i32;
const BAND_H: i32 = BOTTOM_CANVAS_H as i32;
const FOOTER_MAX_W: i32 = 408;
const FOOTER_GAP: i32 = 8;
const FOOTER_PILL_Y: i32 = 10; // y=110 on screen -> y=10 in 42px band
const FOOTER_PILL_H: i32 = 26;
const FOOTER_PILL_R: i32 = 13;

const STATUS_TITLE_LEFT: i32 = 6;
const STATUS_TITLE_MAX_W: i32 = 136;
const STATUS_BAR_X: i32 = 54;
const STATUS_BAR_Y: i32 = 33; // y=133 on screen
const STATUS_BAR_W: i32 = 40;
const STATUS_BAR_H: i32 = 4;

const STATUS_CHIPS_LEFT_NORMAL: i32 = 162;
const STATUS_CHIPS_LEFT_CARD: i32 = 153;
const STATUS_CHIPS_RIGHT_LIMIT: i32 = 414;
const STATUS_CHIPS_GAP: i32 = 8;
const STATUS_CHIP_Y: i32 = 6; // y=106 on screen
const STATUS_CHIP_H: i32 = 31;
const STATUS_CHIP_R: i32 = 15;

#[derive(Debug, Clone)]
pub struct FooterChipRenderSpec {
    pub text: String,
    pub bg_rgb: [u8; 3],
    pub fg_rgb: [u8; 3],
}

#[derive(Debug, Clone)]
pub struct AgentChipRenderSpec {
    /// 0 = 无图标, 1 = 圆点, 2 = 时钟
    pub icon_kind: u8,
    pub bg_rgb: [u8; 3],
    pub fg_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct AgentBottomRenderSpec {
    pub title: String,
    pub title_top_rgb: [u8; 3],
    pub title_bottom_rgb: [u8; 3],
    pub bar_rgb: [u8; 3],
    pub card_mode_enabled: bool,
    pub chips: Vec<AgentChipRenderSpec>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemFontItem {
    pub family: String,
    pub label: String,
    pub builtin: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FontSlot {
    Chip,
    AgentTitle,
}

struct RasterEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
    cjk_font_family: String,
    ascii_font_family: String,
    agent_title_cjk_font_family: String,
    agent_title_ascii_font_family: String,
}

static ENGINE: OnceLock<Mutex<RasterEngine>> = OnceLock::new();

fn with_engine<R>(f: impl FnOnce(&mut RasterEngine) -> R) -> R {
    let lock = ENGINE.get_or_init(|| {
        let mut font_system = FontSystem::new();
        font_system
            .db_mut()
            .load_font_data(FONT_QUANTICO_BOLD.to_vec());
        font_system
            .db_mut()
            .load_font_data(FONT_ZCOOL_KUAILE.to_vec());
        Mutex::new(RasterEngine {
            font_system,
            swash_cache: SwashCache::new(),
            cjk_font_family: "ZCOOL KuaiLe".to_string(),
            ascii_font_family: "Quantico".to_string(),
            agent_title_cjk_font_family: "ZCOOL KuaiLe".to_string(),
            agent_title_ascii_font_family: "Quantico".to_string(),
        })
    });
    let mut guard = lock.lock().unwrap();
    f(&mut guard)
}

/// 更新底栏标签/胶囊与 Agent 状态大字的字体偏好（空串表示系统默认字体）
pub fn set_font_preferences(
    cjk_family: &str,
    ascii_family: &str,
    agent_title_cjk_family: &str,
    agent_title_ascii_family: &str,
) {
    with_engine(|engine| {
        engine.cjk_font_family = cjk_family.trim().to_string();
        engine.ascii_font_family = ascii_family.trim().to_string();
        engine.agent_title_cjk_font_family = agent_title_cjk_family.trim().to_string();
        engine.agent_title_ascii_font_family = agent_title_ascii_family.trim().to_string();
    });
}

/// 枚举内置字体 + 本机已安装的全部字体族名称（已去重并排序）
pub fn list_available_fonts() -> Vec<SystemFontItem> {
    with_engine(|engine| {
        let mut out = vec![
            SystemFontItem {
                family: "ZCOOL KuaiLe".to_string(),
                label: "ZCOOL KuaiLe（内置趣味中文）".to_string(),
                builtin: true,
            },
            SystemFontItem {
                family: "Quantico".to_string(),
                label: "Quantico（内置硬核英文/数字）".to_string(),
                builtin: true,
            },
            SystemFontItem {
                family: String::new(),
                label: "系统默认字体（自动回退）".to_string(),
                builtin: true,
            },
        ];

        let mut seen: BTreeSet<String> = BTreeSet::new();
        for face in engine.font_system.db().faces() {
            for (name, _lang) in &face.families {
                let trimmed = name.trim();
                if trimmed.is_empty()
                    || trimmed.eq_ignore_ascii_case("ZCOOL KuaiLe")
                    || trimmed.eq_ignore_ascii_case("Quantico")
                {
                    continue;
                }
                seen.insert(trimmed.to_string());
            }
        }
        let mut sorted: Vec<String> = seen.into_iter().collect();
        sorted.sort_by_key(|s| s.to_lowercase());
        for family in sorted {
            out.push(SystemFontItem {
                label: family.clone(),
                family,
                builtin: false,
            });
        }
        out
    })
}

pub fn hex_to_rgb8(hex: &str) -> [u8; 3] {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(255);
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(255);
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(255);
        return [r, g, b];
    }
    [255, 255, 255]
}

pub fn rgb565_to_rgb8(v: u16) -> [u8; 3] {
    let r5 = ((v >> 11) & 0x1F) as u8;
    let g6 = ((v >> 5) & 0x3F) as u8;
    let b5 = (v & 0x1F) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g6 << 2) | (g6 >> 4),
        (b5 << 3) | (b5 >> 2),
    ]
}

#[inline]
fn blend_pixel(buf: &mut [u8], x: i32, y: i32, rgb: [u8; 3], alpha: u8) {
    if x < 0 || x >= SCREEN_W || y < 0 || y >= BAND_H || alpha == 0 {
        return;
    }
    let off = ((y * SCREEN_W + x) * 4) as usize;
    if alpha == 255 {
        buf[off] = rgb[0];
        buf[off + 1] = rgb[1];
        buf[off + 2] = rgb[2];
        buf[off + 3] = 255;
    } else {
        let a = alpha as u16;
        let inv = 255 - a;
        buf[off] = ((buf[off] as u16 * inv + rgb[0] as u16 * a + 127) / 255) as u8;
        buf[off + 1] = ((buf[off + 1] as u16 * inv + rgb[1] as u16 * a + 127) / 255) as u8;
        buf[off + 2] = ((buf[off + 2] as u16 * inv + rgb[2] as u16 * a + 127) / 255) as u8;
        buf[off + 3] = 255;
    }
}

fn fill_rect(buf: &mut [u8], x: i32, y: i32, w: i32, h: i32, rgb: [u8; 3]) {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(SCREEN_W);
    let y1 = (y + h).min(BAND_H);
    for py in y0..y1 {
        for px in x0..x1 {
            blend_pixel(buf, px, py, rgb, 255);
        }
    }
}

fn fill_pill(buf: &mut [u8], x: i32, y: i32, w: i32, h: i32, radius: i32, rgb: [u8; 3]) {
    if w <= 0 || h <= 0 {
        return;
    }
    let r = radius.min(w / 2).min(h / 2).max(0);
    let r_f = (r as f32) - 0.5;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(SCREEN_W);
    let y1 = (y + h).min(BAND_H);
    for py in y0..y1 {
        let ly = py - y;
        let dy = if ly < r {
            (r as f32 - 0.5) - ly as f32
        } else if ly >= h - r {
            ly as f32 - ((h - r) as f32 - 0.5)
        } else {
            0.0
        };
        for px in x0..x1 {
            let lx = px - x;
            let dx = if lx < r {
                (r as f32 - 0.5) - lx as f32
            } else if lx >= w - r {
                lx as f32 - ((w - r) as f32 - 0.5)
            } else {
                0.0
            };
            if dx == 0.0 || dy == 0.0 {
                blend_pixel(buf, px, py, rgb, 255);
            } else {
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (r_f + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    blend_pixel(buf, px, py, rgb, (cov * 255.0).round() as u8);
                }
            }
        }
    }
}

fn draw_clock_icon(buf: &mut [u8], cx: i32, cy: i32, rgb: [u8; 3]) {
    for py in (cy - 6)..=(cy + 6) {
        for px in (cx - 6)..=(cx + 6) {
            let dx = px - cx;
            let dy = py - cy;
            let r2 = dx * dx + dy * dy;
            if (25..=36).contains(&r2) {
                blend_pixel(buf, px, py, rgb, 255);
            }
        }
    }
    fill_rect(buf, cx, cy - 4, 1, 6, rgb);
    fill_rect(buf, cx, cy + 1, 4, 1, rgb);
}

fn is_ascii_only(text: &str) -> bool {
    text.bytes().all(|b| b < 0x80)
}

struct ResolvedFontSpec {
    family: Option<String>,
    style: Style,
    stretch: Stretch,
    weight: Weight,
}

impl ResolvedFontSpec {
    fn to_attrs(&self) -> Attrs<'_> {
        let mut attrs = Attrs::new()
            .style(self.style)
            .stretch(self.stretch)
            .weight(self.weight);
        attrs = match self.family.as_deref() {
            Some(name) => attrs.family(Family::Name(name)),
            None => attrs.family(Family::SansSerif),
        };
        attrs
    }
}

/// 在 fontdb 中查找与用户所选名称最匹配的字面：
/// - 保留数据库内精确大小写族名（cosmic-text 内部按精确字符串比对）；
/// - 优先匹配 Normal 样式与 Normal 字宽，若该字体族仅有斜体或窄/宽体（如 Narrow/Condensed/艺术体），
///   自动采用该字面实际的 style/stretch，避免 cosmic-text 静默过滤回退到系统默认字体。
fn resolve_font_spec(font_system: &FontSystem, configured: &str) -> ResolvedFontSpec {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return ResolvedFontSpec {
            family: None,
            style: Style::Normal,
            stretch: Stretch::Normal,
            weight: Weight::NORMAL,
        };
    }

    let mut best: Option<(u32, ResolvedFontSpec)> = None;
    for face in font_system.db().faces() {
        let Some((exact_name, _)) = face
            .families
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(trimmed))
        else {
            continue;
        };
        let style_pen: u32 = if face.style == Style::Normal { 0 } else { 1000 };
        let stretch_pen: u32 = if face.stretch == Stretch::Normal { 0 } else { 500 };
        let weight_pen: u32 = face.weight.0.abs_diff(Weight::NORMAL.0) as u32;
        let score = style_pen + stretch_pen + weight_pen;
        if best.as_ref().map(|(s, _)| score < *s).unwrap_or(true) {
            best = Some((
                score,
                ResolvedFontSpec {
                    family: Some(exact_name.clone()),
                    style: face.style,
                    stretch: face.stretch,
                    weight: face.weight,
                },
            ));
        }
    }

    best.map(|(_, spec)| spec).unwrap_or(ResolvedFontSpec {
        family: None,
        style: Style::Normal,
        stretch: Stretch::Normal,
        weight: Weight::NORMAL,
    })
}

/// 将单行文本按 ASCII 与非 ASCII（中文/日韩/符号/Emoji）切分为连续片段，
/// 分别应用各自选定字体，缺字时由 cosmic-text 自动回退到系统默认字体。
fn split_ascii_cjk_runs(text: &str) -> Vec<(&str, bool)> {
    let mut runs: Vec<(&str, bool)> = Vec::new();
    let mut start = 0usize;
    let mut cur_ascii: Option<bool> = None;
    for (idx, ch) in text.char_indices() {
        let is_a = ch.is_ascii();
        match cur_ascii {
            Some(prev) if prev != is_a => {
                runs.push((&text[start..idx], prev));
                start = idx;
                cur_ascii = Some(is_a);
            }
            None => {
                start = idx;
                cur_ascii = Some(is_a);
            }
            _ => {}
        }
    }
    if let Some(prev) = cur_ascii {
        runs.push((&text[start..], prev));
    }
    runs
}

fn layout_single_line(
    engine: &mut RasterEngine,
    slot: FontSlot,
    text: &str,
    font_size: f32,
    line_height: f32,
    max_width: Option<f32>,
) -> (Buffer, f32) {
    let (ascii_name, cjk_name) = match slot {
        FontSlot::Chip => (
            engine.ascii_font_family.clone(),
            engine.cjk_font_family.clone(),
        ),
        FontSlot::AgentTitle => (
            engine.agent_title_ascii_font_family.clone(),
            engine.agent_title_cjk_font_family.clone(),
        ),
    };
    let ascii_spec = resolve_font_spec(&engine.font_system, &ascii_name);
    let cjk_spec = resolve_font_spec(&engine.font_system, &cjk_name);

    let ascii_attrs = ascii_spec.to_attrs();
    let cjk_attrs = cjk_spec.to_attrs();
    let default_attrs = Attrs::new().family(Family::SansSerif);

    let mut buffer = Buffer::new(&mut engine.font_system, Metrics::new(font_size, line_height));
    buffer.set_wrap(&mut engine.font_system, Wrap::None);
    buffer.set_size(&mut engine.font_system, max_width, Some(line_height + 4.0));

    let runs = split_ascii_cjk_runs(text);
    let spans: Vec<(&str, Attrs<'_>)> = runs
        .into_iter()
        .map(|(seg, is_a)| (seg, if is_a { ascii_attrs } else { cjk_attrs }))
        .collect();
    buffer.set_rich_text(&mut engine.font_system, spans, default_attrs, Shaping::Advanced);
    buffer.shape_until_scroll(&mut engine.font_system, false);
    let measured = buffer
        .layout_runs()
        .next()
        .map(|run| run.line_w)
        .unwrap_or(0.0);
    (buffer, measured)
}

fn trim_text_to_width(
    engine: &mut RasterEngine,
    slot: FontSlot,
    text: &str,
    font_size: f32,
    line_height: f32,
    max_w: i32,
) -> (String, f32) {
    if max_w <= 0 || text.is_empty() {
        return (String::new(), 0.0);
    }
    let (_, full_w) = layout_single_line(engine, slot, text, font_size, line_height, None);
    if full_w.ceil() as i32 <= max_w {
        return (text.to_string(), full_w);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate: String = chars[..mid].iter().collect();
        let (_, w) = layout_single_line(engine, slot, &candidate, font_size, line_height, None);
        if w.ceil() as i32 <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let trimmed: String = chars[..lo].iter().collect();
    let (_, w) = layout_single_line(engine, slot, &trimmed, font_size, line_height, None);
    (trimmed, w)
}

fn draw_text_line(
    engine: &mut RasterEngine,
    slot: FontSlot,
    buf: &mut [u8],
    text: &str,
    origin_x: i32,
    origin_y: i32,
    clip_right: i32,
    font_size: f32,
    line_height: f32,
    top_rgb: [u8; 3],
    bottom_rgb: [u8; 3],
    grad_h: i32,
) {
    if text.is_empty() {
        return;
    }
    let (buffer, _) = layout_single_line(engine, slot, text, font_size, line_height, None);
    let default_color = Color::rgb(top_rgb[0], top_rgb[1], top_rgb[2]);
    let use_gradient = top_rgb != bottom_rgb && grad_h > 1;
    let gh = (grad_h - 1).max(1);

    buffer.draw(
        &mut engine.font_system,
        &mut engine.swash_cache,
        default_color,
        |gx, gy, w, h, color| {
            let a = color.a();
            if a == 0 {
                return;
            }
            let px0 = origin_x + gx;
            let py0 = origin_y + gy;
            // 若是彩色 Emoji 字形，swash 会提供字形自身 RGB，否则使用前景/渐变色
            let is_color_glyph = color.r() != top_rgb[0]
                || color.g() != top_rgb[1]
                || color.b() != top_rgb[2];
            for dy in 0..(h as i32) {
                let py = py0 + dy;
                let rgb = if is_color_glyph {
                    [color.r(), color.g(), color.b()]
                } else if use_gradient {
                    let row = (py - origin_y).clamp(0, gh);
                    [
                        ((top_rgb[0] as i32 * (gh - row) + bottom_rgb[0] as i32 * row) / gh) as u8,
                        ((top_rgb[1] as i32 * (gh - row) + bottom_rgb[1] as i32 * row) / gh) as u8,
                        ((top_rgb[2] as i32 * (gh - row) + bottom_rgb[2] as i32 * row) / gh) as u8,
                    ]
                } else {
                    top_rgb
                };
                for dx in 0..(w as i32) {
                    let px = px0 + dx;
                    if px >= origin_x && px < clip_right {
                        blend_pixel(buf, px, py, rgb, a);
                    }
                }
            }
        },
    );
}

/// 与固件 app_lunar.c 保持完全一致的 2000-2099 农历计算（供像素底栏渲染原生农历胶囊）
pub fn format_today_lunar_label() -> String {
    const YEARS: &[(i32, u16, u8)] = &[
        (-319, 0x0749, 0), (35, 0x0693, 0), (389, 0x152B, 5), (773, 0x052B, 0),
        (1127, 0x0A5B, 0), (1482, 0x155A, 3), (1866, 0x056A, 0), (2220, 0x1B55, 8),
        (2605, 0x0BA4, 0), (2959, 0x0B49, 0), (3313, 0x1A93, 6), (3697, 0x0A95, 0),
        (4051, 0x052D, 0), (4405, 0x0AAD, 5), (4789, 0x0AB5, 0), (5144, 0x15AA, 10),
        (5528, 0x05D2, 0), (5882, 0x0DA5, 0), (6237, 0x1D4A, 7), (6621, 0x0D4A, 0),
        (6975, 0x0C95, 0), (7329, 0x152E, 5), (7713, 0x0556, 0), (8067, 0x0AB5, 0),
        (8422, 0x15B2, 3), (8806, 0x06D2, 0), (9160, 0x0EA5, 7), (9544, 0x0725, 0),
        (9898, 0x064B, 0), (10252, 0x0C97, 6), (10636, 0x0CAB, 0), (10991, 0x055A, 0),
        (11345, 0x0AD6, 4), (11729, 0x0B69, 0), (12084, 0x1752, 12), (12468, 0x0B52, 0),
        (12822, 0x0B25, 0), (13176, 0x1A4B, 7), (13560, 0x0A4B, 0), (13914, 0x04AB, 0),
        (14268, 0x055B, 6), (14652, 0x05AD, 0), (15007, 0x0B6A, 0), (15362, 0x1B52, 3),
        (15746, 0x0D92, 0), (16100, 0x1D25, 8), (16484, 0x0D25, 0), (16838, 0x0A55, 0),
        (17192, 0x14AD, 6), (17576, 0x04B6, 0), (17930, 0x05B5, 0), (18285, 0x0DAA, 4),
        (18669, 0x0EC9, 0), (19024, 0x1E92, 9), (19408, 0x0E92, 0), (19762, 0x0D26, 0),
        (20116, 0x0A56, 7), (20499, 0x0A57, 0), (20854, 0x04D6, 0), (21208, 0x06D5, 5),
        (21592, 0x0755, 0), (21947, 0x0749, 0), (22301, 0x0E93, 4), (22685, 0x0693, 0),
        (23039, 0x152B, 8), (23423, 0x052B, 0), (23777, 0x0A5B, 0), (24132, 0x155A, 6),
        (24516, 0x056A, 0), (24870, 0x0B65, 0), (25225, 0x174A, 5), (25609, 0x0B4A, 0),
        (25963, 0x1A95, 9), (26347, 0x0A95, 0), (26701, 0x052D, 0), (27055, 0x0AAD, 7),
        (27439, 0x0AB5, 0), (27794, 0x05AA, 0), (28148, 0x0BA5, 5), (28532, 0x0DA5, 0),
        (28887, 0x0D4A, 0), (29241, 0x1C95, 4), (29625, 0x0C96, 0), (29979, 0x194E, 8),
        (30363, 0x0556, 0), (30717, 0x0AB5, 0), (31072, 0x15B2, 6), (31456, 0x06D2, 0),
        (31810, 0x0EA5, 0), (32165, 0x0E4A, 5), (32548, 0x068B, 0), (32902, 0x0C97, 9),
        (33286, 0x04AB, 0), (33640, 0x055B, 0), (33995, 0x0AD6, 7), (34379, 0x0B6A, 0),
        (34734, 0x0752, 0), (35088, 0x1725, 5), (35472, 0x0B45, 0), (35826, 0x0A8B, 0),
        (36180, 0x149B, 3),
    ];
    const MONTHS: [&str; 12] = ["正", "二", "三", "四", "五", "六", "七", "八", "九", "十", "冬", "腊"];
    const DIGITS: [&str; 10] = ["", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    const MDAYS: [i32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

    let now = Local::now();
    let year = now.year() - 2000;
    if !(0..=99).contains(&year) {
        return "农历--".to_string();
    }
    let month = now.month() as usize;
    let day = now.day() as i32;
    let mut solar_day = 0i32;
    for y in 0..year {
        solar_day += if y % 4 == 0 { 366 } else { 365 };
    }
    for m in 1..month {
        solar_day += if m == 2 && year % 4 == 0 { 29 } else { MDAYS[m - 1] };
    }
    solar_day += day - 1;

    let mut idx = 0usize;
    for i in 1..YEARS.len() {
        if solar_day < YEARS[i].0 {
            break;
        }
        idx = i;
    }
    let (first_day, mask, leap_idx) = YEARS[idx];
    let mut lunar_day = solar_day - first_day;
    let month_count = if leap_idx == 0 { 12usize } else { 13usize };
    for m in 0..month_count {
        let md = if (mask & (1u16 << m)) != 0 { 30 } else { 29 };
        if lunar_day < md {
            let is_leap = leap_idx != 0 && (m as u8 + 1) == leap_idx;
            let mut lmonth = m as u8 + 1;
            if leap_idx != 0 && lmonth >= leap_idx {
                lmonth -= 1;
            }
            let lday = (lunar_day + 1) as usize;
            let mut out = String::from("农历");
            if is_leap {
                out.push('闰');
            }
            out.push_str(MONTHS[(lmonth.saturating_sub(1) as usize).min(11)]);
            out.push('月');
            if lday < 10 {
                out.push('初');
                out.push_str(DIGITS[lday]);
            } else if lday == 10 {
                out.push_str("初十");
            } else if lday < 20 {
                out.push('十');
                out.push_str(DIGITS[lday - 10]);
            } else if lday == 20 {
                out.push_str("二十");
            } else if lday < 30 {
                out.push('廿');
                out.push_str(DIGITS[lday - 20]);
            } else {
                out.push_str("三十");
            }
            return out;
        }
        lunar_day -= md;
    }
    "农历--".to_string()
}

/// 渲染主页底部多胶囊（428×42 RGBA，自适应居中，最多 408px）
pub fn render_home_footer_rgba(chips: &[FooterChipRenderSpec]) -> Vec<u8> {
    let mut buf = vec![0u8; (SCREEN_W * BAND_H * 4) as usize];
    if chips.is_empty() {
        return buf;
    }

    with_engine(|engine| {
        let mut laid_out: Vec<(String, i32, [u8; 3], [u8; 3])> = Vec::with_capacity(chips.len());
        let mut total_w = 0i32;

        for chip in chips.iter().take(5) {
            let raw = chip.text.trim();
            if raw.is_empty() {
                continue;
            }
            let (trimmed, text_w) =
                trim_text_to_width(engine, FontSlot::Chip, raw, 16.0, 20.0, FOOTER_MAX_W - 18);
            if trimmed.is_empty() {
                continue;
            }
            let pill_w = (text_w.ceil() as i32 + 18).clamp(20, FOOTER_MAX_W);
            let gap = if laid_out.is_empty() { 0 } else { FOOTER_GAP };
            if total_w + gap + pill_w > FOOTER_MAX_W {
                continue;
            }
            total_w += gap + pill_w;
            laid_out.push((trimmed, pill_w, chip.bg_rgb, chip.fg_rgb));
        }

        let mut cursor_x = (SCREEN_W - total_w) / 2;
        for (text, pill_w, bg, fg) in laid_out {
            fill_pill(&mut buf, cursor_x, FOOTER_PILL_Y, pill_w, FOOTER_PILL_H, FOOTER_PILL_R, bg);
            draw_text_line(
                engine,
                FontSlot::Chip,
                &mut buf,
                &text,
                cursor_x + 9,
                FOOTER_PILL_Y + 3,
                cursor_x + pill_w - 6,
                16.0,
                20.0,
                fg,
                fg,
                20,
            );
            cursor_x += pill_w + FOOTER_GAP;
        }
    });

    buf
}

/// 渲染离线自定义胶囊紧凑条（从 x=0 开始左对齐排列，供固件 PERSIST_FLASH | COMPOSITE_LOCAL
/// 与 RTC 实时生成的日期/星期/农历动态拼接并统一水平居中）
pub fn render_offline_custom_strip_rgba(chips: &[FooterChipRenderSpec]) -> Vec<u8> {
    let mut buf = vec![0u8; (SCREEN_W * BAND_H * 4) as usize];
    if chips.is_empty() {
        return buf;
    }

    with_engine(|engine| {
        let mut cursor_x = 0i32;
        for chip in chips.iter().take(2) {
            let raw = chip.text.trim();
            if raw.is_empty() {
                continue;
            }
            let avail = FOOTER_MAX_W - cursor_x;
            if avail < 24 {
                break;
            }
            let (trimmed, text_w) =
                trim_text_to_width(engine, FontSlot::Chip, raw, 16.0, 20.0, avail - 18);
            if trimmed.is_empty() {
                continue;
            }
            let pill_w = (text_w.ceil() as i32 + 18).clamp(20, avail);
            fill_pill(&mut buf, cursor_x, FOOTER_PILL_Y, pill_w, FOOTER_PILL_H, FOOTER_PILL_R, chip.bg_rgb);
            draw_text_line(
                engine,
                FontSlot::Chip,
                &mut buf,
                &trimmed,
                cursor_x + 9,
                FOOTER_PILL_Y + 3,
                cursor_x + pill_w - 6,
                16.0,
                20.0,
                chip.fg_rgb,
                chip.fg_rgb,
                20,
            );
            cursor_x += pill_w + FOOTER_GAP;
        }
    });

    buf
}

fn encode_base64_std(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 将 428×42 RGBA 先经真实下发编码器量化+压缩再解压回 RGB565，输出无损 24-bit BMP Data URL，
/// 确保 Daemon 前端展示与 2.79 寸 NV3007 实机显示 1:1 逐像素一致。
pub fn render_quantized_preview_data_url(rgba: &[u8], max_bytes: usize) -> String {
    let encoded = crate::protocol::bottom_canvas::encode_rgba_to_bottom_canvas(
        rgba,
        BOTTOM_CANVAS_W,
        BOTTOM_CANVAS_H,
        max_bytes,
        false,
    );
    let rgb565 = crate::protocol::bottom_canvas::decode_bottom_canvas_to_full_rgb565(&encoded);
    let w = BOTTOM_CANVAS_W as usize;
    let h = BOTTOM_CANVAS_H as usize;
    let row_stride = (w * 3 + 3) & !3;
    let pixel_bytes = row_stride * h;
    let file_size = 54 + pixel_bytes;

    let mut bmp = vec![0u8; file_size];
    bmp[0] = b'B';
    bmp[1] = b'M';
    bmp[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&(w as i32).to_le_bytes());
    bmp[22..26].copy_from_slice(&(-(h as i32)).to_le_bytes()); // top-down BMP
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    bmp[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());

    for y in 0..h {
        let dst_row = 54 + y * row_stride;
        for x in 0..w {
            let [r, g, b] = rgb565_to_rgb8(rgb565[y * w + x]);
            let off = dst_row + x * 3;
            bmp[off] = b;
            bmp[off + 1] = g;
            bmp[off + 2] = r;
        }
    }

    format!("data:image/bmp;base64,{}", encode_base64_std(&bmp))
}

/// 渲染单条提醒接管高亮胶囊（428×42 RGBA）
pub fn render_alert_takeover_rgba(text: &str, bg_hex: &str, fg_hex: &str) -> Vec<u8> {
    render_home_footer_rgba(&[FooterChipRenderSpec {
        text: text.to_string(),
        bg_rgb: hex_to_rgb8(bg_hex),
        fg_rgb: hex_to_rgb8(fg_hex),
    }])
}

/// 渲染 Agent 状态底栏（428×42 RGBA：左侧状态大字+提示条，右侧 1–3 个胶囊）
pub fn render_agent_bottom_rgba(spec: &AgentBottomRenderSpec) -> Vec<u8> {
    let mut buf = vec![0u8; (SCREEN_W * BAND_H * 4) as usize];

    with_engine(|engine| {
        // 1. 左侧主状态标题（x=6..142，视觉中心 x=74 与表情/提示条严格对齐；1–4 字保持原大字号，5–6 字自动阶梯微缩）
        let title_raw = spec.title.trim();
        let size_ladder: &[f32] = if is_ascii_only(title_raw) {
            &[23.0, 21.0, 19.0, 17.0]
        } else {
            &[27.0, 24.0, 22.0, 20.0]
        };
        let mut chosen_size = *size_ladder.last().unwrap();
        for &candidate in size_ladder {
            let (_, measured_w) = layout_single_line(
                engine,
                FontSlot::AgentTitle,
                title_raw,
                candidate,
                32.0,
                None,
            );
            if measured_w.ceil() as i32 <= STATUS_TITLE_MAX_W {
                chosen_size = candidate;
                break;
            }
        }
        let (title_text, title_w) = trim_text_to_width(
            engine,
            FontSlot::AgentTitle,
            title_raw,
            chosen_size,
            32.0,
            STATUS_TITLE_MAX_W,
        );
        let title_x = STATUS_TITLE_LEFT + ((STATUS_TITLE_MAX_W - title_w.ceil() as i32).max(0) / 2);
        draw_text_line(
            engine,
            FontSlot::AgentTitle,
            &mut buf,
            &title_text,
            title_x,
            1,
            STATUS_TITLE_LEFT + STATUS_TITLE_MAX_W,
            chosen_size,
            32.0,
            spec.title_top_rgb,
            spec.title_bottom_rgb,
            32,
        );

        // 2. 状态提示条（54, 33, 40×4）
        fill_rect(
            &mut buf,
            STATUS_BAR_X,
            STATUS_BAR_Y,
            STATUS_BAR_W,
            STATUS_BAR_H,
            spec.bar_rgb,
        );

        // 3. 右侧胶囊（普通时钟 x=162 起；卡片模式 x=153 起）
        let mut cursor_x = if spec.card_mode_enabled {
            STATUS_CHIPS_LEFT_CARD
        } else {
            STATUS_CHIPS_LEFT_NORMAL
        };

        for chip in spec.chips.iter().take(3) {
            if cursor_x >= STATUS_CHIPS_RIGHT_LIMIT {
                break;
            }
            let pad_l = match chip.icon_kind {
                1 => 27,
                2 => 31,
                _ => 9,
            };
            let pad_r = if chip.icon_kind == 0 { 9 } else { 12 };
            let avail_w = STATUS_CHIPS_RIGHT_LIMIT - cursor_x;
            if avail_w <= pad_l + pad_r + 6 {
                break;
            }
            let (text, text_w) = trim_text_to_width(
                engine,
                FontSlot::Chip,
                chip.text.trim(),
                16.0,
                20.0,
                avail_w - pad_l - pad_r,
            );
            if text.is_empty() {
                break;
            }
            let chip_w = (pad_l + text_w.ceil() as i32 + pad_r).min(avail_w);
            fill_pill(
                &mut buf,
                cursor_x,
                STATUS_CHIP_Y,
                chip_w,
                STATUS_CHIP_H,
                STATUS_CHIP_R,
                chip.bg_rgb,
            );
            let center_y = STATUS_CHIP_Y + STATUS_CHIP_H / 2;
            if chip.icon_kind == 1 {
                fill_pill(&mut buf, cursor_x + 12, center_y - 4, 8, 8, 4, chip.accent_rgb);
            } else if chip.icon_kind == 2 {
                draw_clock_icon(&mut buf, cursor_x + 16, center_y, chip.accent_rgb);
            }
            draw_text_line(
                engine,
                FontSlot::Chip,
                &mut buf,
                &text,
                cursor_x + pad_l,
                STATUS_CHIP_Y + 6,
                cursor_x + chip_w - 4,
                16.0,
                20.0,
                chip.fg_rgb,
                chip.fg_rgb,
                20,
            );
            cursor_x += chip_w + STATUS_CHIPS_GAP;
        }
    });

    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::bottom_canvas::encode_rgba_to_bottom_canvas;

    #[test]
    fn renders_home_cjk_japanese_emoji_within_6kb_budget() {
        let rgba = render_home_footer_rgba(&[
            FooterChipRenderSpec {
                text: "12/25".into(),
                bg_rgb: [0xE7, 0x38, 0x31],
                fg_rgb: [255, 255, 255],
            },
            FooterChipRenderSpec {
                text: "東京 晴 22℃".into(),
                bg_rgb: [0x00, 0x96, 0xAD],
                fg_rgb: [255, 255, 255],
            },
            FooterChipRenderSpec {
                text: "龘靐 ★".into(),
                bg_rgb: [0x7B, 0x4D, 0xFF],
                fg_rgb: [255, 255, 255],
            },
        ]);
        assert_eq!(rgba.len(), (SCREEN_W * BAND_H * 4) as usize);
        let enc = encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, 6144, false);
        assert!(enc.body.len() <= 6144, "body too big: {}", enc.body.len());
        assert!(enc.w > 100 && enc.h >= 24);
    }

    #[test]
    fn renders_agent_status_gradient_and_chips_within_6kb_budget() {
        let rgba = render_agent_bottom_rgba(&AgentBottomRenderSpec {
            title: "深度思考".into(),
            title_top_rgb: [255, 255, 255],
            title_bottom_rgb: [0x38, 0xBD, 0xF8],
            bar_rgb: [0x38, 0xBD, 0xF8],
            card_mode_enabled: true,
            chips: vec![
                AgentChipRenderSpec {
                    icon_kind: 1,
                    bg_rgb: [0x21, 0x24, 0x28],
                    fg_rgb: [255, 255, 255],
                    accent_rgb: [0x38, 0xBD, 0xF8],
                    text: "Claude 思考中".into(),
                },
                AgentChipRenderSpec {
                    icon_kind: 2,
                    bg_rgb: [0x21, 0x24, 0x28],
                    fg_rgb: [255, 255, 255],
                    accent_rgb: [0xA5, 0xA5, 0xA5],
                    text: "42s".into(),
                },
            ],
        });
        let enc = encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, 6144, false);
        assert!(enc.body.len() <= 6144, "agent body too big: {}", enc.body.len());
        assert!(enc.w > 200 && enc.h >= 30);
    }

    #[test]
    fn renders_offline_strip_left_aligned_and_outputs_bmp_preview() {
        let rgba = render_offline_custom_strip_rgba(&[FooterChipRenderSpec {
            text: "🚀 日本語".into(),
            bg_rgb: [0x18, 0x90, 0xFF],
            fg_rgb: [255, 255, 255],
        }]);
        let enc = encode_rgba_to_bottom_canvas(&rgba, BOTTOM_CANVAS_W, BOTTOM_CANVAS_H, 6144, false);
        assert_eq!(enc.x, 0, "offline custom strip must start at x=0 for composite centering");
        assert!(enc.body.len() <= 6144);
        let data_url = render_quantized_preview_data_url(&rgba, 6144);
        assert!(data_url.starts_with("data:image/bmp;base64,"));
        assert!(data_url.len() > 20_000);
    }

    #[test]
    fn fits_five_cjk_agent_title_without_truncation() {
        let title = "正在深度思考";
        with_engine(|engine| {
            let mut fitted_size = None;
            for &candidate in &[27.0f32, 24.0, 22.0, 20.0] {
                let (_, w) = layout_single_line(
                    engine,
                    FontSlot::AgentTitle,
                    title,
                    candidate,
                    32.0,
                    None,
                );
                if w.ceil() as i32 <= STATUS_TITLE_MAX_W {
                    fitted_size = Some(candidate);
                    break;
                }
            }
            let size = fitted_size.expect("6-char title should fit after adaptive downscale");
            let (trimmed, _) =
                trim_text_to_width(engine, FontSlot::AgentTitle, title, size, 32.0, STATUS_TITLE_MAX_W);
            assert_eq!(trimmed, title);
        });
    }

    #[test]
    fn lists_system_fonts_and_splits_mixed_ascii_cjk_runs() {
        let fonts = list_available_fonts();
        assert!(fonts.iter().any(|f| f.family == "Quantico" && f.builtin));
        assert!(fonts.iter().any(|f| f.family == "ZCOOL KuaiLe" && f.builtin));
        let runs = split_ascii_cjk_runs("CPU 42% 晴 22℃ 🚀");
        assert_eq!(
            runs,
            vec![
                ("CPU 42% ", true),
                ("晴", false),
                (" 22", true),
                ("℃", false),
                (" ", true),
                ("🚀", false),
            ]
        );
    }
}
