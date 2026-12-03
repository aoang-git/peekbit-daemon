import { useEffect, useState } from 'react';
import {
  AlarmClock,
  Bell,
  ChevronDown,
  ChevronUp,
  Clock,
  Play,
  Plus,
  Repeat,
  RotateCcw,
  Save,
  Square,
  Timer,
  Trash2,
  Volume2,
  VolumeX,
} from 'lucide-react';
import { FacePlaylistEditor } from '../components/FacePlaylistEditor';
import { ToggleSwitch } from '../components/ToggleSwitch';
import {
  BUILTIN_BUZZER_PRESETS,
  normalizeLegacySoundId,
  previewBuzzerInBrowser,
  resolveSoundForBrowser,
  stopBrowserBuzzer,
} from '../lib/buzzerPresets';
import { filterTextByFontCharset } from '../lib/fontCharset';
import {
  getDeviceFontCharset,
  getHardwareFaceResources,
  getReminderRuntimeStatuses,
  playBuzzerPreset,
  playBuzzerSteps,
  resetReminderTimer,
  stopBuzzerNow,
  testReminderRule,
} from '../services/daemonApi';
import type {
  BuzzerStepConfig,
  CustomBuzzerPreset,
  DaemonConfig,
  DaemonRuntimeSummary,
  DeviceFontCharsetInfo,
  HardwareFaceResources,
  ReminderKind,
  ReminderRuleConfig,
  ReminderRuntimeStatus,
} from '../types/daemon';

const REMINDER_KIND_META: Record<
  ReminderKind,
  { label: string; short: string; badgeCls: string }
> = {
  timer_once: {
    label: '一次性计时',
    short: '单次计时',
    badgeCls: 'bg-sky-500/12 text-sky-700',
  },
  timer_interval: {
    label: '周期重复计时',
    short: '循环计时',
    badgeCls: 'bg-emerald-500/12 text-emerald-700',
  },
  schedule_daily: {
    label: '每天定时提醒',
    short: '每天定时',
    badgeCls: 'bg-[#ff5b1c]/12 text-[#d94a12]',
  },
  schedule_once: {
    label: '单次定时提醒',
    short: '单次定时',
    badgeCls: 'bg-amber-500/15 text-amber-800',
  },
  hourly: {
    label: '整点报时',
    short: '整点提醒',
    badgeCls: 'bg-purple-500/12 text-purple-700',
  },
};

const DEFAULT_BUZZER_STEP: BuzzerStepConfig = {
  startHz: 1000,
  endHz: 1000,
  dutyPermille: 300,
  durationMs: 120,
};

function formatCountdown(sec: number): string {
  const h = Math.floor(sec / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = sec % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

function todayDateString(): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

interface AlertsSettingsPanelProps {
  config: DaemonConfig;
  summary: DaemonRuntimeSummary;
  onUpdateConfig: (updater: (prev: DaemonConfig) => DaemonConfig) => void;
}

export function AlertsSettingsPanel({
  config,
  summary,
  onUpdateConfig,
}: AlertsSettingsPanelProps) {
  const customPresets = config.alerts.customPresets ?? [];
  const reminders = config.alerts.reminders ?? [];

  // 硬件图片/GIF 与内置表情目录（供提醒播放列表使用）
  const [hwFaces, setHwFaces] = useState<HardwareFaceResources | null>(null);
  const [hwFacesLoading, setHwFacesLoading] = useState(false);
  const [fontCharset, setFontCharset] = useState<DeviceFontCharsetInfo | null>(null);

  useEffect(() => {
    let active = true;
    void getDeviceFontCharset(false)
      .then((info) => {
        if (active) setFontCharset(info);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [summary.deviceConnected, summary.uid]);

  // 提醒运行态（实时倒计时）
  const [runtimeMap, setRuntimeMap] = useState<Record<string, ReminderRuntimeStatus>>({});
  const [expandedRuleId, setExpandedRuleId] = useState<string | null>(null);
  const [ruleFeedback, setRuleFeedback] = useState<string | null>(null);

  // 蜂鸣器调音台状态
  const [labName, setLabName] = useState('自定义提示音');
  const [labEditingId, setLabEditingId] = useState<string | null>(null);
  const [labRepeat, setLabRepeat] = useState(1);
  const [labSteps, setLabSteps] = useState<BuzzerStepConfig[]>(() =>
    BUILTIN_BUZZER_PRESETS[0].steps.map((s) => ({ ...s })),
  );
  const [labBusy, setLabBusy] = useState(false);
  const [labMsg, setLabMsg] = useState<string | null>(null);

  useEffect(() => {
    return () => {
      stopBrowserBuzzer();
    };
  }, []);

  useEffect(() => {
    if (!summary.deviceConnected || summary.deviceMode === 'boot') {
      setHwFaces(null);
      return;
    }
    let cancelled = false;
    setHwFacesLoading(true);
    void getHardwareFaceResources(false)
      .then((res) => {
        if (!cancelled) setHwFaces(res);
      })
      .catch(() => {})
      .finally(() => {
        if (!cancelled) setHwFacesLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [summary.deviceConnected, summary.deviceMode, summary.uid]);

  useEffect(() => {
    let active = true;
    const poll = () => {
      void getReminderRuntimeStatuses()
        .then((res) => {
          if (active) setRuntimeMap(res);
        })
        .catch(() => {});
    };
    poll();
    const timer = window.setInterval(poll, 1000);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, []);

  const handleRefreshHwFaces = () => {
    if (!summary.deviceConnected) return;
    setHwFacesLoading(true);
    void getHardwareFaceResources(true)
      .then(setHwFaces)
      .catch(() => {})
      .finally(() => setHwFacesLoading(false));
  };

  const flashRuleMsg = (text: string) => {
    setRuleFeedback(text);
    window.setTimeout(() => {
      setRuleFeedback((cur) => (cur === text ? null : cur));
    }, 3000);
  };

  const getSoundDisplayName = (soundId?: string | null): string => {
    const norm = normalizeLegacySoundId(soundId);
    if (!norm) return '无音效（静默）';
    const custom = customPresets.find((p) => p.id === norm);
    if (custom) return `自定义 · ${custom.name}`;
    const builtin = BUILTIN_BUZZER_PRESETS.find((p) => p.id === norm);
    if (builtin) return builtin.name;
    return norm;
  };

  const handleTestSoundId = async (soundId: string | null | undefined, repeat?: number) => {
    const norm = normalizeLegacySoundId(soundId);
    if (!norm) return;
    if (summary.deviceConnected && summary.capabilities.supportsBuzzer) {
      try {
        await playBuzzerPreset(norm, repeat);
      } catch {
        // fallback to browser
        const resolved = resolveSoundForBrowser(norm, customPresets, repeat);
        if (resolved) previewBuzzerInBrowser(resolved.repeat, resolved.steps);
      }
    } else {
      const resolved = resolveSoundForBrowser(norm, customPresets, repeat);
      if (resolved) previewBuzzerInBrowser(resolved.repeat, resolved.steps);
    }
  };

  // --- 多功能闹钟 CRUD ---
  const addReminder = (kind: ReminderKind) => {
    const id = `rem-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
    const now = new Date();
    const nextHour = (now.getHours() + 1) % 24;
    const base: ReminderRuleConfig = {
      id,
      name:
        kind === 'timer_once'
          ? '番茄专注计时'
          : kind === 'timer_interval'
            ? '喝水 / 久坐提醒'
            : kind === 'schedule_daily'
              ? '每日定时闹钟'
              : kind === 'schedule_once'
                ? '单次日程提醒'
                : '整点报时',
      enabled: true,
      kind,
      intervalMinutes: kind === 'timer_once' ? 25 : 45,
      hour: kind === 'schedule_daily' ? 9 : nextHour,
      minute: 0,
      onceDate: kind === 'schedule_once' ? todayDateString() : null,
      hourlyStartHour: 8,
      hourlyEndHour: 22,
      soundId: kind === 'hourly' ? 'bubble' : kind === 'timer_interval' ? 'coin' : 'alert',
      soundRepeat: kind === 'schedule_daily' || kind === 'schedule_once' ? 2 : 1,
      faceIds: [],
      displaySeconds: 10,
      tagText:
        kind === 'timer_once'
          ? 'TIME UP'
          : kind === 'timer_interval'
            ? 'TAKE A BREAK'
            : kind === 'hourly'
              ? 'ON THE HOUR'
              : 'ALARM',
      tagBgColor: '#FF5B1C',
      tagFgColor: '#FFFFFF',
    };
    onUpdateConfig((c) => ({
      ...c,
      alerts: {
        ...c.alerts,
        reminders: [base, ...(c.alerts.reminders ?? [])],
      },
    }));
    setExpandedRuleId(id);
  };

  const updateReminder = (
    ruleId: string,
    updater: (prev: ReminderRuleConfig) => ReminderRuleConfig,
  ) => {
    onUpdateConfig((c) => ({
      ...c,
      alerts: {
        ...c.alerts,
        reminders: (c.alerts.reminders ?? []).map((r) => (r.id === ruleId ? updater(r) : r)),
      },
    }));
  };

  const deleteReminder = (ruleId: string) => {
    onUpdateConfig((c) => ({
      ...c,
      alerts: {
        ...c.alerts,
        reminders: (c.alerts.reminders ?? []).filter((r) => r.id !== ruleId),
      },
    }));
    if (expandedRuleId === ruleId) setExpandedRuleId(null);
  };

  const handleTestReminder = async (rule: ReminderRuleConfig) => {
    if (!summary.deviceConnected) {
      const resolved = resolveSoundForBrowser(rule.soundId, customPresets, rule.soundRepeat);
      if (resolved) {
        previewBuzzerInBrowser(resolved.repeat, resolved.steps);
        flashRuleMsg(`未连接设备，已在电脑试听「${rule.name}」音效`);
      } else {
        flashRuleMsg('当前未连接设备（该提醒为无声视觉模式）');
      }
      return;
    }
    try {
      await testReminderRule(rule);
      flashRuleMsg(`已在实机试触发「${rule.name}」（持续 ${rule.displaySeconds} 秒）`);
    } catch (e) {
      flashRuleMsg(`试触发失败: ${String(e)}`);
    }
  };

  // --- 蜂鸣器调音台逻辑 ---
  const singleDurationMs = labSteps.reduce((acc, s) => acc + Math.max(0, s.durationMs), 0);
  const totalDurationMs = singleDurationMs * labRepeat;
  const overLimit = totalDurationMs > 15000;

  const updateLabStep = (idx: number, patch: Partial<BuzzerStepConfig>) => {
    setLabSteps((prev) => prev.map((s, i) => (i === idx ? { ...s, ...patch } : s)));
  };

  const handleLabBrowserPreview = () => {
    const ok = previewBuzzerInBrowser(labRepeat, labSteps);
    setLabMsg(
      ok
        ? `电脑试听中（${labSteps.length} 步 × ${labRepeat} 次，总计 ${totalDurationMs} ms）`
        : '当前环境不支持 Web Audio 试听',
    );
  };

  const handleLabDevicePlay = async () => {
    if (overLimit) {
      setLabMsg('累计时长超过固件 15,000 ms 上限，请缩短时长或减少循环次数');
      return;
    }
    setLabBusy(true);
    setLabMsg(null);
    try {
      await playBuzzerSteps(labRepeat, labSteps);
      setLabMsg(`已下发实机蜂鸣器播放（${labSteps.length} 步 × ${labRepeat} 次）`);
    } catch (e) {
      setLabMsg(`实机试播失败: ${String(e)}`);
    } finally {
      setLabBusy(false);
    }
  };

  const handleLabStop = async () => {
    stopBrowserBuzzer();
    if (summary.deviceConnected) {
      try {
        await stopBuzzerNow();
      } catch {
        // ignore
      }
    }
    setLabMsg('已静音停止');
  };

  const handleSaveCustomPreset = () => {
    const cleanName = labName.trim();
    if (!cleanName) {
      setLabMsg('请先输入自定义音效名称');
      return;
    }
    if (labSteps.length === 0) {
      setLabMsg('请至少保留 1 个音序步骤');
      return;
    }
    if (overLimit) {
      setLabMsg('总时长超过 15,000 ms 上限，请调整后再保存');
      return;
    }

    const targetId = labEditingId ?? `custom-${Date.now().toString(36)}`;
    const nextPreset: CustomBuzzerPreset = {
      id: targetId,
      name: cleanName,
      repeat: Math.max(1, Math.min(5, labRepeat)),
      steps: labSteps.map((s) => ({ ...s })),
    };

    onUpdateConfig((c) => {
      const list = c.alerts.customPresets ?? [];
      const exists = list.some((p) => p.id === targetId);
      return {
        ...c,
        alerts: {
          ...c.alerts,
          customPresets: exists
            ? list.map((p) => (p.id === targetId ? nextPreset : p))
            : [...list, nextPreset],
        },
      };
    });
    setLabEditingId(targetId);
    setLabMsg(`已保存自定义音效「${cleanName}」，可在上方提醒与 Agent 状态中选用`);
  };

  const handleDeleteCustomPreset = (presetId: string) => {
    onUpdateConfig((c) => ({
      ...c,
      alerts: {
        ...c.alerts,
        customPresets: (c.alerts.customPresets ?? []).filter((p) => p.id !== presetId),
      },
    }));
    if (labEditingId === presetId) {
      setLabEditingId(null);
    }
  };

  const renderSoundOptions = () => (
    <>
      <option value="">无音效（仅视觉显示）</option>
      <optgroup label="预置音效（Studio 同款）">
        {BUILTIN_BUZZER_PRESETS.map((p) => (
          <option key={p.id} value={p.id}>
            {p.name}
          </option>
        ))}
      </optgroup>
      {customPresets.length > 0 && (
        <optgroup label="自定义保存音效">
          {customPresets.map((p) => (
            <option key={p.id} value={p.id}>
              ★ {p.name}
            </option>
          ))}
        </optgroup>
      )}
    </>
  );

  return (
    <div className="flex flex-col gap-3.5">
      {/* 1. 全局提醒开关 */}
      <section className="mica-card flex flex-col gap-3.5 rounded-[14px] p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-8 w-8 items-center justify-center rounded-[10px] bg-[#ff5b1c]/12 text-[#ff5b1c]">
              <Bell className="h-4 w-4" />
            </div>
            <div>
              <div className="text-[13.5px] font-semibold text-slate-900">
                提醒与蜂鸣器总开关
              </div>
              <p className="text-[11.5px] text-slate-500">
                统一控制下方多功能闹钟提醒与 Agent 页面各状态单独配置的提示音（夜间静音已移至「硬件设置 → 夜间控制」）
              </p>
            </div>
          </div>

          <ToggleSwitch
            checked={config.alerts.enabled}
            ariaLabel="启用提醒与蜂鸣器"
            onChange={(val) =>
              onUpdateConfig((c) => ({ ...c, alerts: { ...c.alerts, enabled: val } }))
            }
          />
        </div>
      </section>

      {/* 2. 多功能闹钟与提醒（计时 / 定时 / 整点） */}
      <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <AlarmClock className="h-4 w-4 text-[#ff5b1c]" />
            <span className="text-[13.5px] font-semibold text-slate-900">
              多功能闹钟与提醒
            </span>
            <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[10.5px] text-slate-600">
              {reminders.length}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => addReminder('timer_once')}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-800"
            >
              <Timer className="h-3.5 w-3.5 text-sky-600" />
              + 一次性计时
            </button>
            <button
              type="button"
              onClick={() => addReminder('timer_interval')}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-800"
            >
              <Repeat className="h-3.5 w-3.5 text-emerald-600" />
              + 循环计时
            </button>
            <button
              type="button"
              onClick={() => addReminder('schedule_daily')}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-800"
            >
              <AlarmClock className="h-3.5 w-3.5 text-[#ff5b1c]" />
              + 每天定时
            </button>
            <button
              type="button"
              onClick={() => addReminder('schedule_once')}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-800"
            >
              <Clock className="h-3.5 w-3.5 text-amber-600" />
              + 单次定时
            </button>
            <button
              type="button"
              onClick={() => addReminder('hourly')}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-800"
            >
              <Bell className="h-3.5 w-3.5 text-purple-600" />
              + 整点报时
            </button>
          </div>
        </div>

        {ruleFeedback && (
          <div className="rounded-[9px] bg-emerald-500/10 px-3 py-1.5 text-[11.5px] font-medium text-emerald-800">
            {ruleFeedback}
          </div>
        )}

        {reminders.length === 0 ? (
          <div className="rounded-[10px] border border-dashed border-black/10 bg-white/50 px-4 py-6 text-center text-[12px] text-slate-500">
            尚未添加闹钟或计时提醒。点击上方按钮即可创建一次性计时、每 X 分钟循环提醒、每日/单次定时闹钟或整点报时。
          </div>
        ) : (
          <div className="flex flex-col gap-2">
            {reminders.map((rule) => {
              const meta = REMINDER_KIND_META[rule.kind] ?? REMINDER_KIND_META.timer_once;
              const isExpanded = expandedRuleId === rule.id;
              const rt = runtimeMap[rule.id];
              const isTimer = rule.kind === 'timer_once' || rule.kind === 'timer_interval';
              const pad2 = (n: number) => String(n).padStart(2, '0');

              const scheduleText =
                rule.kind === 'timer_once'
                  ? `倒计时 ${rule.intervalMinutes} 分钟`
                  : rule.kind === 'timer_interval'
                    ? `每 ${rule.intervalMinutes} 分钟重复`
                    : rule.kind === 'schedule_daily'
                      ? `每天 ${pad2(rule.hour)}:${pad2(rule.minute)}`
                      : rule.kind === 'schedule_once'
                        ? `${rule.onceDate || '今天'} ${pad2(rule.hour)}:${pad2(rule.minute)}`
                        : `整点 ${pad2(rule.hourlyStartHour)}:00–${pad2(rule.hourlyEndHour)}:00`;

              const normSound = normalizeLegacySoundId(rule.soundId);

              return (
                <div
                  key={rule.id}
                  className="rounded-[11px] border border-black/[0.07] bg-white/75 transition"
                >
                  {/* 卡片头部概览 */}
                  <div className="flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <ToggleSwitch
                        checked={rule.enabled}
                        ariaLabel={`启用 ${rule.name}`}
                        onChange={(val) =>
                          updateReminder(rule.id, (r) => ({ ...r, enabled: val }))
                        }
                      />
                      <span
                        className={`rounded-full px-2 py-0.5 text-[10.5px] font-medium ${meta.badgeCls}`}
                      >
                        {meta.short}
                      </span>
                      <span className="text-[13px] font-semibold text-slate-900">
                        {rule.name}
                      </span>
                      <span className="font-mono-num text-[11.5px] text-slate-500">
                        {scheduleText}
                      </span>
                      {isTimer && rule.enabled && rt?.remainingSeconds !== null && rt?.remainingSeconds !== undefined && (
                        <span className="rounded-full bg-[#ff5b1c]/12 px-2 py-0.5 font-mono-num text-[11px] font-semibold text-[#d94a12]">
                          剩余 {formatCountdown(rt.remainingSeconds)}
                        </span>
                      )}
                    </div>

                    <div className="flex items-center gap-1.5">
                      <span className="hidden items-center gap-1 text-[11px] text-slate-400 sm:inline-flex">
                        {normSound ? (
                          <>
                            <Volume2 className="h-3 w-3" />
                            {getSoundDisplayName(normSound)} ×{rule.soundRepeat}
                          </>
                        ) : (
                          <>
                            <VolumeX className="h-3 w-3" />
                            仅视觉
                          </>
                        )}
                      </span>

                      {isTimer && (
                        <button
                          type="button"
                          title="重置倒计时起点"
                          onClick={() => {
                            void resetReminderTimer(rule.id, rule.intervalMinutes);
                            flashRuleMsg(`已重置「${rule.name}」倒计时`);
                          }}
                          className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] text-slate-700"
                        >
                          <RotateCcw className="h-3 w-3" />
                          重置
                        </button>
                      )}

                      <button
                        type="button"
                        title="立即在设备试触发一次（音效 + 表情 + 临时胶囊）"
                        onClick={() => void handleTestReminder(rule)}
                        className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] font-medium text-[#ff5b1c]"
                      >
                        <Play className="h-3 w-3 fill-current" />
                        测试
                      </button>

                      <button
                        type="button"
                        onClick={() => setExpandedRuleId(isExpanded ? null : rule.id)}
                        className="mica-btn inline-flex cursor-pointer items-center gap-0.5 rounded-[7px] px-2 py-1 text-[11px] text-slate-700"
                      >
                        {isExpanded ? (
                          <>
                            收起 <ChevronUp className="h-3.5 w-3.5" />
                          </>
                        ) : (
                          <>
                            配置 <ChevronDown className="h-3.5 w-3.5" />
                          </>
                        )}
                      </button>

                      <button
                        type="button"
                        title="删除提醒"
                        onClick={() => deleteReminder(rule.id)}
                        className="cursor-pointer rounded-[7px] p-1 text-slate-400 hover:bg-red-50 hover:text-red-600"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>

                  {/* 展开的详细配置区（2 行 12 栅格对齐：4 | 3 | 5，空间紧凑平衡） */}
                  {isExpanded && (
                    <div className="flex flex-col gap-3 border-t border-black/[0.06] bg-black/[0.02] px-4 py-3.5">
                      {/* 第一行：名称 (4) | 触发模式 (3) | 蜂鸣音效 (5) */}
                      <div className="grid grid-cols-1 items-end gap-3 sm:grid-cols-12">
                        <div className="flex flex-col gap-1.5 sm:col-span-4">
                          <div className="flex h-5 items-center">
                            <label className="text-[11.5px] font-medium text-slate-600">名称</label>
                          </div>
                          <input
                            type="text"
                            value={rule.name}
                            onChange={(e) =>
                              updateReminder(rule.id, (r) => ({ ...r, name: e.target.value }))
                            }
                            className="mica-btn w-full rounded-[8px] px-2.5 py-1.5 text-[12px] text-slate-900 outline-none"
                          />
                        </div>

                        <div className="flex flex-col gap-1.5 sm:col-span-3">
                          <div className="flex h-5 items-center">
                            <label className="text-[11.5px] font-medium text-slate-600">
                              触发模式
                            </label>
                          </div>
                          <select
                            value={rule.kind}
                            onChange={(e) =>
                              updateReminder(rule.id, (r) => ({
                                ...r,
                                kind: e.target.value as ReminderKind,
                              }))
                            }
                            className="mica-btn w-full rounded-[8px] px-2 py-1.5 text-[12px] text-slate-900 outline-none"
                          >
                            <option value="timer_once">一次性计时</option>
                            <option value="timer_interval">循环计时</option>
                            <option value="schedule_daily">每天定时</option>
                            <option value="schedule_once">单次定时</option>
                            <option value="hourly">整点报时</option>
                          </select>
                        </div>

                        <div className="flex flex-col gap-1.5 sm:col-span-5">
                          <div className="flex h-5 items-center justify-between gap-2">
                            <label className="text-[11.5px] font-medium text-slate-600">
                              蜂鸣音效
                            </label>
                            {normSound && (
                              <div className="flex items-center gap-1">
                                <span className="text-[10.5px] text-slate-400">重复</span>
                                <input
                                  type="number"
                                  min={1}
                                  max={5}
                                  value={rule.soundRepeat}
                                  onChange={(e) =>
                                    updateReminder(rule.id, (r) => ({
                                      ...r,
                                      soundRepeat: Math.max(
                                        1,
                                        Math.min(5, Number(e.target.value) || 1),
                                      ),
                                    }))
                                  }
                                  className="mica-btn h-5 w-10 rounded-[6px] px-1 text-center font-mono-num text-[11px] outline-none"
                                />
                                <span className="text-[10.5px] text-slate-400">次</span>
                                <button
                                  type="button"
                                  onClick={() => void handleTestSoundId(normSound, rule.soundRepeat)}
                                  className="mica-btn inline-flex h-5 cursor-pointer items-center gap-1 rounded-[6px] px-1.5 text-[10.5px] text-slate-700"
                                >
                                  <Play className="h-2.5 w-2.5 fill-current" />
                                  试听
                                </button>
                              </div>
                            )}
                          </div>
                          <select
                            value={normSound}
                            onChange={(e) =>
                              updateReminder(rule.id, (r) => ({
                                ...r,
                                soundId: e.target.value || null,
                              }))
                            }
                            className="mica-btn w-full rounded-[8px] px-2.5 py-1.5 text-[12px] text-slate-900 outline-none"
                          >
                            {renderSoundOptions()}
                          </select>
                        </div>
                      </div>

                      {/* 第二行：时间参数 (4) | 展示时长 (3) | 提醒内容 (5) */}
                      <div className="grid grid-cols-1 items-end gap-3 sm:grid-cols-12">
                        {/* 模式专属时间参数 */}
                        {isTimer && (
                          <div className="flex flex-col gap-1.5 sm:col-span-4">
                            <label className="text-[11.5px] font-medium text-slate-600">
                              {rule.kind === 'timer_once' ? '计时时长' : '循环间隔'}
                            </label>
                            <div className="relative flex items-center">
                              <input
                                type="number"
                                min={1}
                                max={1440}
                                value={rule.intervalMinutes}
                                onChange={(e) =>
                                  updateReminder(rule.id, (r) => ({
                                    ...r,
                                    intervalMinutes: Math.max(
                                      1,
                                      Math.min(1440, Number(e.target.value) || 1),
                                    ),
                                  }))
                                }
                                className="mica-btn w-full rounded-[8px] py-1.5 pl-2.5 pr-11 font-mono-num text-[12px] text-slate-900 outline-none"
                              />
                              <span className="pointer-events-none absolute right-2.5 text-[11px] text-slate-400">
                                分钟
                              </span>
                            </div>
                          </div>
                        )}

                        {(rule.kind === 'schedule_daily' || rule.kind === 'schedule_once') && (
                          <div
                            className={`flex flex-col gap-1.5 ${
                              rule.kind === 'schedule_once' ? 'sm:col-span-5' : 'sm:col-span-4'
                            }`}
                          >
                            <label className="text-[11.5px] font-medium text-slate-600">
                              {rule.kind === 'schedule_once' ? '触发日期与时间' : '每天触发时间'}
                            </label>
                            <div className="flex items-center gap-1.5">
                              {rule.kind === 'schedule_once' && (
                                <input
                                  type="date"
                                  value={rule.onceDate ?? todayDateString()}
                                  onChange={(e) =>
                                    updateReminder(rule.id, (r) => ({
                                      ...r,
                                      onceDate: e.target.value || null,
                                    }))
                                  }
                                  className="mica-btn min-w-[122px] flex-1 rounded-[8px] px-2 py-1.5 font-mono-num text-[11.5px] text-slate-900 outline-none"
                                />
                              )}
                              <div
                                className={`flex items-center gap-1 ${
                                  rule.kind === 'schedule_once' ? 'shrink-0' : 'flex-1'
                                }`}
                              >
                                <input
                                  type="number"
                                  min={0}
                                  max={23}
                                  value={rule.hour}
                                  onChange={(e) =>
                                    updateReminder(rule.id, (r) => ({
                                      ...r,
                                      hour: Math.max(0, Math.min(23, Number(e.target.value) || 0)),
                                    }))
                                  }
                                  className={`mica-btn rounded-[8px] px-1 py-1.5 text-center font-mono-num text-[12px] text-slate-900 outline-none ${
                                    rule.kind === 'schedule_once' ? 'w-11' : 'w-full'
                                  }`}
                                />
                                <span className="font-mono-num text-[12px] text-slate-400">:</span>
                                <input
                                  type="number"
                                  min={0}
                                  max={59}
                                  value={rule.minute}
                                  onChange={(e) =>
                                    updateReminder(rule.id, (r) => ({
                                      ...r,
                                      minute: Math.max(
                                        0,
                                        Math.min(59, Number(e.target.value) || 0),
                                      ),
                                    }))
                                  }
                                  className={`mica-btn rounded-[8px] px-1 py-1.5 text-center font-mono-num text-[12px] text-slate-900 outline-none ${
                                    rule.kind === 'schedule_once' ? 'w-11' : 'w-full'
                                  }`}
                                />
                              </div>
                            </div>
                          </div>
                        )}

                        {rule.kind === 'hourly' && (
                          <div className="flex flex-col gap-1.5 sm:col-span-4">
                            <label className="text-[11.5px] font-medium text-slate-600">
                              报时时段
                            </label>
                            <div className="flex items-center gap-1">
                              <div className="relative flex flex-1 items-center">
                                <input
                                  type="number"
                                  min={0}
                                  max={23}
                                  value={rule.hourlyStartHour}
                                  onChange={(e) =>
                                    updateReminder(rule.id, (r) => ({
                                      ...r,
                                      hourlyStartHour: Math.max(
                                        0,
                                        Math.min(23, Number(e.target.value) || 0),
                                      ),
                                    }))
                                  }
                                  className="mica-btn w-full rounded-[8px] py-1.5 pl-2 pr-8 font-mono-num text-[12px] text-slate-900 outline-none"
                                />
                                <span className="pointer-events-none absolute right-1.5 text-[10.5px] text-slate-400">
                                  :00
                                </span>
                              </div>
                              <span className="text-[11px] text-slate-400">至</span>
                              <div className="relative flex flex-1 items-center">
                                <input
                                  type="number"
                                  min={0}
                                  max={23}
                                  value={rule.hourlyEndHour}
                                  onChange={(e) =>
                                    updateReminder(rule.id, (r) => ({
                                      ...r,
                                      hourlyEndHour: Math.max(
                                        0,
                                        Math.min(23, Number(e.target.value) || 0),
                                      ),
                                    }))
                                  }
                                  className="mica-btn w-full rounded-[8px] py-1.5 pl-2 pr-8 font-mono-num text-[12px] text-slate-900 outline-none"
                                />
                                <span className="pointer-events-none absolute right-1.5 text-[10.5px] text-slate-400">
                                  :00
                                </span>
                              </div>
                            </div>
                          </div>
                        )}

                        <div
                          className={`flex flex-col gap-1.5 ${
                            rule.kind === 'schedule_once' ? 'sm:col-span-2' : 'sm:col-span-3'
                          }`}
                        >
                          <div className="flex items-center justify-between">
                            <label className="text-[11.5px] font-medium text-slate-600">
                              展示时长
                            </label>
                            {rule.kind !== 'schedule_once' && (
                              <span className="text-[10px] text-slate-400">表情/胶囊</span>
                            )}
                          </div>
                          <div className="relative flex items-center">
                            <input
                              type="number"
                              min={3}
                              max={60}
                              value={rule.displaySeconds}
                              onChange={(e) =>
                                updateReminder(rule.id, (r) => ({
                                  ...r,
                                  displaySeconds: Math.max(
                                    3,
                                    Math.min(60, Number(e.target.value) || 10),
                                  ),
                                }))
                              }
                              className="mica-btn w-full rounded-[8px] py-1.5 pl-2.5 pr-7 font-mono-num text-[12px] text-slate-900 outline-none"
                            />
                            <span className="pointer-events-none absolute right-2 text-[11px] text-slate-400">
                              秒
                            </span>
                          </div>
                        </div>

                        {/* 提醒内容（原临时胶囊） */}
                        <div className="flex flex-col gap-1.5 sm:col-span-5">
                          <div className="flex items-center justify-between gap-2">
                            <label className="text-[11.5px] font-medium text-slate-600">
                              提醒内容
                            </label>
                            {rule.tagText ? (
                              <span
                                className="max-w-[140px] truncate rounded-full px-2 py-0.2 font-mono-num text-[10.5px] font-bold shadow-xs"
                                style={{
                                  backgroundColor: rule.tagBgColor ?? '#FF5B1C',
                                  color: rule.tagFgColor ?? '#FFFFFF',
                                }}
                              >
                                {rule.tagText}
                              </span>
                            ) : (
                              <span className="text-[10px] text-slate-400">留空不显示胶囊</span>
                            )}
                          </div>
                          <div className="flex items-center gap-1.5">
                            <input
                              type="text"
                              value={rule.tagText ?? ''}
                              placeholder={
                                fontCharset?.supportsUtf8AndCustomAgent
                                  ? '1–40 B（支持本机中英文/符号）'
                                  : '1-40 位 ASCII'
                              }
                              onChange={(e) =>
                                updateReminder(rule.id, (r) => ({
                                  ...r,
                                  tagText:
                                    filterTextByFontCharset(
                                      e.target.value,
                                      fontCharset?.labelFont ?? null,
                                      Boolean(fontCharset?.supportsUtf8AndCustomAgent),
                                      40,
                                    ).value || null,
                                }))
                              }
                              className="mica-btn min-w-0 flex-1 rounded-[8px] px-2.5 py-1.5 font-mono-num text-[12px] text-slate-900 outline-none"
                            />
                            <label
                              title="胶囊底色"
                              className="mica-btn flex shrink-0 cursor-pointer items-center gap-1.5 rounded-[8px] px-2 py-1.5 text-[11px] text-slate-600"
                            >
                              <span>底</span>
                              <span
                                className="h-3.5 w-3.5 rounded-full border border-black/15 shadow-2xs"
                                style={{ backgroundColor: rule.tagBgColor ?? '#FF5B1C' }}
                              />
                              <input
                                type="color"
                                value={rule.tagBgColor ?? '#FF5B1C'}
                                onChange={(e) =>
                                  updateReminder(rule.id, (r) => ({
                                    ...r,
                                    tagBgColor: e.target.value.toUpperCase(),
                                  }))
                                }
                                className="sr-only"
                              />
                            </label>
                            <label
                              title="胶囊字色"
                              className="mica-btn flex shrink-0 cursor-pointer items-center gap-1.5 rounded-[8px] px-2 py-1.5 text-[11px] text-slate-600"
                            >
                              <span>字</span>
                              <span
                                className="h-3.5 w-3.5 rounded-full border border-black/15 shadow-2xs"
                                style={{ backgroundColor: rule.tagFgColor ?? '#FFFFFF' }}
                              />
                              <input
                                type="color"
                                value={rule.tagFgColor ?? '#FFFFFF'}
                                onChange={(e) =>
                                  updateReminder(rule.id, (r) => ({
                                    ...r,
                                    tagFgColor: e.target.value.toUpperCase(),
                                  }))
                                }
                                className="sr-only"
                              />
                            </label>
                          </div>
                        </div>
                      </div>

                      {/* 3. 触发时播放的表情/图片播放列表（可视化拖拽） */}
                      <div className="border-t border-black/[0.06] pt-3">
                        <FacePlaylistEditor
                          compact
                          title="触发时播放的表情 / 图片列表"
                          contextSubtitle={`提醒「${rule.name}」· 触发时临时播放，不写设备 Flash`}
                          emptyHint="未指定（触发时不切换表情）。点击「+ 添加」可选取设备已保存图片/GIF 或内置表情，也支持无音效纯视觉提醒。"
                          faceIds={rule.faceIds ?? []}
                          onChange={(nextIds) =>
                            updateReminder(rule.id, (r) => ({ ...r, faceIds: nextIds }))
                          }
                          deviceConnected={summary.deviceConnected}
                          hwFaces={hwFaces}
                          hwFacesLoading={hwFacesLoading}
                          onRefreshHwFaces={handleRefreshHwFaces}
                        />
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>

      {/* 3. 蜂鸣器调音台（参考 peekbit-studio，支持保存自定义音效） */}
      <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Volume2 className="h-4 w-4 text-[#ff5b1c]" />
            <span className="text-[13.5px] font-semibold text-slate-900">蜂鸣器调音台</span>
            <span className="font-mono-num text-[11px] text-slate-400">
              0x57 BUZZER_PLAY · 保存后可供提醒与 Agent 状态选用
            </span>
          </div>
          <span
            className={`font-mono-num text-[11.5px] font-medium ${
              overLimit ? 'text-red-600' : 'text-slate-500'
            }`}
          >
            {labSteps.length}/16 步 · {totalDurationMs}/15000 ms
          </span>
        </div>

        {/* 预置音效快捷载入 */}
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="text-[11.5px] text-slate-500">预置模板：</span>
          {BUILTIN_BUZZER_PRESETS.map((preset) => (
            <button
              key={preset.id}
              type="button"
              onClick={() => {
                setLabEditingId(null);
                setLabName(`${preset.name} (自定义)`);
                setLabRepeat(preset.repeat);
                setLabSteps(preset.steps.map((s) => ({ ...s })));
                setLabMsg(`已载入预置模板「${preset.name}」`);
              }}
              className="mica-btn cursor-pointer rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 hover:text-[#ff5b1c]"
            >
              {preset.name}
            </button>
          ))}
        </div>

        {/* 已保存的自定义音效列表 */}
        {customPresets.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5 rounded-[10px] bg-black/[0.03] px-3 py-2">
            <span className="text-[11.5px] font-medium text-slate-600">已保存自定义：</span>
            {customPresets.map((preset) => (
              <span
                key={preset.id}
                className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-[11.5px] ${
                  labEditingId === preset.id
                    ? 'border-[#ff5b1c]/50 bg-[#ff5b1c]/10 text-[#d94a12]'
                    : 'border-black/10 bg-white text-slate-700'
                }`}
              >
                <button
                  type="button"
                  onClick={() => {
                    setLabEditingId(preset.id);
                    setLabName(preset.name);
                    setLabRepeat(preset.repeat);
                    setLabSteps(preset.steps.map((s) => ({ ...s })));
                    setLabMsg(`已载入自定义音效「${preset.name}」`);
                  }}
                  className="cursor-pointer font-medium"
                >
                  ★ {preset.name}
                </button>
                <button
                  type="button"
                  title="试听"
                  onClick={() => void handleTestSoundId(preset.id, preset.repeat)}
                  className="cursor-pointer text-slate-400 hover:text-[#ff5b1c]"
                >
                  <Play className="h-2.5 w-2.5 fill-current" />
                </button>
                <button
                  type="button"
                  title="删除自定义音效"
                  onClick={() => handleDeleteCustomPreset(preset.id)}
                  className="cursor-pointer text-slate-400 hover:text-red-500"
                >
                  <Trash2 className="h-2.5 w-2.5" />
                </button>
              </span>
            ))}
          </div>
        )}

        {/* 音序循环与添加步骤 */}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[12px] text-slate-600">名称</span>
            <input
              type="text"
              value={labName}
              onChange={(e) => setLabName(e.target.value)}
              placeholder="输入自定义音效名"
              className="mica-btn w-44 rounded-[7px] px-2.5 py-1 text-[12px] outline-none"
            />
            <span className="text-[12px] text-slate-600">默认循环</span>
            <input
              type="number"
              min={1}
              max={5}
              value={labRepeat}
              onChange={(e) =>
                setLabRepeat(Math.max(1, Math.min(5, Number(e.target.value) || 1)))
              }
              className="mica-btn w-13 rounded-[7px] px-1.5 py-1 text-center font-mono-num text-[12px] outline-none"
            />
            <span className="text-[11.5px] text-slate-500">次</span>
          </div>

          <button
            type="button"
            disabled={labSteps.length >= 16}
            onClick={() => setLabSteps((prev) => [...prev, { ...DEFAULT_BUZZER_STEP }])}
            className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 disabled:opacity-45"
          >
            <Plus className="h-3.5 w-3.5" />
            添加步骤
          </button>
        </div>

        {/* 编曲步骤表 */}
        <div className="flex max-h-52 flex-col gap-1.5 overflow-y-auto pr-1">
          <div className="grid grid-cols-[28px_1fr_1fr_1fr_1fr_28px] gap-2 px-1 text-[11px] text-slate-500">
            <span className="text-center">#</span>
            <span>起始 Hz (0 静音)</span>
            <span>结束 Hz (扫频)</span>
            <span>占空比 (0–500‰)</span>
            <span>时长 (ms)</span>
            <span />
          </div>
          {labSteps.map((step, idx) => (
            <div
              key={idx}
              className="grid grid-cols-[28px_1fr_1fr_1fr_1fr_28px] items-center gap-2"
            >
              <span className="text-center font-mono-num text-[11px] text-slate-400">
                {String(idx + 1).padStart(2, '0')}
              </span>
              <input
                type="number"
                min={0}
                max={20000}
                step={20}
                value={step.startHz}
                onChange={(e) =>
                  updateLabStep(idx, { startHz: Math.max(0, Number(e.target.value) || 0) })
                }
                className="mica-btn rounded-[6px] px-2 py-1 font-mono-num text-[12px] outline-none"
              />
              <input
                type="number"
                min={0}
                max={20000}
                step={20}
                value={step.endHz}
                onChange={(e) =>
                  updateLabStep(idx, { endHz: Math.max(0, Number(e.target.value) || 0) })
                }
                className="mica-btn rounded-[6px] px-2 py-1 font-mono-num text-[12px] outline-none"
              />
              <input
                type="number"
                min={0}
                max={500}
                step={20}
                value={step.dutyPermille}
                onChange={(e) =>
                  updateLabStep(idx, {
                    dutyPermille: Math.max(0, Math.min(500, Number(e.target.value) || 0)),
                  })
                }
                className="mica-btn rounded-[6px] px-2 py-1 font-mono-num text-[12px] outline-none"
              />
              <input
                type="number"
                min={10}
                max={5000}
                step={10}
                value={step.durationMs}
                onChange={(e) =>
                  updateLabStep(idx, {
                    durationMs: Math.max(10, Math.min(5000, Number(e.target.value) || 10)),
                  })
                }
                className="mica-btn rounded-[6px] px-2 py-1 font-mono-num text-[12px] outline-none"
              />
              <button
                type="button"
                disabled={labSteps.length <= 1}
                onClick={() => setLabSteps((prev) => prev.filter((_, i) => i !== idx))}
                className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-[6px] text-slate-400 hover:bg-red-50 hover:text-red-500 disabled:opacity-30"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </div>
          ))}
        </div>

        {/* 调音台操作栏 */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-black/[0.06] pt-2.5">
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={handleLabBrowserPreview}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-slate-800"
            >
              <Play className="h-3.5 w-3.5 fill-current" />
              电脑试听
            </button>
            <button
              type="button"
              disabled={!summary.deviceConnected || labBusy || overLimit}
              onClick={() => void handleLabDevicePlay()}
              className="inline-flex cursor-pointer items-center gap-1 rounded-[8px] bg-[#ff5b1c] px-3 py-1.5 text-[12px] font-medium text-white transition hover:bg-[#e54f15] disabled:cursor-not-allowed disabled:opacity-45"
            >
              <Volume2 className="h-3.5 w-3.5" />
              {labBusy ? '发送中…' : '实机试播 (0x57)'}
            </button>
            <button
              type="button"
              onClick={() => void handleLabStop()}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[8px] px-2.5 py-1.5 text-[12px] text-slate-700"
            >
              <Square className="h-3 w-3 fill-current" />
              停止
            </button>
          </div>

          <div className="flex items-center gap-1.5">
            {labEditingId && (
              <button
                type="button"
                onClick={() => {
                  setLabEditingId(null);
                  setLabName(`${labName} 副本`);
                }}
                className="mica-btn cursor-pointer rounded-[8px] px-2.5 py-1.5 text-[11.5px] text-slate-600"
              >
                另存为新建
              </button>
            )}
            <button
              type="button"
              disabled={overLimit}
              onClick={handleSaveCustomPreset}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[8px] border-[#ff5b1c]/35 px-3 py-1.5 text-[12px] font-semibold text-[#d94a12] hover:bg-[#ff5b1c]/[0.06] disabled:opacity-45"
            >
              <Save className="h-3.5 w-3.5" />
              {labEditingId ? '更新自定义音效' : '保存为自定义音效'}
            </button>
          </div>
        </div>

        {labMsg && <div className="text-[11.5px] text-slate-600">{labMsg}</div>}
      </section>
    </div>
  );
}
