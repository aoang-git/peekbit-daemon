import { useState } from 'react';
import { Plus, RotateCcw, Trash2, X } from 'lucide-react';
import { ToggleSwitch } from '../components/ToggleSwitch';
import type {
  AgentProfileConfig,
  AgentSourceMode,
  AgentStateOverride,
  AgentVisualStateKey,
  DaemonConfig,
  DaemonRuntimeSummary,
} from '../types/daemon';

/** Agent_Status_Runtime 内置支持本地文件监听的 4 类来源 */
const LOCAL_FILE_MONITOR_SUPPORTED = new Set(['codex', 'claude', 'deepseek', 'pi']);

/** 预置顺序（自定义来源自动排在其后） */
const BUILTIN_ORDER = ['codex', 'claude', 'cursor', 'opencode', 'deepseek', 'pi'];

const MODE_OPTIONS: Array<{
  id: AgentSourceMode;
  label: string;
  badge: string;
  shortHint: string;
}> = [
  { id: 'off', label: '关闭', badge: '关闭', shortHint: '不响应此来源' },
  { id: 'file', label: '本地监测', badge: '本地', shortHint: '仅监听本地会话日志' },
  { id: 'plugin', label: '插件来源', badge: '插件', shortHint: '仅接收外部 Hook 上报' },
  { id: 'hybrid', label: '混合判断', badge: '混合', shortHint: '本地日志 + 插件优先融合' },
];

const STATE_TABS: Array<{
  key: AgentVisualStateKey;
  label: string;
  screenText: string;
  defaultBar: string;
  defaultSec: number;
}> = [
  { key: 'working', label: '工作中', screenText: 'WORKING', defaultBar: '#38BDF8', defaultSec: 0 },
  {
    key: 'waiting_confirmation',
    label: '等待确认',
    screenText: 'WAIT CONFIRM',
    defaultBar: '#F5A524',
    defaultSec: 0,
  },
  {
    key: 'completed',
    label: '已完成',
    screenText: 'COMPLETED',
    defaultBar: '#2FBF71',
    defaultSec: 10,
  },
  { key: 'failed', label: '失败', screenText: 'FAILED', defaultBar: '#EF4444', defaultSec: 15 },
  {
    key: 'interrupted',
    label: '中断',
    screenText: 'INTERRUPTED',
    defaultBar: '#A855F7',
    defaultSec: 10,
  },
];

const BAR_PRESETS = ['#38BDF8', '#FF5B1C', '#F5A524', '#2FBF71', '#EF4444', '#A855F7'];

interface AgentSettingsPanelProps {
  config: DaemonConfig;
  summary: DaemonRuntimeSummary;
  onUpdateConfig: (updater: (prev: DaemonConfig) => DaemonConfig) => void;
}

function sanitizeAsciiLabel(raw: string): string {
  return raw.replace(/[^\x20-\x7E]/g, '').slice(0, 16);
}

export function AgentSettingsPanel({
  config,
  summary,
  onUpdateConfig,
}: AgentSettingsPanelProps) {
  const profiles = config.agentRuntime.agentProfiles;
  const sortedIds = [
    ...BUILTIN_ORDER.filter((id) => id in profiles),
    ...Object.keys(profiles)
      .filter((id) => !BUILTIN_ORDER.includes(id))
      .sort(),
  ];

  const [selectedId, setSelectedId] = useState<string>(() => sortedIds[0] ?? 'codex');
  const [activeStateKey, setActiveStateKey] = useState<AgentVisualStateKey>('working');
  const [addingCustom, setAddingCustom] = useState(false);
  const [newAgentId, setNewAgentId] = useState('');
  const [newAgentLabel, setNewAgentLabel] = useState('');
  const [slotDraft, setSlotDraft] = useState<number>(1);

  const effectiveSelectedId = selectedId in profiles ? selectedId : (sortedIds[0] ?? '');
  const selectedProfile = effectiveSelectedId ? profiles[effectiveSelectedId] : undefined;

  const updateProfile = (
    agentId: string,
    updater: (prev: AgentProfileConfig) => AgentProfileConfig,
  ) => {
    onUpdateConfig((c) => {
      const current = c.agentRuntime.agentProfiles[agentId];
      if (!current) return c;
      return {
        ...c,
        agentRuntime: {
          ...c.agentRuntime,
          agentProfiles: {
            ...c.agentRuntime.agentProfiles,
            [agentId]: updater(current),
          },
        },
      };
    });
  };

  const updateStateRule = (
    agentId: string,
    stateKey: AgentVisualStateKey,
    updater: (prev: AgentStateOverride) => AgentStateOverride,
  ) => {
    updateProfile(agentId, (p) => {
      const currentStates = p.states ?? {};
      const currentRule = currentStates[stateKey] ?? {};
      return {
        ...p,
        states: {
          ...currentStates,
          [stateKey]: updater(currentRule),
        },
      };
    });
  };

  const handleAddCustomAgent = () => {
    const cleanId = newAgentId
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9_-]/g, '');
    const cleanLabel = sanitizeAsciiLabel(newAgentLabel.trim() || cleanId);
    if (!cleanId || !cleanLabel || cleanId in profiles) return;

    onUpdateConfig((c) => ({
      ...c,
      agentRuntime: {
        ...c.agentRuntime,
        agentProfiles: {
          ...c.agentRuntime.agentProfiles,
          [cleanId]: {
            mode: 'plugin',
            label: cleanLabel,
            dotColor: '#0EA5E9',
            chipBgColor: '#132433',
            chipFgColor: '#BAE6FD',
            states: {
              working: { faceIds: [1], barColor: '#38BDF8', maxDisplaySeconds: 0 },
              waiting_confirmation: { faceIds: [2], barColor: '#F5A524', maxDisplaySeconds: 0 },
              completed: { faceIds: [3], barColor: '#2FBF71', maxDisplaySeconds: 10 },
              failed: { faceIds: [4], barColor: '#EF4444', maxDisplaySeconds: 15 },
              interrupted: { faceIds: [4], barColor: '#A855F7', maxDisplaySeconds: 10 },
            },
          },
        },
      },
    }));
    setSelectedId(cleanId);
    setNewAgentId('');
    setNewAgentLabel('');
    setAddingCustom(false);
  };

  const handleDeleteCustomAgent = (agentId: string) => {
    if (BUILTIN_ORDER.includes(agentId)) return;
    onUpdateConfig((c) => {
      const nextProfiles = { ...c.agentRuntime.agentProfiles };
      delete nextProfiles[agentId];
      return {
        ...c,
        agentRuntime: {
          ...c.agentRuntime,
          agentProfiles: nextProfiles,
        },
      };
    });
    const fallback = sortedIds.find((id) => id !== agentId) ?? 'codex';
    setSelectedId(fallback);
  };

  const getStatusInfo = (profile: AgentProfileConfig): { text: string; dot: string } => {
    if (profile.mode === 'off') {
      return { text: '已关闭', dot: 'bg-slate-300' };
    }
    if (profile.mode === 'plugin' || profile.mode === 'hybrid') {
      return { text: '等待插件上报', dot: 'bg-[#f5a524]' };
    }
    if (!summary.agentRuntimeConnected) {
      return { text: '待连接服务', dot: 'bg-slate-400' };
    }
    return { text: '本地监测就绪', dot: 'bg-[#2fbf71]' };
  };

  const stateTabMeta = STATE_TABS.find((t) => t.key === activeStateKey) ?? STATE_TABS[0];
  const currentStateRule: AgentStateOverride = selectedProfile?.states?.[activeStateKey] ?? {};
  const barColor = currentStateRule.barColor ?? stateTabMeta.defaultBar;
  const faceIds = currentStateRule.faceIds ?? [];
  const maxSec = currentStateRule.maxDisplaySeconds ?? stateTabMeta.defaultSec;
  const supportsLocal = effectiveSelectedId
    ? LOCAL_FILE_MONITOR_SUPPORTED.has(effectiveSelectedId)
    : false;
  const isCustomSelected = effectiveSelectedId
    ? !BUILTIN_ORDER.includes(effectiveSelectedId)
    : false;

  return (
    <div className="flex flex-col gap-3.5">
      {/* 1. 顶部 Runtime 连接状态条 + 总开关 */}
      <section className="mica-card flex items-center justify-between rounded-[14px] px-4 py-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-[13.5px] font-semibold text-slate-900">
            <span
              className={`h-2.5 w-2.5 rounded-full ${
                summary.agentRuntimeConnected ? 'bg-[#2fbf71]' : 'bg-[#f5a524]'
              }`}
            />
            <span>
              Agent_Status_Runtime {summary.agentRuntimeConnected ? '已连接' : '未检测到服务'}
            </span>
          </div>
          <p className="mt-0.5 truncate font-mono-num text-[11px] text-slate-500">
            %APPDATA%\AgentStatusRuntime\private\connection.json
            {summary.agentRuntimeEpoch ? ` · Epoch ${summary.agentRuntimeEpoch}` : ''}
          </p>
        </div>

        <ToggleSwitch
          checked={config.agentRuntime.enabled}
          ariaLabel="启用 Agent 联动"
          onChange={(val) =>
            onUpdateConfig((c) => ({
              ...c,
              agentRuntime: { ...c.agentRuntime, enabled: val },
            }))
          }
        />
      </section>

      {/* 2. 上方单选卡片网格（名称 + 模式胶囊 + 运行状态） */}
      <section
        className={`grid grid-cols-3 gap-2.5 transition-opacity ${
          !config.agentRuntime.enabled ? 'opacity-60' : ''
        }`}
      >
        {sortedIds.map((agentId) => {
          const profile = profiles[agentId];
          const isSelected = agentId === effectiveSelectedId;
          const modeMeta =
            MODE_OPTIONS.find((m) => m.id === profile.mode) ?? MODE_OPTIONS[0];
          const status = getStatusInfo(profile);

          return (
            <button
              key={agentId}
              type="button"
              onClick={() => setSelectedId(agentId)}
              className={`flex cursor-pointer flex-col gap-1.5 rounded-[12px] border px-3.5 py-2.5 text-left transition-all ${
                isSelected
                  ? 'border-[#ff5b1c] bg-white/92 shadow-sm ring-2 ring-[#ff5b1c]/15'
                  : 'border-white/75 bg-white/55 hover:border-slate-300/80 hover:bg-white/75'
              }`}
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <span
                    className="h-2.5 w-2.5 shrink-0 rounded-full"
                    style={{ backgroundColor: profile.dotColor }}
                  />
                  <span className="truncate text-[13px] font-semibold text-slate-900">
                    {profile.label}
                  </span>
                </div>
                <span
                  className={`shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-medium ${
                    profile.mode === 'off'
                      ? 'bg-slate-200/80 text-slate-500'
                      : 'bg-[#ff5b1c]/12 text-[#d94a12]'
                  }`}
                >
                  {modeMeta.badge}
                </span>
              </div>

              <div className="flex items-center justify-between gap-2 text-[11px] text-slate-500">
                <span className="flex items-center gap-1.5 truncate">
                  <span className={`h-1.5 w-1.5 rounded-full ${status.dot}`} />
                  {status.text}
                </span>
                <span className="font-mono-num text-[10.5px] text-slate-400">{agentId}</span>
              </div>
            </button>
          );
        })}

        {/* 末尾虚线「+ 自定义来源」卡片 */}
        <button
          type="button"
          onClick={() => setAddingCustom((v) => !v)}
          className="flex cursor-pointer items-center justify-center gap-1.5 rounded-[12px] border border-dashed border-slate-300/90 bg-white/35 px-3 py-2.5 text-[12.5px] font-medium text-slate-600 transition hover:border-[#ff5b1c]/60 hover:bg-white/65 hover:text-[#ff5b1c]"
        >
          <Plus className="h-4 w-4" />
          自定义来源
        </button>
      </section>

      {/* 新增自定义来源行内表单 */}
      {addingCustom && (
        <section className="mica-card flex flex-wrap items-center gap-2.5 rounded-[12px] px-4 py-2.5">
          <span className="text-[12px] font-medium text-slate-800">新增插件来源</span>
          <input
            type="text"
            value={newAgentId}
            onChange={(e) => setNewAgentId(e.target.value)}
            placeholder="来源 ID（如 cline）"
            className="mica-btn w-40 rounded-[8px] px-2.5 py-1 font-mono-num text-[12px] outline-none"
          />
          <input
            type="text"
            value={newAgentLabel}
            onChange={(e) => setNewAgentLabel(sanitizeAsciiLabel(e.target.value))}
            placeholder="副屏显示名（ASCII）"
            className="mica-btn w-44 rounded-[8px] px-2.5 py-1 font-mono-num text-[12px] outline-none"
          />
          <button
            type="button"
            onClick={handleAddCustomAgent}
            className="cursor-pointer rounded-[8px] bg-[#ff5b1c] px-3 py-1 text-[12px] font-medium text-white hover:bg-[#e54f15]"
          >
            添加
          </button>
          <button
            type="button"
            onClick={() => setAddingCustom(false)}
            className="mica-btn cursor-pointer rounded-[8px] px-2.5 py-1 text-[12px] text-slate-600"
          >
            取消
          </button>
        </section>
      )}

      {/* 3. 下方常显详情配置面板（只显示当前选中 Agent 的全部配置） */}
      {selectedProfile && (
        <section className="mica-card flex flex-col gap-3.5 rounded-[14px] p-4">
          {/* 头部：选中来源标题 + 唯一一组 4 段滑块开关 */}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <span
                className="h-3 w-3 rounded-full ring-2 ring-white"
                style={{ backgroundColor: selectedProfile.dotColor }}
              />
              <h3 className="text-[15px] font-bold text-slate-900">
                {selectedProfile.label}
              </h3>
              <span className="font-mono-num text-[11.5px] text-slate-400">
                {effectiveSelectedId}
              </span>
              {isCustomSelected && (
                <button
                  type="button"
                  onClick={() => handleDeleteCustomAgent(effectiveSelectedId)}
                  className="mica-btn-danger ml-1 flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px]"
                >
                  <Trash2 className="h-3 w-3" />
                  删除
                </button>
              )}
            </div>

            <div
              role="radiogroup"
              aria-label={`${selectedProfile.label} 监测模式`}
              className="inline-flex rounded-[9px] bg-black/[0.06] p-0.5"
            >
              {MODE_OPTIONS.map((opt) => {
                const active = selectedProfile.mode === opt.id;
                const unsupportedLocal =
                  !supportsLocal && (opt.id === 'file' || opt.id === 'hybrid');
                return (
                  <button
                    key={opt.id}
                    type="button"
                    disabled={unsupportedLocal}
                    title={
                      unsupportedLocal
                        ? '监测服务暂不支持该工具的本地日志监听，请使用插件来源'
                        : opt.shortHint
                    }
                    onClick={() =>
                      updateProfile(effectiveSelectedId, (p) => ({ ...p, mode: opt.id }))
                    }
                    className={`rounded-[7px] px-3 py-1 text-[12px] font-medium transition-all ${
                      active
                        ? opt.id === 'off'
                          ? 'bg-white text-slate-700 shadow-xs'
                          : 'bg-white text-[#ff5b1c] shadow-xs'
                        : unsupportedLocal
                          ? 'cursor-not-allowed text-slate-400/70'
                          : 'cursor-pointer text-slate-600 hover:text-slate-900'
                    }`}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>

          {/* 迷你黑底 2.79" 实时状态栏预览 */}
          <div className="flex items-center justify-between rounded-[11px] border border-slate-800/80 bg-[#0b1018] px-4 py-2.5 text-white shadow-inner">
            <div className="flex items-center gap-3">
              <span
                className="h-8 w-1.5 rounded-full"
                style={{ backgroundColor: barColor }}
              />
              <div className="flex flex-col gap-1">
                <div className="flex items-center gap-2">
                  <span
                    className="inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 font-mono-num text-[11px] font-semibold"
                    style={{
                      backgroundColor: selectedProfile.chipBgColor ?? '#242933',
                      color: selectedProfile.chipFgColor ?? '#F8FAFC',
                    }}
                  >
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{ backgroundColor: selectedProfile.dotColor }}
                    />
                    {selectedProfile.label}
                  </span>
                  <span className="font-mono-num text-[11px] text-slate-400">01:24</span>
                </div>
                <span className="font-mono-num text-[13.5px] font-bold tracking-wider text-slate-100">
                  {stateTabMeta.screenText}
                </span>
              </div>
            </div>

            <div className="font-mono-num text-[11.5px] text-slate-400">
              表情序列：
              {faceIds.length > 0 ? faceIds.map((n) => `#${n}`).join(' → ') : '默认'}
            </div>
          </div>

          {/* 来源外观配置（跨状态共用） */}
          <div className="grid grid-cols-12 items-end gap-3">
            <div className="col-span-4 flex flex-col gap-1">
              <label className="text-[11.5px] font-medium text-slate-600">
                来源显示名（1–16 位 ASCII）
              </label>
              <input
                type="text"
                value={selectedProfile.label}
                onChange={(e) => {
                  const next = sanitizeAsciiLabel(e.target.value);
                  if (!next) return;
                  updateProfile(effectiveSelectedId, (p) => ({ ...p, label: next }));
                }}
                className="mica-btn rounded-[8px] px-2.5 py-1.5 font-mono-num text-[12.5px] text-slate-900 outline-none"
              />
            </div>

            <div className="col-span-2 flex flex-col gap-1">
              <label className="text-[11.5px] font-medium text-slate-600">圆点色</label>
              <label className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2 py-1">
                <input
                  type="color"
                  value={selectedProfile.dotColor}
                  onChange={(e) =>
                    updateProfile(effectiveSelectedId, (p) => ({
                      ...p,
                      dotColor: e.target.value.toUpperCase(),
                    }))
                  }
                  className="h-5 w-5 cursor-pointer border-0 bg-transparent p-0"
                />
                <span className="truncate font-mono-num text-[11px] text-slate-600">
                  {selectedProfile.dotColor}
                </span>
              </label>
            </div>

            <div className="col-span-3 flex flex-col gap-1">
              <label className="text-[11.5px] font-medium text-slate-600">胶囊底色</label>
              <label className="mica-btn flex cursor-pointer items-center gap-2 rounded-[8px] px-2 py-1">
                <input
                  type="color"
                  value={selectedProfile.chipBgColor ?? '#242933'}
                  onChange={(e) =>
                    updateProfile(effectiveSelectedId, (p) => ({
                      ...p,
                      chipBgColor: e.target.value.toUpperCase(),
                    }))
                  }
                  className="h-5 w-5 cursor-pointer border-0 bg-transparent p-0"
                />
                <span className="font-mono-num text-[11px] text-slate-600">
                  {selectedProfile.chipBgColor ?? '#242933'}
                </span>
              </label>
            </div>

            <div className="col-span-3 flex flex-col gap-1">
              <label className="text-[11.5px] font-medium text-slate-600">胶囊字色</label>
              <label className="mica-btn flex cursor-pointer items-center gap-2 rounded-[8px] px-2 py-1">
                <input
                  type="color"
                  value={selectedProfile.chipFgColor ?? '#F8FAFC'}
                  onChange={(e) =>
                    updateProfile(effectiveSelectedId, (p) => ({
                      ...p,
                      chipFgColor: e.target.value.toUpperCase(),
                    }))
                  }
                  className="h-5 w-5 cursor-pointer border-0 bg-transparent p-0"
                />
                <span className="font-mono-num text-[11px] text-slate-600">
                  {selectedProfile.chipFgColor ?? '#F8FAFC'}
                </span>
              </label>
            </div>
          </div>

          {/* 按状态独立配置子卡 */}
          <div className="rounded-[10px] border border-black/[0.06] bg-white/60 p-3">
            <div className="mb-3 flex items-center justify-between">
              <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                {STATE_TABS.map((tab) => {
                  const selected = activeStateKey === tab.key;
                  return (
                    <button
                      key={tab.key}
                      type="button"
                      onClick={() => setActiveStateKey(tab.key)}
                      className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium transition ${
                        selected
                          ? 'bg-white text-slate-900 shadow-xs'
                          : 'text-slate-600 hover:text-slate-900'
                      }`}
                    >
                      {tab.label}
                    </button>
                  );
                })}
              </div>
              <span className="text-[11px] text-slate-400">
                为「{stateTabMeta.label}」独立设置样式与动画
              </span>
            </div>

            <div className="flex flex-col gap-3">
              {/* 状态条颜色 + 最长显示时长 */}
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex items-center gap-2">
                  <span className="text-[12px] font-medium text-slate-700">状态条颜色</span>
                  <label className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[7px] px-2 py-1">
                    <input
                      type="color"
                      value={barColor}
                      onChange={(e) =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          barColor: e.target.value.toUpperCase(),
                        }))
                      }
                      className="h-4 w-4 cursor-pointer border-0 bg-transparent p-0"
                    />
                    <span className="font-mono-num text-[11px] text-slate-600">{barColor}</span>
                  </label>
                  <div className="flex items-center gap-1">
                    {BAR_PRESETS.map((preset) => (
                      <button
                        key={preset}
                        type="button"
                        title={preset}
                        onClick={() =>
                          updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                            ...r,
                            barColor: preset,
                          }))
                        }
                        className="h-4 w-4 cursor-pointer rounded-full border border-black/15 transition-transform hover:scale-110"
                        style={{ backgroundColor: preset }}
                      />
                    ))}
                  </div>
                  <button
                    type="button"
                    title="恢复状态默认颜色"
                    onClick={() =>
                      updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                        ...r,
                        barColor: stateTabMeta.defaultBar,
                      }))
                    }
                    className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                  >
                    <RotateCcw className="h-3.5 w-3.5" />
                  </button>
                </div>

                <div className="flex items-center gap-2">
                  <span className="text-[12px] font-medium text-slate-700">最长显示</span>
                  <input
                    type="number"
                    min={0}
                    max={3600}
                    value={maxSec}
                    onChange={(e) => {
                      const parsed = Math.max(
                        0,
                        Math.min(3600, Number(e.target.value) || 0),
                      );
                      updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                        ...r,
                        maxDisplaySeconds: parsed,
                      }));
                    }}
                    className="mica-btn w-16 rounded-[7px] px-2 py-1 text-center font-mono-num text-[12px] outline-none"
                  />
                  <span className="text-[11.5px] text-slate-500">秒（0 不限）</span>
                </div>
              </div>

              {/* 表情/图片播放列表 */}
              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-black/[0.05] pt-2.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="mr-1 text-[12px] font-medium text-slate-700">
                    表情/图片播放列表
                  </span>
                  {faceIds.length === 0 ? (
                    <span className="text-[11.5px] text-slate-400">
                      未指定（跟随默认动画）
                    </span>
                  ) : (
                    faceIds.map((slot, idx) => (
                      <span
                        key={`${slot}-${idx}`}
                        className="mica-pill inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 font-mono-num text-[11.5px] text-slate-800"
                      >
                        槽位 {slot}
                        <button
                          type="button"
                          onClick={() =>
                            updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                              ...r,
                              faceIds: (r.faceIds ?? []).filter((_, i) => i !== idx),
                            }))
                          }
                          className="cursor-pointer text-slate-400 hover:text-red-500"
                        >
                          <X className="h-3 w-3" />
                        </button>
                      </span>
                    ))
                  )}
                </div>

                <div className="flex items-center gap-1.5">
                  <select
                    value={slotDraft}
                    onChange={(e) => setSlotDraft(Number(e.target.value))}
                    className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                  >
                    {Array.from({ length: 32 }, (_, i) => i + 1).map((n) => (
                      <option key={n} value={n}>
                        槽位 {n}
                      </option>
                    ))}
                  </select>
                  <button
                    type="button"
                    disabled={faceIds.length >= 16}
                    onClick={() =>
                      updateStateRule(effectiveSelectedId, activeStateKey, (r) => {
                        const prev = r.faceIds ?? [];
                        if (prev.length >= 16) return r;
                        return { ...r, faceIds: [...prev, slotDraft] };
                      })
                    }
                    className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-800 disabled:cursor-not-allowed disabled:opacity-50"
                  >
                    <Plus className="h-3 w-3" />
                    加入序列
                  </button>
                </div>
              </div>
            </div>
          </div>
        </section>
      )}
    </div>
  );
}
