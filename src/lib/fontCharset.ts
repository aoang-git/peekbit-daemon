import type { DeviceFontCharsetEntry } from '../types/daemon';

const utf8Encoder = new TextEncoder();

export function utf8ByteLen(text: string): number {
  return utf8Encoder.encode(text).length;
}

export function isCharAllowedByFont(
  ch: string,
  entry: DeviceFontCharsetEntry | null,
  supportsUtf8: boolean,
): boolean {
  const cp = ch.codePointAt(0) ?? 0;
  const isAscii = cp >= 0x20 && cp <= 0x7e;
  if (!supportsUtf8 || !entry) {
    return isAscii;
  }
  return (entry.hasFullAscii && isAscii) || entry.extraChars.includes(ch);
}

/**
 * 按本机固件回读的字库支持表严格过滤文本，并按 UTF-8 字符边界限制最大字节数。
 */
export function filterTextByFontCharset(
  raw: string,
  entry: DeviceFontCharsetEntry | null,
  supportsUtf8: boolean,
  maxBytes: number,
  allowAnyUnicode = false,
): { value: string; blocked: string[] } {
  if (allowAnyUnicode) {
    // 像素画布模式：支持任意字符与 Emoji，仅按合理展示字符长度上限裁剪（不锁死本机字库）
    const maxChars = Math.max(16, maxBytes);
    const chars = Array.from(raw).filter((ch) => {
      const cp = ch.codePointAt(0) ?? 0;
      return cp >= 0x20 && cp !== 0x7f;
    });
    return { value: chars.slice(0, maxChars).join(''), blocked: [] };
  }
  let out = '';
  let usedBytes = 0;
  const blockedSet = new Set<string>();
  for (const ch of Array.from(raw)) {
    if (!isCharAllowedByFont(ch, entry, supportsUtf8)) {
      blockedSet.add(ch);
      continue;
    }
    const chBytes = utf8Encoder.encode(ch).length;
    if (usedBytes + chBytes > maxBytes) {
      break;
    }
    out += ch;
    usedBytes += chBytes;
  }
  return { value: out, blocked: Array.from(blockedSet) };
}

/**
 * 校验文本是否符合本机字库与字节上限，返回中文错误提示（通过时返回 null）。
 */
export function validateTextByFontCharset(
  raw: string,
  entry: DeviceFontCharsetEntry | null,
  supportsUtf8: boolean,
  maxBytes: number,
  allowAnyUnicode = false,
): string | null {
  if (allowAnyUnicode) {
    const maxChars = Math.max(16, maxBytes);
    if (Array.from(raw).length > maxChars) {
      return `最多 ${maxChars} 个字符`;
    }
    return null;
  }
  if (utf8ByteLen(raw) > maxBytes) {
    return `最多 ${maxBytes} 字节`;
  }
  const missing: string[] = [];
  for (const ch of Array.from(raw)) {
    if (!isCharAllowedByFont(ch, entry, supportsUtf8) && !missing.includes(ch)) {
      missing.push(ch);
    }
  }
  if (missing.length > 0) {
    return supportsUtf8 && entry
      ? `本机字库不支持：${missing.join(' ')}`
      : '仅支持英文、数字和常用符号';
  }
  return null;
}
