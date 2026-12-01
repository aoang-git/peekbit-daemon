import { useEffect, useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronUp,
  Plus,
  RefreshCw,
  Trash2,
} from 'lucide-react';
import { ToggleSwitch } from '../components/ToggleSwitch';
import { getOnlineTagPreviews, pushOnlineTagsNow } from '../services/daemonApi';
import type {
  DaemonConfig,
  DaemonRuntimeSummary,
  OnlineTagItem,
  OnlineTagKind,
} from '../types/daemon';

/** 高对比自动分配配色池（添加新标签时按未使用优先自动分配） */
const TAG_COLOR_PALETTE: Array<{ name: string; bg: string; fg: string }> = [
  { name: '珊瑚红', bg: '#E73831', fg: '#FFFFFF' },
  { name: '深海青', bg: '#164E63', fg: '#CFFAFE' },
  { name: '暗夜蓝', bg: '#1E3A5F', fg: '#DBEAFE' },
  { name: '焦糖橙', bg: '#9A3412', fg: '#FFEDD5' },
  { name: '森林绿', bg: '#14532D', fg: '#DCFCE7' },
  { name: '靛蓝紫', bg: '#4C1D95', fg: '#EDE9FE' },
  { name: '玫瑰莓', bg: '#831843', fg: '#FCE7F3' },
  { name: '石墨灰', bg: '#334155', fg: '#F1F5F9' },
];

const TAG_KIND_META: Record<
  OnlineTagKind,
  {
    label: string;
    group: string;
    paramLabel?: string;
    paramPlaceholder?: string;
    defaultParam?: string;
    hint: string;
  }
> = {
  date: { label: '日期', group: '固件原生', hint: '设备本地渲染（如 12/02）' },
  week: { label: '星期', group: '固件原生', hint: '设备本地渲染（如 周二）' },
  lunar: { label: '农历', group: '固件原生', hint: '设备本地渲染中文农历' },
  ip: { label: '局域网 IP', group: '本机零依赖', hint: '自动读取当前活动网卡 IPv4' },
  net: { label: '实时网速', group: '本机零依赖', hint: '自动采样上下行网速（零驱动）' },
  sys_load: { label: 'CPU / 内存', group: '本机零依赖', hint: '本机 CPU 占用率与内存占用率' },
  weather: {
    label: '城市天气',
    group: '在线数据',
    paramLabel: '城市名称',
    paramPlaceholder: '如：Shanghai / Beijing / 杭州',
    defaultParam: 'Shanghai',
    hint: 'Open-Meteo 免费免 Key 实时气象（15 分钟缓存）',
  },
  bilibili: {
    label: 'B 站粉丝数',
    group: '在线数据',
    paramLabel: 'UP 主 UID',
    paramPlaceholder: '输入纯数字 UID（如 946974）',
    defaultParam: '',
    hint: 'B 站公开接口实时获取粉丝数（5 分钟缓存）',
  },
  github: {
    label: 'GitHub',
    group: '在线数据',
    paramLabel: '用户名 或 owner/repo',
    paramPlaceholder: '如：torvalds 或 tauri-apps/tauri',
    defaultParam: '',
    hint: '填用户名显示 Followers，填 owner/repo 显示 Stars',
  },
  custom: {
    label: '自定义文本',
    group: '自定义',
    paramLabel: 'ASCII 文本（1–40 字符）',
    paramPlaceholder: '如：KEEP SHIPPING',
    defaultParam: 'PEEKBIT',
    hint: '纯 ASCII 短语，连接时实时推送',
  },
};

const ADDABLE_KINDS: OnlineTagKind[] = [
  'date',
  'week',
  'lunar',
  'ip',
  'net',
  'sys_load',
  'weather',
  'bilibili',
  'github',
  'custom',
];

const MAX_ONLINE_TAGS = 5;

interface OnlineTagsPanelProps {
  config: DaemonConfig;
  summary: DaemonRuntimeSummary;
  onUpdateConfig: (updater: (prev: DaemonConfig) => DaemonConfig) => void;
}

export function OnlineTagsPanel({
  config,
  summary,
  onUpdateConfig,
}: OnlineTagsPanelProps) {
  const tags = config.collectors.onlineTags ?? [];
  const enabled = config.collectors.onlineTagsEnabled ?? true;

  const [expandedId, setExpandedId] = useState<string | null>(() => tags[0]?.id ?? null);
  const [addKind, setAddKind] = useState<OnlineTagKind>('weather');
  const [previews, setPreviews] = useState<Record<string, string>>({});
  const [pushing, setPushing] = useState(false);

  useEffect(() => {
    let active = true;
    const pull = () => {
      void getOnlineTagPreviews().then((map) => {
        if (active) setPreviews(map);
      });
    };
    pull();
    const timer = window.setInterval(pull, 5000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [tags.length]);

  const pickAutoColor = (existing: OnlineTagItem[]): { bg: string; fg: string } => {
    const usedBgs = new Set(existing.map((t) => t.bgColor.toUpperCase()));
    const unused = TAG_COLOR_PALETTE.find((p) => !usedBgs.has(p.bg.toUpperCase()));
    if (unused) return { bg: unused.bg, fg: unused.fg };
    const fallback = TAG_COLOR_PALETTE[existing.length % TAG_COLOR_PALETTE.length];
    return { bg: fallback.bg, fg: fallback.fg };
  };

  const updateTags = (updater: (prev: OnlineTagItem[]) => OnlineTagItem[]) => {
    onUpdateConfig((c) => ({
      ...c,
      collectors: {
        ...c.collectors,
        onlineTags: updater(c.collectors.onlineTags ?? []),
      },
    }));
  };

  const handleAddTag = () => {
    if (tags.length >= MAX_ONLINE_TAGS) return;
    const color = pickAutoColor(tags);
    const meta = TAG_KIND_META[addKind];
    const newId = `tag-${addKind}-${Date.now().toString(36)}`;
    const nextItem: OnlineTagItem = {
      id: newId,
      kind: addKind,
      enabled: true,
      bgColor: color.bg,
      fgColor: color.fg,
      param: meta.defaultParam,
    };
    updateTags((prev) => [...prev, nextItem]);
    setExpandedId(newId);
  };

  const handleMove = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= tags.length) return;
    updateTags((prev) => {
      const next = [...prev];
      const [moved] = next.splice(index, 1);
      next.splice(target, 0, moved);
      return next;
    });
  };

  const handleDelete = (id: string) => {
    updateTags((prev) => prev.filter((t) => t.id !== id));
    if (expandedId === id) setExpandedId(null);
  };

  const handlePushNow = async () => {
    setPushing(true);
    try {
      const nextPreviews = await pushOnlineTagsNow();
      setPreviews(nextPreviews);
    } finally {
      setPushing(false);
    }
  };

  return (
    <div className="flex flex-col gap-3.5">
      {/* 顶部双套标签说明与总接管开关 */}
      <section className="mica-card flex flex-wrap items-center justify-between gap-3 rounded-[14px] px-4 py-3.5">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2 text-[14px] font-semibold text-slate-900">
            <span>连接后在线接管底部标签</span>
            <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[11px] font-medium text-slate-600">
              {tags.length} / {MAX_ONLINE_TAGS}
            </span>
          </div>
          <p className="mt-0.5 text-[11.5px] text-slate-500">
            设备独立运行时显示 Flash 离线标签；连接上位机后按下方顺序与配色自动接管推送，断开后自动恢复。
          </p>
        </div>

        <div className="flex shrink-0 items-center gap-2.5">
          <button
            type="button"
            disabled={pushing}
            onClick={() => void handlePushNow()}
            className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-2.5 py-1.5 text-[12px] font-medium text-slate-700 disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${pushing ? 'animate-spin' : ''}`} />
            {summary.deviceConnected ? '立即推送' : '刷新预览'}
          </button>
          <ToggleSwitch
            checked={enabled}
            ariaLabel="连接后在线接管底部标签"
            onChange={(val) =>
              onUpdateConfig((c) => ({
                ...c,
                collectors: { ...c.collectors, onlineTagsEnabled: val },
              }))
            }
          />
        </div>
      </section>

      {/* 手风琴菜单列表（最多 5 项，支持排序、开关、自动/手动配色、参数设置） */}
      <section
        className={`flex flex-col gap-2 transition-opacity ${!enabled ? 'opacity-60' : ''}`}
      >
        {tags.length === 0 ? (
          <div className="mica-card rounded-[13px] p-6 text-center text-[12.5px] text-slate-500">
            当前未添加在线标签，请在下方选择类型添加（最多 5 个）。
          </div>
        ) : (
          tags.map((item, idx) => {
            const meta = TAG_KIND_META[item.kind] ?? TAG_KIND_META.custom;
            const isExpanded = expandedId === item.id;
            const liveText = previews[item.id] ?? (item.param || meta.label);

            return (
              <div
                key={item.id}
                className="mica-card overflow-hidden rounded-[13px] transition-all"
              >
                {/* 手风琴折叠头部 */}
                <div className="flex items-center justify-between gap-2.5 px-3.5 py-2.5">
                  <button
                    type="button"
                    onClick={() => setExpandedId(isExpanded ? null : item.id)}
                    className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 text-left"
                  >
                    <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-black/[0.06] font-mono-num text-[11px] font-semibold text-slate-600">
                      {idx + 1}
                    </span>

                    {/* 副屏真实风格胶囊预览 */}
                    <span
                      className="inline-flex max-w-[190px] shrink-0 items-center truncate rounded-full px-2.5 py-0.5 font-mono-num text-[11.5px] font-semibold shadow-xs"
                      style={{
                        backgroundColor: item.bgColor,
                        color: item.fgColor,
                      }}
                    >
                      {liveText}
                    </span>

                    <div className="min-w-0">
                      <span className="text-[13px] font-semibold text-slate-900">
                        {meta.label}
                      </span>
                      <span className="ml-2 text-[11px] text-slate-400">{meta.group}</span>
                    </div>
                  </button>

                  {/* 右侧操作：上下调序 + 启用开关 + 删除 + 展开箭头 */}
                  <div className="flex shrink-0 items-center gap-1.5">
                    <button
                      type="button"
                      disabled={idx === 0}
                      title="上移"
                      onClick={() => handleMove(idx, -1)}
                      className="mica-btn cursor-pointer rounded-[7px] p-1 text-slate-600 disabled:cursor-not-allowed disabled:opacity-35"
                    >
                      <ArrowUp className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      disabled={idx === tags.length - 1}
                      title="下移"
                      onClick={() => handleMove(idx, 1)}
                      className="mica-btn cursor-pointer rounded-[7px] p-1 text-slate-600 disabled:cursor-not-allowed disabled:opacity-35"
                    >
                      <ArrowDown className="h-3.5 w-3.5" />
                    </button>

                    <div className="mx-1">
                      <ToggleSwitch
                        checked={item.enabled}
                        ariaLabel={`启用 ${meta.label}`}
                        onChange={(val) =>
                          updateTags((prev) =>
                            prev.map((t) => (t.id === item.id ? { ...t, enabled: val } : t)),
                          )
                        }
                      />
                    </div>

                    <button
                      type="button"
                      title="删除标签"
                      onClick={() => handleDelete(item.id)}
                      className="cursor-pointer rounded-[7px] p-1 text-slate-400 hover:bg-red-50 hover:text-red-600"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>

                    <button
                      type="button"
                      onClick={() => setExpandedId(isExpanded ? null : item.id)}
                      className="cursor-pointer rounded-[7px] p-1 text-slate-500 hover:bg-black/5"
                    >
                      {isExpanded ? (
                        <ChevronUp className="h-4 w-4" />
                      ) : (
                        <ChevronDown className="h-4 w-4" />
                      )}
                    </button>
                  </div>
                </div>

                {/* 手风琴展开设置区 */}
                {isExpanded && (
                  <div className="flex flex-col gap-3 border-t border-black/[0.06] bg-white/45 px-4 pb-3.5 pt-3">
                    <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-slate-500">
                      <span>{meta.hint}</span>
                      <span className="font-mono-num text-slate-600">当前预览：{liveText}</span>
                    </div>

                    {/* 参数输入框（仅需要参数的标签展示） */}
                    {meta.paramLabel && (
                      <div className="flex items-center justify-between gap-3">
                        <label className="shrink-0 text-[12px] font-medium text-slate-700">
                          {meta.paramLabel}
                        </label>
                        <input
                          type="text"
                          value={item.param ?? ''}
                          onChange={(e) => {
                            const raw =
                              item.kind === 'custom'
                                ? e.target.value.replace(/[^\x20-\x7E]/g, '').slice(0, 40)
                                : e.target.value.slice(0, 64);
                            updateTags((prev) =>
                              prev.map((t) => (t.id === item.id ? { ...t, param: raw } : t)),
                            );
                          }}
                          placeholder={meta.paramPlaceholder}
                          className="mica-btn w-64 rounded-[8px] px-2.5 py-1.5 font-mono-num text-[12px] text-slate-900 outline-none"
                        />
                      </div>
                    )}

                    {/* 背景色 & 字体色设置 + 推荐配色方案一键切换 */}
                    <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                      <div className="flex items-center gap-3">
                        <label className="flex cursor-pointer items-center gap-1.5 text-[12px] text-slate-700">
                          <span>背景色</span>
                          <span className="mica-btn inline-flex items-center gap-1.5 rounded-[7px] px-2 py-1">
                            <input
                              type="color"
                              value={item.bgColor}
                              onChange={(e) =>
                                updateTags((prev) =>
                                  prev.map((t) =>
                                    t.id === item.id
                                      ? { ...t, bgColor: e.target.value.toUpperCase() }
                                      : t,
                                  ),
                                )
                              }
                              className="h-4 w-4 cursor-pointer border-0 bg-transparent p-0"
                            />
                            <span className="font-mono-num text-[11px] text-slate-600">
                              {item.bgColor}
                            </span>
                          </span>
                        </label>

                        <label className="flex cursor-pointer items-center gap-1.5 text-[12px] text-slate-700">
                          <span>字体色</span>
                          <span className="mica-btn inline-flex items-center gap-1.5 rounded-[7px] px-2 py-1">
                            <input
                              type="color"
                              value={item.fgColor}
                              onChange={(e) =>
                                updateTags((prev) =>
                                  prev.map((t) =>
                                    t.id === item.id
                                      ? { ...t, fgColor: e.target.value.toUpperCase() }
                                      : t,
                                  ),
                                )
                              }
                              className="h-4 w-4 cursor-pointer border-0 bg-transparent p-0"
                            />
                            <span className="font-mono-num text-[11px] text-slate-600">
                              {item.fgColor}
                            </span>
                          </span>
                        </label>
                      </div>

                      {/* 协调配色快速选择 */}
                      <div className="flex items-center gap-1.5">
                        <span className="text-[11px] text-slate-400">快速配色</span>
                        {TAG_COLOR_PALETTE.map((preset) => (
                          <button
                            key={preset.name}
                            type="button"
                            title={`${preset.name} (${preset.bg} / ${preset.fg})`}
                            onClick={() =>
                              updateTags((prev) =>
                                prev.map((t) =>
                                  t.id === item.id
                                    ? { ...t, bgColor: preset.bg, fgColor: preset.fg }
                                    : t,
                                ),
                              )
                            }
                            className="flex h-5 w-5 cursor-pointer items-center justify-center rounded-full border border-black/15 text-[9px] font-bold transition-transform hover:scale-110"
                            style={{ backgroundColor: preset.bg, color: preset.fg }}
                          >
                            A
                          </button>
                        ))}
                      </div>
                    </div>
                  </div>
                )}
              </div>
            );
          })
        )}
      </section>

      {/* 底部添加新标签条 */}
      <section className="mica-card flex items-center justify-between gap-3 rounded-[13px] px-4 py-3">
        <div className="flex items-center gap-2.5">
          <span className="text-[12.5px] font-medium text-slate-800">添加底部标签</span>
          <select
            value={addKind}
            disabled={tags.length >= MAX_ONLINE_TAGS}
            onChange={(e) => setAddKind(e.target.value as OnlineTagKind)}
            className="mica-btn rounded-[8px] px-2.5 py-1.5 text-[12px] text-slate-800 outline-none disabled:opacity-50"
          >
            {ADDABLE_KINDS.map((kind) => (
              <option key={kind} value={kind}>
                {TAG_KIND_META[kind].group} · {TAG_KIND_META[kind].label}
              </option>
            ))}
          </select>
        </div>

        <button
          type="button"
          disabled={tags.length >= MAX_ONLINE_TAGS}
          onClick={handleAddTag}
          className="flex cursor-pointer items-center gap-1.5 rounded-[8px] bg-[#ff5b1c] px-3.5 py-1.5 text-[12px] font-medium text-white transition hover:bg-[#e54f15] disabled:cursor-not-allowed disabled:opacity-45"
        >
          <Plus className="h-3.5 w-3.5" />
          {tags.length >= MAX_ONLINE_TAGS ? '已达 5 个上限' : '添加并自动配色'}
        </button>
      </section>
    </div>
  );
}
