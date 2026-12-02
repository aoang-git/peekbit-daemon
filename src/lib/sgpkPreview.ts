import type { HardwareFaceCatalogItemView, HardwareMediaSlotView } from '../types/daemon';

export const SGPK_WIDTH = 125;
export const SGPK_HEIGHT = 91;
export const SGPK_ROW_BYTES = 63;

export const FACE_WIRE_AUTO = 0x00000000;
export const FACE_WIRE_RANDOM = 0xffffffff;
export const FACE_WIRE_CUSTOM_BASE = 0x03000001;
export const AGENT_PLAYLIST_MAX = 16;

export function normalizeFaceWireId(raw: number): number {
  const u = raw >>> 0;
  if (u >= 1 && u <= 32) {
    return (0x03000000 + u) >>> 0;
  }
  return u;
}

export function isCustomFaceWireId(wireId: number): boolean {
  const u = normalizeFaceWireId(wireId);
  return u >= FACE_WIRE_CUSTOM_BASE && u < FACE_WIRE_CUSTOM_BASE + 32;
}

export function customSlotIndexFromWireId(wireId: number): number | null {
  const u = normalizeFaceWireId(wireId);
  if (u < FACE_WIRE_CUSTOM_BASE || u >= FACE_WIRE_CUSTOM_BASE + 32) return null;
  return u - FACE_WIRE_CUSTOM_BASE;
}

export function customWireIdFromSlotIndex(slotIndex: number): number {
  return (FACE_WIRE_CUSTOM_BASE + Math.max(0, Math.min(31, Math.trunc(slotIndex)))) >>> 0;
}

export const DEFAULT_BUILTIN_FACES: readonly HardwareFaceCatalogItemView[] = [
  { wireId: 0x01000001, slotHandle: 1, caps: 3, key: 'idle', kind: 'builtin-face' },
  { wireId: 0x01000102, slotHandle: 2, caps: 3, key: 'smile', kind: 'builtin-face' },
  { wireId: 0x01000018, slotHandle: 3, caps: 3, key: 'angry', kind: 'builtin-face' },
  { wireId: 0x0100001a, slotHandle: 4, caps: 3, key: 'sad', kind: 'builtin-face' },
  { wireId: 0x01000105, slotHandle: 5, caps: 3, key: 'cry', kind: 'builtin-face' },
  { wireId: 0x01000003, slotHandle: 6, caps: 3, key: 'surprised', kind: 'builtin-face' },
  { wireId: 0x01000107, slotHandle: 7, caps: 3, key: 'investigate', kind: 'builtin-face' },
  { wireId: 0x01000108, slotHandle: 8, caps: 3, key: 'yawn', kind: 'builtin-face' },
  { wireId: 0x01000109, slotHandle: 9, caps: 3, key: 'sigh', kind: 'builtin-face' },
  { wireId: 0x01000013, slotHandle: 10, caps: 3, key: 'laughing', kind: 'builtin-face' },
];

const FACE_KEY_ZH: Record<string, string> = {
  idle: '待机',
  smile: '微笑',
  happy: '开心',
  angry: '生气',
  sad: '难过',
  cry: '哭泣',
  surprised: '惊讶',
  shocked: '震惊',
  curious: '好奇',
  investigate: '观察',
  thinking: '思考',
  waiting: '等待',
  listening: '倾听',
  streaming: '输出中',
  searching: '搜索',
  reading: '阅读',
  coding: '编码',
  running: '运行中',
  computing: '计算中',
  controlling: '控制中',
  blocked: '阻塞',
  finished: '已完成',
  failed: '失败',
  waking: '苏醒',
  excited: '兴奋',
  proud: '得意',
  playful: '调皮',
  shy: '害羞',
  yawn: '哈欠',
  sigh: '叹气',
  laughing: '大笑',
  sleep: '困倦',
  sleeping: '睡觉',
  blink: '眨眼',
  wink: '眨眼',
  love: '喜欢',
  confused: '疑惑',
  loading: '加载',
  working: '工作中',
  done: '完成',
  error: '异常',
  confirm: '确认',
};

export function formatBuiltinFaceLabel(key: string): string {
  return FACE_KEY_ZH[key.toLowerCase()] ?? key;
}

function decodeBase64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

function rgb565ToRgb(v: number): [number, number, number] {
  const r5 = (v >>> 11) & 0x1f;
  const g6 = (v >>> 5) & 0x3f;
  const b5 = v & 0x1f;
  return [(r5 << 3) | (r5 >>> 2), (g6 << 2) | (g6 >>> 4), (b5 << 3) | (b5 >>> 2)];
}

const previewUrlCache = new Map<string, string>();

/** 将 SGPK 槽位的首帧 4bpp + 16 色 RGB565 调色板渲染为 125x91 PNG DataURL（带内存缓存） */
export function renderSgpkSlotThumbnail(
  slot: HardwareMediaSlotView,
  mediaCrc32c: number | null,
): string | null {
  const firstFrameB64 = slot.frames4bppB64[0];
  if (!firstFrameB64) return null;

  const cacheKey = `${mediaCrc32c ?? 0}:${slot.slotIndex}:${slot.encodedBytes}`;
  const cached = previewUrlCache.get(cacheKey);
  if (cached) return cached;

  const packed = decodeBase64ToBytes(firstFrameB64);
  const canvas = document.createElement('canvas');
  canvas.width = SGPK_WIDTH;
  canvas.height = SGPK_HEIGHT;
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  const imgData = ctx.createImageData(SGPK_WIDTH, SGPK_HEIGHT);
  const rgba = imgData.data;

  const palRgb: Array<[number, number, number]> = Array.from({ length: 16 }, (_, i) =>
    rgb565ToRgb(slot.paletteRgb565[i] ?? 0),
  );

  for (let y = 0; y < SGPK_HEIGHT; y++) {
    const rowSrc = y * SGPK_ROW_BYTES;
    const rowDst = y * SGPK_WIDTH;
    for (let x = 0; x < SGPK_WIDTH; x++) {
      const byteVal = packed[rowSrc + (x >> 1)] ?? 0;
      const colorIdx = (x & 1) === 0 ? (byteVal >>> 4) & 0x0f : byteVal & 0x0f;
      const [r, g, b] = palRgb[colorIdx] ?? [0, 0, 0];
      const p = (rowDst + x) * 4;
      rgba[p] = r;
      rgba[p + 1] = g;
      rgba[p + 2] = b;
      rgba[p + 3] = 255;
    }
  }

  ctx.putImageData(imgData, 0, 0);
  const url = canvas.toDataURL('image/png');
  previewUrlCache.set(cacheKey, url);
  return url;
}
