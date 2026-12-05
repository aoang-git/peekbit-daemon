import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  AlertCircle,
  CheckCircle2,
  Copy,
  RefreshCw,
  Search,
  Sparkles,
  X,
} from 'lucide-react';
import { getDeviceFontCharset } from '../services/daemonApi';
import type {
  DaemonRuntimeSummary,
  DeviceFontCharsetEntry,
  DeviceFontCharsetInfo,
} from '../types/daemon';

interface FontCharsetPanelProps {
  summary: DaemonRuntimeSummary;
}

type TargetFontKind = 'label' | 'status';

const CAPSULE_SWATCHES = [
  { label: '深灰', bg: '#21262D', fg: '#FFFFFF' },
  { label: '青蓝', bg: '#0096AD', fg: '#FFFFFF' },
  { label: '珊瑚红', bg: '#E73831', fg: '#FFFFFF' },
  { label: '翡翠绿', bg: '#18AA5A', fg: '#FFFFFF' },
  { label: '琥珀橙', bg: '#F77D00', fg: '#FFFFFF' },
];

const LABEL_SAMPLES = ['晴 26℃', '↓12.4M', '负载35%', '粉丝1.2万', '3步 · Codex', '农历十月十八'];
const STATUS_SAMPLES = ['工作中', '思考中', '待审批', 'WORK', 'READY', 'STEP 3'];

const ASCII_PRINTABLE = Array.from({ length: 95 }, (_, i) => String.fromCharCode(0x20 + i)).join(
  '',
);

function utf8ByteLength(text: string): number {
  return new TextEncoder().encode(text).length;
}

function isAsciiPrintable(cp: number): boolean {
  return cp >= 0x20 && cp <= 0x7e;
}

function isCharSupported(
  ch: string,
  entry: DeviceFontCharsetEntry | null,
  supportsUtf8: boolean,
): boolean {
  const cp = ch.codePointAt(0) ?? 0;
  if (!supportsUtf8 || !entry) {
    return isAsciiPrintable(cp);
  }
  if (entry.hasFullAscii && isAsciiPrintable(cp)) {
    return true;
  }
  return entry.extraChars.includes(ch);
}

function estimateCharWidthPx(ch: string, kind: TargetFontKind): number {
  const cp = ch.codePointAt(0) ?? 0;
  if (kind === 'label') {
    if (ch === ' ') return 4;
    if (ch === '℃' || ch === '℉') return 18;
    if (cp < 0x80) return 9.5;
    if (cp >= 0x4e00 && cp <= 0x9fff) return 16;
    return 12;
  }
  // status32: proportional 22px Quantico ASCII + 28x32 CJK
  if (ch === ' ') return 6;
  if (cp < 0x80) return 13.5;
  return 28;
}

export function FontCharsetPanel({ summary }: FontCharsetPanelProps) {
  const [charset, setCharset] = useState<DeviceFontCharsetInfo | null>(null);
  const [loading, setLoading] = useState(false);
  const [target, setTarget] = useState<TargetFontKind>('label');
  const [sampleText, setSampleText] = useState('晴 26℃');
  const [previewScale, setPreviewScale] = useState<1 | 2>(2);
  const [swatchIdx, setSwatchIdx] = useState(1);
  const [filterQuery, setFilterQuery] = useState('');
  const [showAsciiList, setShowAsciiList] = useState(true);
  const [copiedMissing, setCopiedMissing] = useState(false);
  const [copiedChar, setCopiedChar] = useState<string | null>(null);

  const loadCharset = useCallback(async (refresh = false) => {
    setLoading(true);
    try {
      const data = await getDeviceFontCharset(refresh);
      setCharset(data);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadCharset(false);
  }, [loadCharset, summary.deviceConnected, summary.uid]);

  const activeEntry: DeviceFontCharsetEntry | null =
    target === 'label' ? (charset?.labelFont ?? null) : (charset?.statusFont ?? null);

  const supportsUtf8 = Boolean(charset?.supportsUtf8AndCustomAgent);
  const maxBytes = target === 'label' ? 40 : 24;
  const maxWidthPx = target === 'label' ? 408 : 116;

  const analysis = useMemo(() => {
    const chars = Array.from(sampleText);
    const bytes = utf8ByteLength(sampleText);
    const missingSet = new Set<string>();
    let textWidth = 0;
    const tokens = chars.map((ch) => {
      const ok = isCharSupported(ch, activeEntry, supportsUtf8);
      if (!ok) missingSet.add(ch);
      textWidth += estimateCharWidthPx(ch, target);
      return { ch, ok, isAscii: (ch.codePointAt(0) ?? 0) < 0x80 };
    });
    const totalWidth = target === 'label' ? Math.round(textWidth + (chars.length > 0 ? 18 : 0)) : Math.round(textWidth);
    return {
      tokens,
      bytes,
      byteOverflow: bytes > maxBytes,
      missing: Array.from(missingSet),
      totalWidth,
      widthOverflow: totalWidth > maxWidthPx,
      agentChipOverflow: target === 'label' && totalWidth > 252,
    };
  }, [sampleText, activeEntry, supportsUtf8, target, maxBytes, maxWidthPx]);

  const extraCharList = useMemo(() => {
    if (!activeEntry?.extraChars) return [];
    const all = Array.from(activeEntry.extraChars);
    const q = filterQuery.trim();
    if (!q) return all;
    return all.filter((ch) => q.includes(ch));
  }, [activeEntry, filterQuery]);

  const handleSwitchTarget = (next: TargetFontKind) => {
    setTarget(next);
    setFilterQuery('');
    if (next === 'label' && STATUS_SAMPLES.includes(sampleText)) {
      setSampleText('晴 26℃');
    } else if (next === 'status' && LABEL_SAMPLES.includes(sampleText)) {
      setSampleText('思考中');
    }
  };

  const handleCopyMissing = async () => {
    if (analysis.missing.length === 0) return;
    try {
      await navigator.clipboard.writeText(analysis.missing.join(''));
      setCopiedMissing(true);
      window.setTimeout(() => setCopiedMissing(false), 1800);
    } catch {
      // ignore clipboard errors
    }
  };

  const handleCopyChar = async (ch: string) => {
    try {
      await navigator.clipboard.writeText(ch);
      setCopiedChar(ch);
      window.setTimeout(() => {
        setCopiedChar((cur) => (cur === ch ? null : cur));
      }, 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  const swatch = CAPSULE_SWATCHES[swatchIdx] ?? CAPSULE_SWATCHES[0];

  return (
    <div className="flex flex-col gap-3.5 pb-4">
      {/* 1. 顶部连接与字库回读状态条 */}
      <section className="mica-card flex flex-wrap items-center justify-between gap-3 rounded-[14px] px-4 py-3">
        <div className="flex min-w-0 flex-wrap items-center gap-2.5">
          <span
            className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[11.5px] font-medium ${
              !summary.deviceConnected
                ? 'bg-slate-200/80 text-slate-600'
                : supportsUtf8 && charset?.syncedFromDevice
                  ? 'bg-emerald-100/90 text-emerald-700'
                  : 'bg-amber-100/90 text-amber-700'
            }`}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${
                !summary.deviceConnected
                  ? 'bg-slate-400'
                  : supportsUtf8 && charset?.syncedFromDevice
                    ? 'bg-emerald-500'
                    : 'bg-amber-500'
              }`}
            />
            {!summary.deviceConnected
              ? '未连接设备'
              : supportsUtf8 && charset?.syncedFromDevice
                ? '已回读本机字库'
                : '旧版固件（仅支持基础 ASCII）'}
          </span>

          {charset?.labelFont && (
            <span className="mica-pill rounded-full px-2.5 py-1 text-[11.5px] text-slate-600">
              胶囊字库 <strong className="font-mono-num text-slate-900">{charset.labelFont.totalGlyphs}</strong> 字
            </span>
          )}
          {charset?.statusFont && (
            <span className="mica-pill rounded-full px-2.5 py-1 text-[11.5px] text-slate-600">
              状态大字 <strong className="font-mono-num text-slate-900">{charset.statusFont.totalGlyphs}</strong> 字
            </span>
          )}
        </div>

        <button
          type="button"
          onClick={() => void loadCharset(true)}
          disabled={loading || !summary.deviceConnected}
          className="mica-btn inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-[9px] px-3 py-1.5 text-[12px] font-medium text-slate-700 disabled:cursor-not-allowed disabled:opacity-50"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${loading ? 'animate-spin' : ''}`} />
          {loading ? '正在回读...' : '重新回读'}
        </button>
      </section>

      {/* 2. 输入校验与真机字号/字体效果预览 */}
      <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          {/* 字库切换分段控件 */}
          <div
            role="tablist"
            aria-label="选择目标字库"
            className="inline-flex items-center rounded-[10px] bg-slate-200/70 p-0.5"
          >
            <button
              type="button"
              role="tab"
              aria-selected={target === 'label'}
              onClick={() => handleSwitchTarget('label')}
              className={`cursor-pointer rounded-[8px] px-3 py-1.5 text-[12px] font-medium transition-colors ${
                target === 'label'
                  ? 'bg-white text-slate-900 shadow-xs'
                  : 'text-slate-600 hover:text-slate-900'
              }`}
            >
              胶囊字库 · 20px
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={target === 'status'}
              onClick={() => handleSwitchTarget('status')}
              className={`cursor-pointer rounded-[8px] px-3 py-1.5 text-[12px] font-medium transition-colors ${
                target === 'status'
                  ? 'bg-white text-slate-900 shadow-xs'
                  : 'text-slate-600 hover:text-slate-900'
              }`}
            >
              状态大字 · 32px
            </button>
          </div>

          {/* 预览缩放与胶囊底色控制 */}
          <div className="flex flex-wrap items-center gap-2">
            {target === 'label' && (
              <div className="flex items-center gap-1 rounded-[9px] bg-slate-200/60 px-2 py-1">
                {CAPSULE_SWATCHES.map((s, idx) => (
                  <button
                    key={s.label}
                    type="button"
                    title={`胶囊背景：${s.label}`}
                    onClick={() => setSwatchIdx(idx)}
                    className={`h-4 w-4 cursor-pointer rounded-full border transition-transform ${
                      swatchIdx === idx
                        ? 'scale-110 border-[#ff5b1c] ring-2 ring-[#ff5b1c]/30'
                        : 'border-white/70 hover:scale-105'
                    }`}
                    style={{ backgroundColor: s.bg }}
                  />
                ))}
              </div>
            )}

            <div className="inline-flex items-center rounded-[9px] bg-slate-200/70 p-0.5 text-[11.5px]">
              <button
                type="button"
                onClick={() => setPreviewScale(1)}
                className={`cursor-pointer rounded-[7px] px-2 py-1 font-medium ${
                  previewScale === 1 ? 'bg-white text-slate-900 shadow-xs' : 'text-slate-600'
                }`}
              >
                1× 原始
              </button>
              <button
                type="button"
                onClick={() => setPreviewScale(2)}
                className={`cursor-pointer rounded-[7px] px-2 py-1 font-medium ${
                  previewScale === 2 ? 'bg-white text-slate-900 shadow-xs' : 'text-slate-600'
                }`}
              >
                2× 放大
              </button>
            </div>
          </div>
        </div>

        {/* 文本输入区 */}
        <div className="flex flex-col gap-2">
          <div className="relative flex items-center">
            <input
              type="text"
              value={sampleText}
              onChange={(e) => setSampleText(e.target.value)}
              placeholder={
                target === 'label'
                  ? '输入要检测的胶囊文本，例如：晴 26℃、↓12.4M、负载35%'
                  : '输入要检测的状态标题，例如：思考中、待审批、WORK'
              }
              className="select-text w-full rounded-[10px] border border-slate-300/80 bg-white/90 py-2 pl-3 pr-9 text-[13.5px] text-slate-900 outline-none transition focus:border-[#ff5b1c] focus:ring-2 focus:ring-[#ff5b1c]/15"
            />
            {sampleText.length > 0 && (
              <button
                type="button"
                aria-label="清空输入"
                onClick={() => setSampleText('')}
                className="absolute right-2.5 flex h-5 w-5 cursor-pointer items-center justify-center rounded-full text-slate-400 hover:bg-slate-200/70 hover:text-slate-700"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            )}
          </div>

          {/* 快捷示例按钮 */}
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="inline-flex items-center gap-1 text-[11.5px] text-slate-500">
              <Sparkles className="h-3 w-3 text-[#ff5b1c]" />
              示例：
            </span>
            {(target === 'label' ? LABEL_SAMPLES : STATUS_SAMPLES).map((sample) => (
              <button
                key={sample}
                type="button"
                onClick={() => setSampleText(sample)}
                className="mica-pill cursor-pointer rounded-full px-2.5 py-0.5 text-[11.5px] text-slate-700 transition hover:border-[#ff5b1c]/40 hover:bg-white hover:text-[#ff5b1c]"
              >
                {sample}
              </button>
            ))}
          </div>
        </div>

        {/* 黑底模拟屏预览区 */}
        <div className="flex flex-col gap-2 rounded-[12px] border border-slate-900/15 bg-[#0b0d11] p-4">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-slate-400">
            <span>
              {target === 'label'
                ? '模拟屏预览 · 胶囊字库（ASCII Quantico 16px + 中文 站酷快乐体 16px，行高 20px）'
                : '模拟屏预览 · 状态大字（ASCII Quantico 22px + 中文 站酷快乐体 28×32，宽限 116px）'}
            </span>
            <span className="font-mono-num text-slate-500">
              {previewScale}× · 428×142 TFT
            </span>
          </div>

          <div className="flex min-h-[84px] w-full items-center justify-center overflow-x-auto py-2">
            <div
              className="origin-center transition-transform duration-150"
              style={{
                transform: `scale(${previewScale})`,
                marginTop: previewScale === 2 ? 12 : 0,
                marginBottom: previewScale === 2 ? 12 : 0,
              }}
            >
              {target === 'label' ? (
                <div
                  className="inline-flex h-[26px] items-center rounded-full px-[9px]"
                  style={{
                    backgroundColor: swatch.bg,
                    color: swatch.fg,
                  }}
                >
                  {analysis.tokens.length === 0 ? (
                    <span className="text-[12px] text-white/50">请输入预览内容</span>
                  ) : (
                    <span className="inline-flex h-[20px] items-center whitespace-pre leading-[20px]">
                      {analysis.tokens.map((t, idx) =>
                        t.ok ? (
                          <span
                            key={`${idx}-${t.ch}`}
                            style={{
                              fontFamily: t.isAscii
                                ? '"PeekBitQuantico", monospace'
                                : '"PeekBitZcool", "Microsoft YaHei UI", sans-serif',
                              fontSize: t.isAscii ? '16px' : '16px',
                              lineHeight: '20px',
                              display: 'inline-block',
                            }}
                          >
                            {t.ch}
                          </span>
                        ) : (
                          <span
                            key={`${idx}-${t.ch}`}
                            title={`当前固件字库不支持「${t.ch}」`}
                            className="mx-[1px] inline-flex h-[18px] min-w-[14px] items-center justify-center rounded-[3px] border border-dashed border-rose-400 bg-rose-500/25 px-0.5 text-[12px] text-rose-200"
                          >
                            {t.ch}
                          </span>
                        ),
                      )}
                    </span>
                  )}
                </div>
              ) : (
                <div className="flex flex-col items-center">
                  <div
                    className="flex h-[32px] min-w-[116px] items-center justify-center rounded-[4px] border border-dashed border-slate-700/90 px-1"
                    title="Agent 左下状态标题区域参考宽：116 px"
                  >
                    {analysis.tokens.length === 0 ? (
                      <span className="text-[12px] text-slate-500">请输入状态标题</span>
                    ) : (
                      <span className="inline-flex h-[32px] items-center whitespace-pre leading-[32px] text-white">
                        {analysis.tokens.map((t, idx) =>
                          t.ok ? (
                            <span
                              key={`${idx}-${t.ch}`}
                              style={{
                                fontFamily: t.isAscii
                                  ? '"PeekBitQuantico", monospace'
                                  : '"PeekBitZcool", "Microsoft YaHei UI", sans-serif',
                                fontSize: t.isAscii ? '22px' : '28px',
                                lineHeight: '32px',
                                display: 'inline-block',
                              }}
                            >
                              {t.ch}
                            </span>
                          ) : (
                            <span
                              key={`${idx}-${t.ch}`}
                              title={`当前固件字库不支持「${t.ch}」`}
                              className="mx-[1px] inline-flex h-[28px] min-w-[24px] items-center justify-center rounded-[4px] border border-dashed border-rose-400 bg-rose-500/25 px-1 text-[16px] text-rose-200"
                            >
                              {t.ch}
                            </span>
                          ),
                        )}
                      </span>
                    )}
                  </div>
                  <div className="mt-[2px] h-[4px] w-[40px] rounded-[1px] bg-[#38BDF8]" />
                </div>
              )}
            </div>
          </div>
        </div>

        {/* 实时检测结果条 */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-slate-100/80 px-3 py-2 text-[12px]">
          <div className="flex flex-wrap items-center gap-2">
            {analysis.tokens.length === 0 ? (
              <span className="text-slate-500">输入文字后实时检查字符支持情况</span>
            ) : analysis.missing.length === 0 ? (
              <span className="inline-flex items-center gap-1.5 font-medium text-emerald-700">
                <CheckCircle2 className="h-4 w-4 text-emerald-500" />
                全部字符均受当前固件支持
              </span>
            ) : (
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="inline-flex items-center gap-1 font-medium text-rose-600">
                  <AlertCircle className="h-4 w-4 shrink-0" />
                  缺少 {analysis.missing.length} 个字符：
                </span>
                {analysis.missing.map((ch) => (
                  <span
                    key={ch}
                    className="rounded-[5px] border border-rose-200 bg-rose-50 px-1.5 py-0.5 font-medium text-rose-700"
                  >
                    {ch}
                  </span>
                ))}
                <button
                  type="button"
                  onClick={() => void handleCopyMissing()}
                  className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[6px] px-2 py-0.5 text-[11px] text-slate-600"
                >
                  <Copy className="h-3 w-3" />
                  {copiedMissing ? '已复制' : '复制缺失字'}
                </button>
              </div>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2 font-mono-num text-[11.5px]">
            <span
              className={
                analysis.byteOverflow ? 'font-semibold text-rose-600' : 'text-slate-600'
              }
            >
              UTF-8 {analysis.bytes}/{maxBytes} B
            </span>
            <span className="text-slate-300">|</span>
            <span
              className={
                analysis.widthOverflow
                  ? 'font-semibold text-amber-600'
                  : analysis.agentChipOverflow
                    ? 'text-amber-600'
                    : 'text-slate-600'
              }
              title={
                target === 'label'
                  ? '主页单条上限 408px，Agent 右侧区域总宽 252px'
                  : 'Agent 左下状态标题区域宽 116px（约 4 个汉字）'
              }
            >
              估算宽 ~{analysis.totalWidth}/{maxWidthPx} px
              {analysis.widthOverflow
                ? '（将自动裁剪）'
                : analysis.agentChipOverflow
                  ? '（超 Agent 252px）'
                  : ''}
            </span>
          </div>
        </div>
      </section>

      {/* 3. 本机已支持字符清单（可点选输入） */}
      <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div className="flex items-center gap-2 text-[13px] font-semibold text-slate-900">
              <span>{target === 'label' ? '胶囊字库（20px）支持清单' : '状态大字（32px）支持清单'}</span>
              {copiedChar !== null && (
                <span className="inline-flex items-center gap-1 rounded-full bg-emerald-100/90 px-2 py-0.5 text-[11px] font-medium text-emerald-700">
                  <CheckCircle2 className="h-3 w-3" />
                  已复制「{copiedChar === ' ' ? '空格' : copiedChar}」
                </span>
              )}
            </div>
            <p className="mt-0.5 text-[11.5px] text-slate-500">
              点击任意字符可直接复制到剪贴板
            </p>
          </div>

          <div className="relative w-[170px] shrink-0">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
            <input
              type="text"
              value={filterQuery}
              onChange={(e) => setFilterQuery(e.target.value)}
              placeholder="筛选中文/符号..."
              className="select-text w-full rounded-[8px] border border-slate-300/80 bg-white/85 py-1 pl-7 pr-2.5 text-[12px] text-slate-800 outline-none focus:border-[#ff5b1c]"
            />
          </div>
        </div>

        {/* 基础 ASCII 区域 */}
        <div className="rounded-[10px] border border-slate-200/80 bg-white/60 px-3 py-2">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-[12px]">
              <span className="font-medium text-slate-800">基础 ASCII（0x20–0x7E · 95 字）</span>
              <span className="rounded-full bg-emerald-100/90 px-2 py-0.5 text-[11px] font-medium text-emerald-700">
                {activeEntry?.hasFullAscii || !supportsUtf8 ? '完整支持' : '部分支持'}
              </span>
            </div>
            <button
              type="button"
              onClick={() => setShowAsciiList((v) => !v)}
              className="cursor-pointer text-[11.5px] font-medium text-[#ff5b1c] hover:underline"
            >
              {showAsciiList ? '收起字符' : '展开查看'}
            </button>
          </div>
          {showAsciiList && (
            <div className="mt-2 flex flex-wrap gap-1 border-t border-slate-200/70 pt-2">
              {Array.from(ASCII_PRINTABLE).map((ch, idx) => (
                <button
                  key={`ascii-${idx}`}
                  type="button"
                  onClick={() => void handleCopyChar(ch)}
                  title={ch === ' ' ? '点击复制空格 (0x20)' : `点击复制「${ch}」`}
                  className="flex h-6 min-w-6 cursor-pointer items-center justify-center rounded-[5px] border border-slate-200/80 bg-white px-1 font-mono-num text-[11.5px] text-slate-700 transition hover:border-[#ff5b1c] hover:text-[#ff5b1c]"
                >
                  {ch === ' ' ? '␣' : ch}
                </button>
              ))}
            </div>
          )}
        </div>

        {/* 扩展符号与中文网格 */}
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between text-[12px] text-slate-600">
            <span className="font-medium text-slate-800">
              扩展符号与常用中文（{extraCharList.length} 字）
            </span>
            {filterQuery.trim() !== '' && (
              <button
                type="button"
                onClick={() => setFilterQuery('')}
                className="cursor-pointer text-[11.5px] text-slate-500 hover:text-slate-800"
              >
                清除筛选
              </button>
            )}
          </div>

          {!activeEntry || !supportsUtf8 ? (
            <div className="rounded-[10px] border border-dashed border-slate-300/80 bg-white/50 px-4 py-5 text-center text-[12px] text-slate-500">
              {!summary.deviceConnected
                ? '连接支持字库查询的设备后，将自动回读本机支持的扩展符号与中文字表。'
                : '当前固件未启用 0x5E 字库查询能力（仅支持基础 ASCII）。升级至最新固件后即可查看。'}
            </div>
          ) : extraCharList.length === 0 ? (
            <div className="rounded-[10px] border border-dashed border-slate-300/80 bg-white/50 px-4 py-4 text-center text-[12px] text-slate-500">
              当前字库中未匹配到「{filterQuery}」
            </div>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {extraCharList.map((ch) => (
                <button
                  key={ch}
                  type="button"
                  onClick={() => void handleCopyChar(ch)}
                  title={`点击复制「${ch}」 (U+${(ch.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, '0')})`}
                  className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-[7px] border border-slate-200/90 bg-white/85 text-[13px] text-slate-800 transition hover:border-[#ff5b1c] hover:bg-[#ff5b1c]/5 hover:text-[#ff5b1c]"
                >
                  {ch}
                </button>
              ))}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
