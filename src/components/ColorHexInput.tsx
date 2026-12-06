import { useEffect, useRef, useState } from 'react';

const HEX6_RE = /^#[0-9A-F]{6}$/;
const HEX3_RE = /^#[0-9A-F]{3}$/;

const QUICK_SWATCHES = [
  '#FFFFFF',
  '#86D2FF',
  '#38BDF8',
  '#22C55E',
  '#F59E0B',
  '#FF5B1C',
  '#EF4444',
  '#A855F7',
  '#2A384C',
  '#0F172A',
];

function normalizeHex(raw: string): string | null {
  const trimmed = raw.trim().toUpperCase();
  const withHash = trimmed.startsWith('#') ? trimmed : `#${trimmed}`;
  if (HEX6_RE.test(withHash)) return withHash;
  if (HEX3_RE.test(withHash)) {
    const r = withHash[1];
    const g = withHash[2];
    const b = withHash[3];
    return `#${r}${r}${g}${g}${b}${b}`;
  }
  return null;
}

function hexToRgb(hex: string): [number, number, number] {
  const norm = normalizeHex(hex) ?? '#000000';
  return [
    parseInt(norm.slice(1, 3), 16),
    parseInt(norm.slice(3, 5), 16),
    parseInt(norm.slice(5, 7), 16),
  ];
}

function rgbToHex(r: number, g: number, b: number): string {
  const toHex = (n: number) =>
    Math.max(0, Math.min(255, Math.round(n)))
      .toString(16)
      .padStart(2, '0')
      .toUpperCase();
  return `#${toHex(r)}${toHex(g)}${toHex(b)}`;
}

function rgbToHsv(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const d = max - min;
  let h = 0;
  if (d !== 0) {
    if (max === rn) h = ((gn - bn) / d) % 6;
    else if (max === gn) h = (bn - rn) / d + 2;
    else h = (rn - gn) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  const s = max === 0 ? 0 : d / max;
  const v = max;
  return [h, s, v];
}

function hsvToRgb(h: number, s: number, v: number): [number, number, number] {
  const c = v * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = v - c;
  let rn = 0;
  let gn = 0;
  let bn = 0;
  if (h < 60) [rn, gn, bn] = [c, x, 0];
  else if (h < 120) [rn, gn, bn] = [x, c, 0];
  else if (h < 180) [rn, gn, bn] = [0, c, x];
  else if (h < 240) [rn, gn, bn] = [0, x, c];
  else if (h < 300) [rn, gn, bn] = [x, 0, c];
  else [rn, gn, bn] = [c, 0, x];
  return [(rn + m) * 255, (gn + m) * 255, (bn + m) * 255];
}

export interface ColorHexInputProps {
  value: string;
  onChange: (hex: string) => void;
  compact?: boolean;
  pickerAlign?: 'left' | 'right';
}

export function ColorHexInput({
  value,
  onChange,
  compact = false,
  pickerAlign = 'left',
}: ColorHexInputProps) {
  const safeHex = normalizeHex(value) ?? '#FFFFFF';
  const [draft, setDraft] = useState(safeHex);
  const [open, setOpen] = useState(false);
  const [hsv, setHsv] = useState<[number, number, number]>(() => rgbToHsv(...hexToRgb(safeHex)));

  const rootRef = useRef<HTMLDivElement | null>(null);
  const svRef = useRef<HTMLDivElement | null>(null);
  const hueRef = useRef<HTMLDivElement | null>(null);
  const isEditingTextRef = useRef(false);

  useEffect(() => {
    if (!isEditingTextRef.current) {
      setDraft(safeHex);
    }
    setHsv((prev) => {
      const [h, s, v] = rgbToHsv(...hexToRgb(safeHex));
      // Preserve hue when saturation or value is 0 so the hue slider doesn't jump to red
      return [s === 0 || v === 0 ? prev[0] : h, s, v];
    });
  }, [safeHex]);

  useEffect(() => {
    if (!open) return;
    const handleOutside = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener('mousedown', handleOutside);
    return () => window.removeEventListener('mousedown', handleOutside);
  }, [open]);

  const emitHsv = (nextH: number, nextS: number, nextV: number) => {
    setHsv([nextH, nextS, nextV]);
    const [r, g, b] = hsvToRgb(nextH, nextS, nextV);
    const hex = rgbToHex(r, g, b);
    setDraft(hex);
    onChange(hex);
  };

  const updateSvFromClient = (clientX: number, clientY: number) => {
    const rect = svRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0 || rect.height === 0) return;
    const s = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    const v = Math.max(0, Math.min(1, 1 - (clientY - rect.top) / rect.height));
    emitHsv(hsv[0], s, v);
  };

  const updateHueFromClient = (clientX: number) => {
    const rect = hueRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0) return;
    const h = Math.max(0, Math.min(359.99, ((clientX - rect.left) / rect.width) * 360));
    emitHsv(h, hsv[1], hsv[2]);
  };

  const commitDraft = () => {
    isEditingTextRef.current = false;
    const norm = normalizeHex(draft);
    if (norm) {
      setDraft(norm);
      if (norm !== safeHex) onChange(norm);
    } else {
      setDraft(safeHex);
    }
  };

  return (
    <div ref={rootRef} className="relative">
      <div
        className={`flex items-center rounded-[8px] border border-slate-900/10 bg-white/85 transition focus-within:border-[#ff5b1c]/60 focus-within:bg-white ${
          compact ? 'gap-1 px-1.5 py-1' : 'gap-1.5 px-2 py-1'
        }`}
      >
        <button
          type="button"
          title="点击打开调色板"
          onClick={() => setOpen((cur) => !cur)}
          className={`shrink-0 cursor-pointer rounded-[4px] border border-black/15 shadow-2xs transition hover:scale-105 ${
            compact ? 'h-4 w-4' : 'h-4.5 w-4.5'
          }`}
          style={{ backgroundColor: safeHex }}
        />
        <input
          type="text"
          value={draft}
          maxLength={7}
          spellCheck={false}
          aria-label="颜色十六进制值"
          onFocus={(e) => {
            isEditingTextRef.current = true;
            e.currentTarget.select();
          }}
          onChange={(e) => {
            const raw = e.target.value.toUpperCase().replace(/[^#0-9A-F]/g, '');
            setDraft(raw);
            if (HEX6_RE.test(raw)) {
              onChange(raw);
            }
          }}
          onBlur={commitDraft}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              commitDraft();
              e.currentTarget.blur();
            } else if (e.key === 'Escape') {
              isEditingTextRef.current = false;
              setDraft(safeHex);
              e.currentTarget.blur();
            }
          }}
          className={`select-text min-w-0 flex-1 bg-transparent font-mono-num text-slate-700 outline-none ${
            compact ? 'text-[10.5px]' : 'text-[11px]'
          }`}
        />
      </div>

      {open && (
        <div
          className={`absolute top-full z-40 mt-1.5 w-52 rounded-[10px] border border-black/10 bg-white p-2.5 shadow-xl ${
            pickerAlign === 'right' ? 'right-0' : 'left-0'
          }`}
          onMouseDown={(e) => e.stopPropagation()}
        >
          {/* 2D Saturation / Value area */}
          <div
            ref={svRef}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              updateSvFromClient(e.clientX, e.clientY);
            }}
            onPointerMove={(e) => {
              if (e.buttons !== 1) return;
              updateSvFromClient(e.clientX, e.clientY);
            }}
            className="relative mb-2.5 h-28 w-full cursor-crosshair overflow-hidden rounded-[6px] border border-black/10"
            style={{ backgroundColor: `hsl(${hsv[0]}, 100%, 50%)` }}
          >
            <div
              className="absolute inset-0"
              style={{
                background: 'linear-gradient(to right, #FFFFFF, rgba(255,255,255,0))',
              }}
            />
            <div
              className="absolute inset-0"
              style={{
                background: 'linear-gradient(to top, #000000, rgba(0,0,0,0))',
              }}
            />
            <div
              className="pointer-events-none absolute h-3.5 w-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_0_0_1px_rgba(0,0,0,0.45)]"
              style={{
                left: `${hsv[1] * 100}%`,
                top: `${(1 - hsv[2]) * 100}%`,
              }}
            />
          </div>

          {/* Hue slider */}
          <div
            ref={hueRef}
            onPointerDown={(e) => {
              e.currentTarget.setPointerCapture(e.pointerId);
              updateHueFromClient(e.clientX);
            }}
            onPointerMove={(e) => {
              if (e.buttons !== 1) return;
              updateHueFromClient(e.clientX);
            }}
            className="relative mb-2.5 h-3 w-full cursor-pointer rounded-full border border-black/10"
            style={{
              background:
                'linear-gradient(to right, #FF0000 0%, #FFFF00 17%, #00FF00 33%, #00FFFF 50%, #0000FF 67%, #FF00FF 83%, #FF0000 100%)',
            }}
          >
            <div
              className="pointer-events-none absolute top-1/2 h-3.5 w-3.5 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_0_0_1px_rgba(0,0,0,0.35)]"
              style={{
                left: `${(hsv[0] / 360) * 100}%`,
                backgroundColor: `hsl(${hsv[0]}, 100%, 50%)`,
              }}
            />
          </div>

          {/* Quick swatches */}
          <div className="grid grid-cols-5 gap-1.5">
            {QUICK_SWATCHES.map((preset) => (
              <button
                key={preset}
                type="button"
                title={preset}
                onClick={() => {
                  setDraft(preset);
                  onChange(preset);
                }}
                className={`h-5 w-full cursor-pointer rounded-[4px] border transition hover:scale-105 ${
                  safeHex === preset
                    ? 'border-[#ff5b1c] ring-1 ring-[#ff5b1c]'
                    : 'border-black/15'
                }`}
                style={{ backgroundColor: preset }}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
