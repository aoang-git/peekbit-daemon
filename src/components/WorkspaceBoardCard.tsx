import type { WorkspaceSessionItem } from '../types/daemon';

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

/** 非活跃（历史记录）柔和灰阶配色（适当加深末段轮廓，在白底上更清晰） */
const INACTIVE_PALETTE: FourSegmentPalette = [
  { bg: '#CBD5E1', fg: '#334155' },
  { bg: '#D6DEE8', fg: '#475569' },
  { bg: '#DCE3EC', fg: '#475569' },
  { bg: '#E2E8F0', fg: '#64748B' },
];

const CLIP_FIRST = 'polygon(0 0, calc(100% - 8px) 0, 100% 50%, calc(100% - 8px) 100%, 0 100%)';
const CLIP_MID = 'polygon(0 0, calc(100% - 8px) 0, 100% 50%, calc(100% - 8px) 100%, 0 100%, 8px 50%)';
const CLIP_LAST = 'polygon(0 0, 100% 0, 100% 100%, 0 100%, 8px 50%)';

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
  maxItems = 10,
  className = '',
}: WorkspaceBoardCardProps) {
  const visible = sessions.slice(0, maxItems);

  return (
    <section
      className={`mica-card flex flex-col gap-2.5 overflow-hidden rounded-[14px] p-4 ${className}`}
    >
      <div className="flex shrink-0 items-center justify-between gap-2">
        <h3 className="text-[13.5px] font-semibold text-slate-900">工作区看板</h3>
      </div>

      {visible.length === 0 ? (
        <div className="flex flex-1 items-center justify-center rounded-[10px] border border-dashed border-black/[0.08] bg-black/[0.015] px-4 text-center text-[11.5px] text-slate-400">
          暂无 Agent 会话记录，触发任意 Agent 任务后将在此实时显示
        </div>
      ) : (
        <div className="flex flex-1 flex-col gap-2 overflow-hidden">
          {visible.map((item) => {
            const palette = item.active
              ? VIBRANT_PALETTES[item.paletteSeed % VIBRANT_PALETTES.length]
              : INACTIVE_PALETTE;

            return (
              <div
                key={`${item.turnId}-${item.agentId}`}
                className={`inline-flex h-[24px] max-w-full shrink-0 items-center font-mono-num text-[10.5px] font-semibold leading-none transition-opacity ${
                  item.active ? 'opacity-100' : 'opacity-85'
                }`}
              >
                {/* 1. 活跃会话来源 */}
                <span
                  className="inline-flex h-full max-w-[104px] items-center rounded-l-full pl-2.5 pr-3"
                  style={{
                    backgroundColor: palette[0].bg,
                    color: palette[0].fg,
                    clipPath: CLIP_FIRST,
                  }}
                >
                  <span className="truncate">{item.label}</span>
                </span>

                {/* 2. 状态 */}
                <span
                  className="-ml-[5px] inline-flex h-full shrink-0 items-center pl-3 pr-2.5 font-sans"
                  style={{
                    backgroundColor: palette[1].bg,
                    color: palette[1].fg,
                    clipPath: CLIP_MID,
                  }}
                >
                  {item.stateLabel}
                </span>

                {/* 3. 动作轮数 */}
                <span
                  className="-ml-[5px] inline-flex h-full shrink-0 items-center pl-3 pr-2.5"
                  style={{
                    backgroundColor: palette[2].bg,
                    color: palette[2].fg,
                    clipPath: CLIP_MID,
                  }}
                >
                  {item.actionSteps}步
                </span>

                {/* 4. 活跃时长 */}
                <span
                  className="-ml-[5px] inline-flex h-full shrink-0 items-center rounded-r-full pl-3 pr-2.5"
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
