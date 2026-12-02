export const SFNT_GLYPH_COUNT = 10;
export const SFNT_GLYPH_WIDTH = 52;
export const SFNT_GLYPH_HEIGHT = 82;
export const SFNT_ROW_BYTES = 7; // ceil(52 / 8)
export const SFNT_GLYPH_BYTES = SFNT_ROW_BYTES * SFNT_GLYPH_HEIGHT; // 574 B
export const SFNT_TOTAL_BYTES = SFNT_GLYPH_BYTES * SFNT_GLYPH_COUNT; // 5,740 B

const glyphCanvasCache = new Map<string, HTMLCanvasElement>();

function getDigitCanvas(sfntBytes: number[], crcKey: string, digit: number, color: string): HTMLCanvasElement | null {
  if (sfntBytes.length !== SFNT_TOTAL_BYTES || digit < 0 || digit > 9) return null;
  const cacheKey = `${crcKey}:${digit}:${color}`;
  const cached = glyphCanvasCache.get(cacheKey);
  if (cached) return cached;

  const canvas = document.createElement('canvas');
  canvas.width = SFNT_GLYPH_WIDTH;
  canvas.height = SFNT_GLYPH_HEIGHT;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.fillStyle = color;
  const glyphBase = digit * SFNT_GLYPH_BYTES;
  for (let y = 0; y < SFNT_GLYPH_HEIGHT; y++) {
    const rowOffset = glyphBase + y * SFNT_ROW_BYTES;
    for (let x = 0; x < SFNT_GLYPH_WIDTH; x++) {
      const byte = sfntBytes[rowOffset + (x >> 3)];
      if ((byte & (0x80 >> (x & 7))) !== 0) {
        ctx.fillRect(x, y, 1, 1);
      }
    }
  }

  if (glyphCanvasCache.size > 80) {
    glyphCanvasCache.clear();
  }
  glyphCanvasCache.set(cacheKey, canvas);
  return canvas;
}

/**
 * 将 SFNT v2 字库渲染为指定数字串（如 "12:34" 或 "08:30:15"）的 DataURL 图像
 */
export function renderSfntClockDataUrl(
  sfntBytes: number[] | null | undefined,
  crc32c: number,
  text: string,
  color = '#62C8FF',
): string | null {
  if (!sfntBytes || sfntBytes.length !== SFNT_TOTAL_BYTES) return null;

  const chars = Array.from(text);
  const digitW = SFNT_GLYPH_WIDTH;
  const colonW = 18;
  const gap = 6;

  let totalW = 0;
  for (let i = 0; i < chars.length; i++) {
    const ch = chars[i];
    if (ch >= '0' && ch <= '9') totalW += digitW;
    else if (ch === ':') totalW += colonW;
    else totalW += 16;
    if (i < chars.length - 1) totalW += gap;
  }
  if (totalW <= 0) return null;

  const canvas = document.createElement('canvas');
  canvas.width = totalW;
  canvas.height = SFNT_GLYPH_HEIGHT;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  const crcKey = String(crc32c >>> 0);
  let cursorX = 0;
  for (let i = 0; i < chars.length; i++) {
    const ch = chars[i];
    if (ch >= '0' && ch <= '9') {
      const digitCanvas = getDigitCanvas(sfntBytes, crcKey, ch.charCodeAt(0) - 48, color);
      if (digitCanvas) {
        ctx.drawImage(digitCanvas, cursorX, 0);
      }
      cursorX += digitW + gap;
    } else if (ch === ':') {
      ctx.fillStyle = color;
      const dotR = 4.5;
      const cx = cursorX + colonW / 2;
      ctx.beginPath();
      ctx.arc(cx, SFNT_GLYPH_HEIGHT * 0.34, dotR, 0, Math.PI * 2);
      ctx.arc(cx, SFNT_GLYPH_HEIGHT * 0.66, dotR, 0, Math.PI * 2);
      ctx.fill();
      cursorX += colonW + gap;
    } else {
      cursorX += 16 + gap;
    }
  }

  return canvas.toDataURL('image/png');
}
