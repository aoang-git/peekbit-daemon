import { useEffect, useMemo, useRef, useState } from 'react';
import { Check, ChevronDown, Search } from 'lucide-react';
import type { SystemFontItem } from '../types/daemon';

interface FontFamilyPickerProps {
  label: string;
  value: string;
  fonts: SystemFontItem[];
  sampleText: string;
  onChange: (family: string) => void;
}

export function previewCssFontFamily(family: string): string {
  if (!family) {
    return '"Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", sans-serif';
  }
  if (family === 'Quantico') {
    return '"PeekBitQuantico", "Quantico", sans-serif';
  }
  if (family === 'ZCOOL KuaiLe') {
    return '"PeekBitZcool", "ZCOOL KuaiLe", sans-serif';
  }
  const escaped = family.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
  return `"${escaped}", "Segoe UI", "Microsoft YaHei UI", sans-serif`;
}

export function MixedFontText({
  text,
  cjkFont,
  asciiFont,
}: {
  text: string;
  cjkFont: string;
  asciiFont: string;
}) {
  const runs: Array<{ seg: string; isAscii: boolean }> = [];
  for (const ch of text) {
    const isAscii = (ch.codePointAt(0) ?? 0) < 0x80;
    const last = runs[runs.length - 1];
    if (last && last.isAscii === isAscii) {
      last.seg += ch;
    } else {
      runs.push({ seg: ch, isAscii });
    }
  }
  const cjkCss = previewCssFontFamily(cjkFont);
  const asciiCss = previewCssFontFamily(asciiFont);
  return (
    <>
      {runs.map((run, idx) => (
        <span key={idx} style={{ fontFamily: run.isAscii ? asciiCss : cjkCss }}>
          {run.seg}
        </span>
      ))}
    </>
  );
}

export function FontFamilyPicker({
  label,
  value,
  fonts,
  sampleText,
  onChange,
}: FontFamilyPickerProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [openUpward, setOpenUpward] = useState(true);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);

  const selectedItem = useMemo(
    () => fonts.find((f) => f.family === value) ?? null,
    [fonts, value],
  );

  const { builtinList, installedList } = useMemo(() => {
    const q = query.trim().toLowerCase();
    const builtin: SystemFontItem[] = [];
    const installed: SystemFontItem[] = [];
    for (const item of fonts) {
      if (
        q &&
        !item.family.toLowerCase().includes(q) &&
        !item.label.toLowerCase().includes(q)
      ) {
        continue;
      }
      if (item.builtin) builtin.push(item);
      else installed.push(item);
    }
    return { builtinList: builtin, installedList: installed };
  }, [fonts, query]);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false);
    };
    document.addEventListener('mousedown', handlePointerDown);
    document.addEventListener('keydown', handleKeyDown);
    return () => {
      document.removeEventListener('mousedown', handlePointerDown);
      document.removeEventListener('keydown', handleKeyDown);
    };
  }, [open]);

  const toggleOpen = () => {
    if (!open && rootRef.current) {
      const rect = rootRef.current.getBoundingClientRect();
      const spaceBelow = window.innerHeight - rect.bottom;
      setOpenUpward(spaceBelow < 280);
      setQuery('');
      setOpen(true);
      window.setTimeout(() => searchRef.current?.focus(), 20);
    } else {
      setOpen(false);
    }
  };

  const renderRow = (item: SystemFontItem) => {
    const active = item.family === value;
    return (
      <button
        key={`${item.builtin ? 'b' : 's'}-${item.family}`}
        type="button"
        onClick={() => {
          onChange(item.family);
          setOpen(false);
        }}
        className={`flex w-full cursor-pointer items-center justify-between gap-2 rounded-[8px] px-2.5 py-1.5 text-left transition ${
          active
            ? 'bg-[#ff5b1c]/12 text-[#c9420e]'
            : 'text-slate-700 hover:bg-black/[0.045]'
        }`}
      >
        <div className="flex min-w-0 items-center gap-1.5">
          <span className="w-3.5 shrink-0">
            {active && <Check className="h-3.5 w-3.5 text-[#ff5b1c]" />}
          </span>
          <span className="truncate text-[12px] font-medium">{item.label}</span>
        </div>
        <span
          className="shrink-0 text-[13.5px] leading-none text-slate-900"
          style={{ fontFamily: previewCssFontFamily(item.family) }}
        >
          {sampleText}
        </span>
      </button>
    );
  };

  return (
    <div ref={rootRef} className="relative flex flex-col gap-1">
      <span className="text-[12px] font-medium text-slate-700">{label}</span>
      <button
        type="button"
        onClick={toggleOpen}
        aria-expanded={open}
        className="mica-btn flex w-full cursor-pointer items-center justify-between gap-2 rounded-[8px] px-2.5 py-1.5 text-left outline-none"
      >
        <div className="flex min-w-0 flex-1 items-center justify-between gap-2">
          <span className="truncate text-[12px] font-medium text-slate-800">
            {selectedItem ? selectedItem.label : value || '系统默认字体'}
          </span>
          <span
            className="shrink-0 rounded-[5px] bg-slate-900/[0.06] px-1.5 py-0.5 text-[12.5px] leading-tight text-slate-900"
            style={{ fontFamily: previewCssFontFamily(value) }}
          >
            {sampleText}
          </span>
        </div>
        <ChevronDown
          className={`h-3.5 w-3.5 shrink-0 text-slate-400 transition-transform ${
            open ? 'rotate-180' : ''
          }`}
        />
      </button>

      {open && (
        <div
          className={`absolute left-0 right-0 z-40 flex flex-col overflow-hidden rounded-[12px] border border-black/10 bg-white/97 shadow-xl backdrop-blur-md ${
            openUpward ? 'bottom-full mb-1.5' : 'top-full mt-1.5'
          }`}
        >
          <div className="flex items-center gap-1.5 border-b border-black/[0.06] px-2.5 py-2">
            <Search className="h-3.5 w-3.5 shrink-0 text-slate-400" />
            <input
              ref={searchRef}
              type="text"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索字体名称…"
              className="w-full bg-transparent text-[12px] text-slate-800 outline-none placeholder:text-slate-400"
            />
          </div>

          <div className="mica-scroll max-h-60 overflow-y-auto p-1.5">
            {builtinList.length > 0 && (
              <div className="mb-1">
                <div className="px-2 py-1 text-[10.5px] font-semibold text-slate-400">
                  内置与默认
                </div>
                {builtinList.map(renderRow)}
              </div>
            )}

            {installedList.length > 0 && (
              <div>
                <div className="px-2 py-1 text-[10.5px] font-semibold text-slate-400">
                  本机已安装字体（{installedList.length}）
                </div>
                {installedList.map(renderRow)}
              </div>
            )}

            {builtinList.length === 0 && installedList.length === 0 && (
              <div className="py-5 text-center text-[11.5px] text-slate-400">
                未找到匹配的字体
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
