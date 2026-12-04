import { useEffect, useRef, useState } from 'react';
import type { WorkspaceSessionItem } from '../types/daemon';

const ROW_HEIGHT = 18;
const ROW_GAP = 8;

interface SegmentStyle {
  bg: string;
  fg: string;
}

type FourSegmentPalette = [SegmentStyle, SegmentStyle, SegmentStyle, SegmentStyle];

/** 预设 6 套活泼亮色 Oh My Posh 风格配色组 */
const VIBRANT_PALETTES: readonly FourSegmentPalette[] = [
  // 1. Oh My Posh 经典：明黄 / 活力橙 / 天空蓝 / 翠绿
  [
    { bg: '#F5B731', fg: '#1E293B' },
    { bg: '#F97316', fg: '#FFFFFF' },
    { bg: '#38BDF8', fg: '#0F172A' },
    { bg: '#34D399', fg: '#0F172A' },
  ],
  // 2. 日落糖果：珊瑚粉 / 蜜桃橙 / 柠檬黄 / 薰衣草紫
  [
    { bg: '#FB7185', fg: '#FFFFFF' },
    { bg: '#FB923C', fg: '#FFFFFF' },
    { bg: '#FACC15', fg: '#1E293B' },
    { bg: '#A78BFA', fg: '#FFFFFF' },
  ],
  // 3. 极光青柠：薄荷绿 / 晴空蓝 / 电光紫 / 桃红
  [
    { bg: '#2DD4BF', fg: '#0F172A' },
    { bg: '#38BDF8', fg: '#0F172A' },
    { bg: '#818CF8', fg: '#FFFFFF' },
    { bg: '#F472B6', fg: '#FFFFFF' },
  ],
  // 4. 热带芒果：金黄 / 橘红 / 莓果粉 / 亮蓝
  [
    { bg: '#FBBF24', fg: '#1E293B' },
    { bg: '#F97316', fg: '#FFFFFF' },
    { bg: '#EC4899', fg: '#FFFFFF' },
    { bg: '#60A5FA', fg: '#0F172A' },
  ],
  // 5. 清新马卡龙：草绿 / 天蓝 / 亮黄 / 珊瑚橙
  [
    { bg: '#4ADE80', fg: '#0F172A' },
    { bg: '#38BDF8', fg: '#0F172A' },
    { bg: '#FDE047', fg: '#1E293B' },
    { bg: '#FB923C', fg: '#FFFFFF' },
  ],
  // 6. 霓虹派对：亮紫 / 玫瑰粉 / 琥珀黄 / 青蓝
  [
    { bg: '#C084FC', fg: '#FFFFFF' },
    { bg: '#FB7185', fg: '#FFFFFF' },
    { bg: '#FBBF24', fg: '#1E293B' },
    { bg: '#22D3EE', fg: '#0F172A' },
  ],
];

const CLIP_FIRST = 'polygon(0 0, calc(100% - 8px) 0, 100% 50%, calc(100% - 8px) 100%, 0 100%)';
const CLIP_MID = 'polygon(0 0, calc(100% - 8px) 0, 100% 50%, calc(100% - 8px) 100%, 0 100%, 8px 50%)';
const CLIP_LAST = 'polygon(0 0, 100% 0, 100% 100%, 0 100%, 8px 50%)';

function hexToRgba(hex: string, alpha: number): string {
  const clean = hex.replace('#', '');
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

/** 历史行：沿用首段色相，从左到右柔和渐淡，统一深暖灰文字保证可读性 */
function getMonochromeFadePalette(baseHex: string): FourSegmentPalette {
  return [
    { bg: hexToRgba(baseHex, 0.34), fg: '#3F3C39' },
    { bg: hexToRgba(baseHex, 0.23), fg: '#44403C' },
    { bg: hexToRgba(baseHex, 0.15), fg: '#57534E' },
    { bg: hexToRgba(baseHex, 0.09), fg: '#57534E' },
  ];
}

function formatElapsed(sec: number): string {
  if (sec < 60) return `${sec}秒`;
  const mins = Math.floor(sec / 60);
  if (mins < 60) return `${mins}分钟`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins > 0 ? `${hours}时${remMins}分` : `${hours}小时`;
}

interface WorkspaceBoardCardProps {
  sessions: WorkspaceSessionItem[];
  maxItems?: number;
  className?: string;
}

/**
 * Oh My Posh 风格「工作区看板」卡片（竖向定高展示，不可滚动，彩色=活跃 / 灰色=历史）
 */
export function WorkspaceBoardCard({
  sessions,
  maxItems = 20,
  className = '',
}: WorkspaceBoardCardProps) {
  const listRef = useRef<HTMLDivElement | null>(null);
  const [fitCount, setFitCount] = useState<number>(maxItems);

  useEffect(() => {
    const el = listRef.current;
    if (!el) return;

    const updateFitCount = () => {
      const h = el.clientHeight;
      if (h <= 0) return;
      const count = Math.max(0, Math.floor((h + ROW_GAP) / (ROW_HEIGHT + ROW_GAP)));
      setFitCount(count);
    };

    updateFitCount();
    const observer = new ResizeObserver(updateFitCount);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const visible = sessions.slice(0, Math.min(maxItems, fitCount));
  const activeCount = sessions.filter((s) => s.active).length;

  return (
    <section
      className={`mica-card flex flex-col gap-2.5 overflow-hidden rounded-[14px] p-4 ${className}`}
    >
      <div className="flex shrink-0 items-center justify-between gap-2">
        <h3 className="text-[13.5px] font-semibold text-slate-900">工作区看板</h3>
        <span
          className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-semibold ${
            activeCount > 0
              ? 'bg-[#ff5b1c]/12 text-[#d94a12]'
              : 'bg-slate-200/75 text-slate-500'
          }`}
        >
          <span
            className={`h-1.5 w-1.5 rounded-full ${
              activeCount > 0 ? 'bg-[#ff5b1c] animate-pulse' : 'bg-slate-400'
            }`}
          />
          {activeCount > 0 ? `${activeCount} 个活跃` : '0 个活跃'}
        </span>
      </div>

      {sessions.length === 0 ? (
        <div className="flex flex-1 items-center justify-center rounded-[10px] border border-dashed border-black/[0.08] bg-black/[0.015] px-4 text-center text-[11.5px] text-slate-400">
          暂无 Agent 会话记录，触发任意 Agent 任务后将在此实时显示
        </div>
      ) : (
        <div ref={listRef} className="flex h-0 min-h-0 flex-1 flex-col gap-2 overflow-hidden">
          {visible.map((item) => {
            const vibrant = VIBRANT_PALETTES[item.paletteSeed % VIBRANT_PALETTES.length];
            const palette = item.active ? vibrant : getMonochromeFadePalette(vibrant[0].bg);

            return (
              <div
                key={`${item.turnId}-${item.agentId}`}
                className={`inline-flex h-[18px] max-w-full shrink-0 items-center font-sans text-[10.5px] font-semibold not-italic leading-none tabular-nums transition-all ${
                  item.active ? 'opacity-100' : 'hover:brightness-[0.96]'
                }`}
                style={{ fontStyle: 'normal', fontVariantNumeric: 'tabular-nums' }}
              >
                {/* 1. 活跃会话来源 */}
                <span
                  className="inline-flex h-full max-w-[120px] items-center rounded-l-full pl-[15px] pr-[18px]"
                  style={{
                    backgroundColor: palette[0].bg,
                    color: palette[0].fg,
                    clipPath: CLIP_FIRST,
                  }}
                >
                  <span className="truncate leading-[1.35]">{item.label}</span>
                </span>

                {/* 2. 状态（与 1 保留间距） */}
                <span
                  className="-ml-[3.5px] inline-flex h-full shrink-0 items-center pl-[18px] pr-[15px] font-sans"
                  style={{
                    backgroundColor: palette[1].bg,
                    color: palette[1].fg,
                    clipPath: CLIP_MID,
                  }}
                >
                  {item.stateLabel}
                </span>

                {/* 3. 动作轮数（与 2 三角边缘无缝连接，仍区分颜色） */}
                <span
                  className="-ml-[8px] inline-flex h-full shrink-0 items-center pl-[18px] pr-[15px]"
                  style={{
                    backgroundColor: palette[2].bg,
                    color: palette[2].fg,
                    clipPath: CLIP_MID,
                  }}
                >
                  {item.actionSteps}步
                </span>

                {/* 4. 活跃时长（与 3 保留间距） */}
                <span
                  className="-ml-[3.5px] inline-flex h-full shrink-0 items-center rounded-r-full pl-[18px] pr-[15px]"
                  style={{
                    backgroundColor: palette[3].bg,
                    color: palette[3].fg,
                    clipPath: CLIP_LAST,
                  }}
                >
                  {formatElapsed(item.elapsedSec)}
                </span>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}
