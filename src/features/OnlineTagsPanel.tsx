import { useEffect, useRef, useState } from 'react';
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronUp,
  CloudDownload,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  Trash2,
} from 'lucide-react';
import { ColorHexInput } from '../components/ColorHexInput';
import { ToggleSwitch } from '../components/ToggleSwitch';
import { filterTextByFontCharset, validateTextByFontCharset } from '../lib/fontCharset';
import {
  getDeviceFontCharset,
  getOfflineTagsSettings,
  getOnlineTagPreviews,
  getRegistryState,
  previewHomeCanvasImage,
  previewOfflineTagsNow,
  pushOnlineTagsNow,
  saveOfflineTagsSettings,
  syncRegistry,
  testCustomTagScript,
} from '../services/daemonApi';
import type {
  DaemonConfig,
  DaemonRuntimeSummary,
  DeviceFontCharsetInfo,
  OfflineTagsSettings,
  OnlineTagFormat,
  OnlineTagItem,
  OnlineTagKind,
  RegistryState,
  RegistryTagScriptItem,
  TagPreviewResult,
} from '../types/daemon';

/** 明快活泼高饱和配色池（添加新标签时按未使用优先自动分配） */
const TAG_COLOR_PALETTE: Array<{ name: string; bg: string; fg: string }> = [
  { name: '珊瑚红', bg: '#FF4D4F', fg: '#FFFFFF' },
  { name: '活力橙', bg: '#FF6B2B', fg: '#FFFFFF' },
  { name: '晴空蓝', bg: '#1890FF', fg: '#FFFFFF' },
  { name: '翡翠绿', bg: '#16B364', fg: '#FFFFFF' },
  { name: '紫罗兰', bg: '#7C4DFF', fg: '#FFFFFF' },
  { name: '湖水青', bg: '#00B4D8', fg: '#FFFFFF' },
  { name: '樱花粉', bg: '#F43F8E', fg: '#FFFFFF' },
  { name: '柠檬黄', bg: '#FACC15', fg: '#18181B' },
];

const FAST_REFRESH_PRESETS = [
  { label: '100ms', ms: 100 },
  { label: '500ms', ms: 500 },
  { label: '1s', ms: 1000 },
  { label: '2s', ms: 2000 },
  { label: '5s', ms: 5000 },
  { label: '10s', ms: 10000 },
];

const SCRIPT_INTERVAL_PRESETS = [
  { label: '30s', sec: 30 },
  { label: '1m', sec: 60 },
  { label: '5m', sec: 300 },
  { label: '15m', sec: 900 },
  { label: '1h', sec: 3600 },
];

const DEFAULT_DEEPSEEK_SCRIPT = `// PeekBit 自定义脚本示例：获取 DeepSeek 账户余额
// --------------------------------------------------
// 使用说明：
// 1. 将下方 API_KEY 替换为你自己的 DeepSeek API Key
// 2. 支持的内置请求方法（超时 5 秒，自动解析 JSON 响应）：
//    - http.get(url, headers?)        -> 返回 { status, ok, text, json }
//    - http.post(url, body, headers?) -> body 可为对象或字符串
//    - http.request({ method, url, headers?, body? })
// 3. 用 return 返回要显示的核心文本（前后缀可在上方单独设置）
// 4. 修改后点击「测试运行」立即验证，后台会按设定间隔定时刷新
// --------------------------------------------------

const API_KEY = "sk-请替换为你的DeepSeek_API_Key";

if (!API_KEY || API_KEY.includes("请替换")) {
  throw new Error("请先在脚本中填入你的 DeepSeek API Key");
}

const res = http.get("https://api.deepseek.com/user/balance", {
  Authorization: "Bearer " + API_KEY,
  Accept: "application/json",
});

if (!res.ok) {
  throw new Error("接口返回 HTTP " + res.status);
}

const infos = (res.json && res.json.balance_infos) || [];
const item = infos.find((x) => x.currency === "CNY") || infos[0];
if (!item || item.total_balance === undefined) {
  throw new Error("未找到余额字段");
}

return String(item.total_balance);`;

const LOCAL_OFFLINE_META = [
  { tagId: 1, name: '日期', sample: '12/02', factoryBg: '#E73831', factoryFg: '#FFFFFF' },
  { tagId: 2, name: '星期', sample: '周二', factoryBg: '#18AA5A', factoryFg: '#FFFFFF' },
  { tagId: 3, name: '农历', sample: '农历十月', factoryBg: '#219AFF', factoryFg: '#FFFFFF' },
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
  date: { label: '日期', group: '设备内置', hint: '由设备直接显示（如 12/02）' },
  week: { label: '星期', group: '设备内置', hint: '由设备直接显示（如 周二）' },
  lunar: { label: '农历', group: '设备内置', hint: '由设备直接显示中文农历' },
  ip: { label: '局域网 IP', group: '电脑信息', hint: '自动读取电脑局域网 IP（自动忽略代理虚拟网卡）' },
  net: {
    label: '实时网速',
    group: '电脑信息',
    hint: '支持下载/上传单独显示或自动切换最快项，并自定义前后缀',
  },
  sys_load: {
    label: '硬件性能',
    group: '电脑信息',
    hint: '支持 CPU / RAM 单独或组合显示，并自定义 % 与前后缀',
  },
  weather: {
    label: '城市天气',
    group: '在线数据',
    paramLabel: '城市名称',
    paramPlaceholder: '如：Shanghai / Beijing / 杭州',
    defaultParam: 'Shanghai',
    hint: '免费实时天气数据（每 15 分钟自动更新）',
  },
  bilibili: {
    label: 'B 站粉丝数',
    group: '在线数据',
    paramLabel: 'UP 主 UID',
    paramPlaceholder: '输入纯数字 UID（如 946974）',
    defaultParam: '',
    hint: '实时获取 B 站 UP 主粉丝数（每 5 分钟自动更新）',
  },
  github: {
    label: 'GitHub',
    group: '在线数据',
    paramLabel: '仓库链接 / 用户名',
    paramPlaceholder: '如：https://github.com/tauri-apps/tauri 或 torvalds',
    defaultParam: '',
    hint: '粘贴完整仓库链接或 owner/repo 获取 Stars，填用户名获取 Followers',
  },
  custom: {
    label: '自定义文本',
    group: '自定义',
    paramLabel: '自定义文本（最多 40 字节）',
    paramPlaceholder: '如：晴 26℃ 或 KEEP SHIPPING',
    defaultParam: 'PEEKBIT',
    hint: '支持固定文本，或编写脚本定时获取在线数据（如 DeepSeek 余额）',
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
  viewMode: 'offline' | 'online';
  config: DaemonConfig;
  summary: DaemonRuntimeSummary;
  onUpdateConfig: (updater: (prev: DaemonConfig) => DaemonConfig) => void;
}

export function OnlineTagsPanel({
  viewMode,
  config,
  summary,
  onUpdateConfig,
}: OnlineTagsPanelProps) {
  const tags = config.collectors.onlineTags ?? [];
  const enabled = config.collectors.onlineTagsEnabled ?? true;
  const fastRefreshMs = config.collectors.fastRefreshMs ?? 2000;

  const [expandedId, setExpandedId] = useState<string | null>(() => tags[0]?.id ?? null);
  const [addKind, setAddKind] = useState<OnlineTagKind>('weather');
  const [previews, setPreviews] = useState<Record<string, TagPreviewResult>>({});
  const [pushing, setPushing] = useState(false);
  const [affixError, setAffixError] = useState<Record<string, string>>({});
  // 在线参数输入框本地草稿 + 600ms 防抖（打字零卡顿，停止输入或回车/失焦后才查询）
  const [paramDrafts, setParamDrafts] = useState<Record<string, string>>({});
  const [scriptDrafts, setScriptDrafts] = useState<Record<string, string>>({});
  const [testingScriptId, setTestingScriptId] = useState<string | null>(null);
  const [fontCharset, setFontCharset] = useState<DeviceFontCharsetInfo | null>(null);
  const paramTimersRef = useRef<Record<string, number>>({});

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

  const supportsUtf8 = Boolean(fontCharset?.supportsUtf8AndCustomAgent);
  const supportsBottomCanvas =
    !summary.deviceConnected || Boolean(summary.firmwareCompatibility?.supportsBottomCanvas);
  const supportsOfflineCanvasPersist =
    !summary.deviceConnected ||
    Boolean(summary.firmwareCompatibility?.supportsOfflineCanvasPersist);
  const labelFontEntry = fontCharset?.labelFont ?? null;
  const [pixelPreviewUrl, setPixelPreviewUrl] = useState<string | null>(null);

  useEffect(() => {
    return () => {
      Object.values(paramTimersRef.current).forEach((t) => window.clearTimeout(t));
    };
  }, []);

  // 离线标签（Flash Domain 1）状态
  const [offlineData, setOfflineData] = useState<OfflineTagsSettings>({
    syncedFromDevice: false,
    localTags: LOCAL_OFFLINE_META.map((m) => ({
      tagId: m.tagId,
      enabled: true,
      customColor: false,
      bgColor: m.factoryBg,
      fgColor: m.factoryFg,
    })),
    persistSlots: [
      { slotIndex: 0, tagId: 14, enabled: false, bgColor: '#425963', fgColor: '#FFFFFF', text: '' },
      { slotIndex: 1, tagId: 15, enabled: false, bgColor: '#425963', fgColor: '#FFFFFF', text: '' },
    ],
  });
  const [offlineDirty, setOfflineDirty] = useState(false);
  const [offlineBusy, setOfflineBusy] = useState(false);
  const [offlineFeedback, setOfflineFeedback] = useState<{
    text: string;
    isError?: boolean;
  } | null>(null);

  // 切到离线/在线子页时：立刻推送刷新硬件，且离线页自动从缓存回读真实配置
  useEffect(() => {
    if (viewMode === 'offline') {
      void getOfflineTagsSettings(false).then((data) => {
        setOfflineData(data);
        setOfflineDirty(false);
      });
      if (summary.deviceConnected) {
        void previewOfflineTagsNow().catch(() => {});
        return () => {
          void pushOnlineTagsNow().catch(() => {});
        };
      }
    } else if (summary.deviceConnected) {
      void pushOnlineTagsNow()
        .then(setPreviews)
        .catch(() => {});
    }
  }, [viewMode, summary.deviceConnected]);

  // 1:1 实机像素预览（调用后端 Rust 渲染器经真实 RGB565 量化出图，防抖 180ms）
  useEffect(() => {
    let active = true;
    const timer = window.setTimeout(() => {
      const chips: Array<{ text: string; bgColor: string; fgColor: string }> = [];
      if (viewMode === 'offline') {
        offlineData.localTags.forEach((lt, idx) => {
          if (lt.enabled) {
            chips.push({
              text: LOCAL_OFFLINE_META[idx]?.sample ?? '',
              bgColor: lt.bgColor,
              fgColor: lt.fgColor,
            });
          }
        });
        offlineData.persistSlots.forEach((slot) => {
          if (slot.enabled && slot.text.trim().length > 0) {
            chips.push({
              text: slot.text.trim(),
              bgColor: slot.bgColor,
              fgColor: slot.fgColor,
            });
          }
        });
      } else {
        tags
          .filter((t) => t.enabled)
          .slice(0, 5)
          .forEach((t) => {
            const text =
              previews[t.id]?.text ??
              (t.kind === 'date'
                ? '12/02'
                : t.kind === 'week'
                  ? '周二'
                  : t.kind === 'lunar'
                    ? '农历十月'
                    : t.kind === 'custom'
                      ? t.param || 'PEEKBIT'
                      : TAG_KIND_META[t.kind]?.label ?? t.kind);
            if (text.trim().length > 0) {
              chips.push({
                text: text.trim(),
                bgColor: t.bgColor ?? '#219AFF',
                fgColor: t.fgColor ?? '#FFFFFF',
              });
            }
          });
      }
      void previewHomeCanvasImage(chips)
        .then((url) => {
          if (active) setPixelPreviewUrl(url);
        })
        .catch(() => {});
    }, 180);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [viewMode, offlineData, tags, previews]);

  // 在线标签每 5s 拉取实时预览文本
  useEffect(() => {
    if (viewMode !== 'online') return;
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
  }, [viewMode, tags]);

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

  const updateTagFormat = (
    id: string,
    updater: (prev: OnlineTagFormat) => OnlineTagFormat,
  ) => {
    updateTags((prev) =>
      prev.map((t) => (t.id === id ? { ...t, format: updater(t.format ?? {}) } : t)),
    );
  };

  const handleAffixChange = (
    itemId: string,
    field: 'primaryPrefix' | 'secondaryPrefix' | 'suffix' | 'unitK' | 'unitM' | 'unitG',
    raw: string,
  ) => {
    const errKey = `${itemId}:${field}`;
    const maxBytes = field.startsWith('unit') ? 12 : 18;
    const err = validateTextByFontCharset(
      raw,
      labelFontEntry,
      supportsUtf8,
      maxBytes,
      supportsBottomCanvas,
    );
    if (err) {
      setAffixError((prev) => ({ ...prev, [errKey]: err }));
      return;
    }
    setAffixError((prev) => {
      if (!(errKey in prev)) return prev;
      const next = { ...prev };
      delete next[errKey];
      return next;
    });
    updateTagFormat(itemId, (f) => ({ ...f, [field]: raw }));
  };

  const commitParamNow = (itemId: string, value: string) => {
    const existingTimer = paramTimersRef.current[itemId];
    if (existingTimer) {
      window.clearTimeout(existingTimer);
      delete paramTimersRef.current[itemId];
    }
    updateTags((prev) => prev.map((t) => (t.id === itemId ? { ...t, param: value } : t)));
    setParamDrafts((prev) => {
      if (!(itemId in prev)) return prev;
      const next = { ...prev };
      delete next[itemId];
      return next;
    });
  };

  const handleParamInput = (itemId: string, kind: OnlineTagKind, rawInput: string) => {
    const cleaned =
      kind === 'custom'
        ? filterTextByFontCharset(rawInput, labelFontEntry, supportsUtf8, 40, supportsBottomCanvas)
            .value
        : rawInput.slice(0, 120);
    setParamDrafts((prev) => ({ ...prev, [itemId]: cleaned }));
    const existingTimer = paramTimersRef.current[itemId];
    if (existingTimer) window.clearTimeout(existingTimer);
    paramTimersRef.current[itemId] = window.setTimeout(() => {
      commitParamNow(itemId, cleaned);
    }, 600);
  };

  const [registry, setRegistry] = useState<RegistryState | null>(null);
  const [scriptMarketOpen, setScriptMarketOpen] = useState(false);
  const [scriptSyncing, setScriptSyncing] = useState(false);
  const [scriptSyncHint, setScriptSyncHint] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void getRegistryState()
      .then((res) => {
        if (active) setRegistry(res);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  const handleSyncTagScripts = async () => {
    setScriptSyncing(true);
    setScriptSyncHint(null);
    try {
      const next = await syncRegistry(true);
      setRegistry(next);
      setScriptSyncHint(`已同步脚本库 v${next.manifest.version}（共 ${next.manifest.tagScripts.length} 项）`);
    } catch (e) {
      setScriptSyncHint(`同步失败：${String(e)}`);
    } finally {
      setScriptSyncing(false);
    }
  };

  const handleInstallRegistryScript = (script: RegistryTagScriptItem) => {
    if (tags.length >= MAX_ONLINE_TAGS) return;
    const newId = `tag-script-${script.id}-${Date.now().toString(36)}`;
    const nextItem: OnlineTagItem = {
      id: newId,
      kind: 'custom',
      name: script.name,
      enabled: true,
      bgColor: script.bgColor || '#2563EB',
      fgColor: script.fgColor || '#FFFFFF',
      param: script.name.slice(0, 20),
      format: { mode: 'script' },
      scriptCode: script.scriptCode,
      scriptIntervalSec: script.intervalSec || 300,
    };
    updateTags((prev) => [...prev, nextItem]);
    setExpandedId(newId);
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
      ...(addKind === 'custom'
        ? {
            scriptCode: DEFAULT_DEEPSEEK_SCRIPT,
            scriptIntervalSec: 300,
          }
        : {}),
    };
    updateTags((prev) => [...prev, nextItem]);
    setExpandedId(newId);
  };

  const handleSwitchCustomMode = (item: OnlineTagItem, mode: 'static' | 'script') => {
    updateTags((prev) =>
      prev.map((t) => {
        if (t.id !== item.id) return t;
        const nextFormat: OnlineTagFormat = {
          ...(t.format ?? {}),
          mode,
          ...(mode === 'script' && t.format?.primaryPrefix === undefined
            ? { primaryPrefix: 'DS ¥' }
            : {}),
        };
        return {
          ...t,
          format: nextFormat,
          ...(mode === 'script'
            ? {
                scriptCode: t.scriptCode ?? DEFAULT_DEEPSEEK_SCRIPT,
                scriptIntervalSec: t.scriptIntervalSec ?? 300,
              }
            : {}),
        };
      }),
    );
  };

  const commitScriptCode = (itemId: string, code: string) => {
    updateTags((prev) =>
      prev.map((t) => (t.id === itemId ? { ...t, scriptCode: code } : t)),
    );
    setScriptDrafts((prev) => {
      if (!(itemId in prev)) return prev;
      const next = { ...prev };
      delete next[itemId];
      return next;
    });
  };

  const handleTestScript = async (item: OnlineTagItem) => {
    const code = scriptDrafts[item.id] ?? item.scriptCode ?? DEFAULT_DEEPSEEK_SCRIPT;
    if (item.id in scriptDrafts && scriptDrafts[item.id] !== item.scriptCode) {
      commitScriptCode(item.id, code);
    }
    setTestingScriptId(item.id);
    try {
      const res = await testCustomTagScript({
        tagId: item.id,
        scriptCode: code,
        format: item.format,
        intervalSec: item.scriptIntervalSec ?? 300,
      });
      setPreviews((prev) => ({ ...prev, [item.id]: res }));
    } catch (e) {
      setPreviews((prev) => ({
        ...prev,
        [item.id]: {
          text: prev[item.id]?.text ?? '--',
          statusText: `测试运行失败：${String(e)}`,
          statusTone: 'error',
        },
      }));
    } finally {
      setTestingScriptId(null);
    }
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

  const handleRefreshOffline = async () => {
    setOfflineBusy(true);
    try {
      const fresh = await getOfflineTagsSettings(true);
      setOfflineData(fresh);
      setOfflineDirty(false);
      setOfflineFeedback({
        text: fresh.syncedFromDevice ? '已从设备读取离线标签' : '当前未连接设备',
        isError: !fresh.syncedFromDevice,
      });
    } finally {
      setOfflineBusy(false);
    }
  };

  const handleSaveOffline = async () => {
    setOfflineBusy(true);
    try {
      const saved = await saveOfflineTagsSettings(offlineData);
      setOfflineData(saved);
      setOfflineDirty(false);
      setOfflineFeedback({ text: '离线标签已保存到设备并刷新显示' });
    } catch (e) {
      setOfflineFeedback({ text: `保存失败: ${String(e)}`, isError: true });
    } finally {
      setOfflineBusy(false);
    }
  };

  // ==================== 视图 A：离线标签（设备 Flash Domain 1） ====================
  if (viewMode === 'offline') {
    return (
      <div className="flex flex-col gap-3.5">
        <section className="mica-card flex flex-wrap items-center justify-between gap-3 rounded-[14px] px-4 py-3">
          <div className="flex items-center gap-2 text-[12.5px]">
            <span
              className={`h-2 w-2 rounded-full ${
                summary.deviceConnected && offlineData.syncedFromDevice
                  ? 'bg-[#2fbf71]'
                  : 'bg-[#f5a524]'
              }`}
            />
            <span className="font-medium text-slate-800">
              {!summary.deviceConnected
                ? '未连接设备（连接后自动读取离线标签）'
                : offlineDirty
                  ? '已切至离线标签预览 · 有未保存修改'
                  : '已与设备离线标签同步'}
            </span>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={!summary.deviceConnected || offlineBusy}
              onClick={() => void handleRefreshOffline()}
              className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-slate-700 disabled:opacity-45"
            >
              <RefreshCw className="h-3.5 w-3.5" />
              重新读取
            </button>
            <button
              type="button"
              disabled={!summary.deviceConnected || offlineBusy || !offlineDirty}
              onClick={() => void handleSaveOffline()}
              className="cursor-pointer rounded-[8px] bg-[#ff5b1c] px-3.5 py-1.5 text-[12px] font-medium text-white transition hover:bg-[#e54f15] disabled:cursor-not-allowed disabled:opacity-45"
            >
              {offlineBusy ? '保存中...' : '保存到设备'}
            </button>
          </div>
        </section>

        {offlineFeedback && (
          <div
            className={`rounded-[10px] px-3.5 py-2 text-[12px] ${
              offlineFeedback.isError
                ? 'bg-red-100/80 text-red-700'
                : 'bg-emerald-100/80 text-emerald-800'
            }`}
          >
            {offlineFeedback.text}
          </div>
        )}

        {pixelPreviewUrl && (
          <section className="mica-card flex flex-col gap-1.5 rounded-[14px] px-4 py-3">
            <div className="flex items-center justify-between text-[11.5px]">
              <span className="font-semibold text-slate-700">
                实机 1:1 底栏预览（428×42 RGB565）
              </span>
              <span className="text-slate-400">
                {supportsOfflineCanvasPersist
                  ? 'Flash XIP 持久像素画布 · 离线支持任意文字与 Emoji'
                  : '本地内置字库模式'}
              </span>
            </div>
            <div className="flex items-center justify-center overflow-hidden rounded-[9px] border border-slate-800 bg-black p-1.5">
              <img
                src={pixelPreviewUrl}
                alt="离线底栏实机像素预览"
                className="h-[42px] w-[428px] max-w-full object-contain"
                style={{ imageRendering: 'pixelated' }}
              />
            </div>
          </section>
        )}

        {/* 1. 离线原生标签（日期 / 星期 / 农历） */}
        <section className="mica-card flex flex-col gap-2.5 rounded-[14px] p-4">
          <div>
            <h3 className="text-[14px] font-semibold text-slate-900">
              设备原生离线标签（独立运行时显示）
            </h3>
            <p className="text-[11.5px] text-slate-500">
              未连接电脑或未开启在线接管时，设备将直接显示以下默认标签。
            </p>
          </div>

          <div className="flex flex-col gap-2">
            {offlineData.localTags.map((local, idx) => {
              const meta = LOCAL_OFFLINE_META[idx];
              return (
                <div
                  key={local.tagId}
                  className="mica-pill flex flex-wrap items-center justify-between gap-2.5 rounded-[10px] px-3 py-2"
                >
                  <div className="flex items-center gap-2.5">
                    <span
                      className="inline-flex items-center rounded-full px-2.5 py-0.5 font-mono-num text-[11.5px] font-semibold"
                      style={{ backgroundColor: local.bgColor, color: local.fgColor }}
                    >
                      {meta.sample}
                    </span>
                    <span className="text-[13px] font-medium text-slate-800">{meta.name}</span>
                  </div>

                  <div className="flex items-center gap-2">
                    <div className="flex items-center gap-1.5 text-[11px] text-slate-600">
                      <span>底</span>
                      <ColorHexInput
                        compact
                        pickerAlign="right"
                        value={local.bgColor}
                        onChange={(hex) => {
                          setOfflineData((prev) => ({
                            ...prev,
                            localTags: prev.localTags.map((t) =>
                              t.tagId === local.tagId
                                ? { ...t, customColor: true, bgColor: hex }
                                : t,
                            ),
                          }));
                          setOfflineDirty(true);
                        }}
                      />
                    </div>
                    <div className="flex items-center gap-1.5 text-[11px] text-slate-600">
                      <span>字</span>
                      <ColorHexInput
                        compact
                        pickerAlign="right"
                        value={local.fgColor}
                        onChange={(hex) => {
                          setOfflineData((prev) => ({
                            ...prev,
                            localTags: prev.localTags.map((t) =>
                              t.tagId === local.tagId
                                ? { ...t, customColor: true, fgColor: hex }
                                : t,
                            ),
                          }));
                          setOfflineDirty(true);
                        }}
                      />
                    </div>
                    {local.customColor && (
                      <button
                        type="button"
                        title="恢复出厂默认色"
                        onClick={() => {
                          setOfflineData((prev) => ({
                            ...prev,
                            localTags: prev.localTags.map((t) =>
                              t.tagId === local.tagId
                                ? {
                                    ...t,
                                    customColor: false,
                                    bgColor: meta.factoryBg,
                                    fgColor: meta.factoryFg,
                                  }
                                : t,
                            ),
                          }));
                          setOfflineDirty(true);
                        }}
                        className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                      >
                        <RotateCcw className="h-3.5 w-3.5" />
                      </button>
                    )}
                    <ToggleSwitch
                      checked={local.enabled}
                      ariaLabel={`离线显示${meta.name}`}
                      onChange={(val) => {
                        setOfflineData((prev) => ({
                          ...prev,
                          localTags: prev.localTags.map((t) =>
                            t.tagId === local.tagId ? { ...t, enabled: val } : t,
                          ),
                        }));
                        setOfflineDirty(true);
                      }}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        </section>

        {/* 2. 离线持久化自定义槽 × 2（tag_id 14 / 15） */}
        <section className="mica-card flex flex-col gap-2.5 rounded-[14px] p-4">
          <div>
            <h3 className="text-[14px] font-semibold text-slate-900">
              离线自定义标签（最多 2 个）
            </h3>
            <p className="text-[11.5px] text-slate-500">
              {supportsOfflineCanvasPersist
                ? '通过 Flash XIP 持久像素画布保存，断电或拔掉 USB 后仍可显示任意文字、日韩文与 Emoji（日期/星期/农历由 RTC 自动更新）。'
                : '保存在设备本地，断电或断开电脑后仍可继续显示（升级至新版固件可解锁离线任意文字与 Emoji）。'}
            </p>
          </div>

          <div className="flex flex-col gap-2.5">
            {offlineData.persistSlots.map((slot) => (
              <div
                key={slot.slotIndex}
                className="mica-pill flex flex-col gap-2.5 rounded-[10px] p-3"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="font-mono-num text-[12px] font-semibold text-slate-700">
                      自定义标签 {slot.slotIndex + 1}
                    </span>
                    <span
                      className="inline-flex max-w-[180px] truncate rounded-full px-2.5 py-0.5 font-mono-num text-[11px] font-semibold"
                      style={{ backgroundColor: slot.bgColor, color: slot.fgColor }}
                    >
                      {slot.text || '未设置'}
                    </span>
                  </div>
                  <ToggleSwitch
                    checked={slot.enabled}
                    ariaLabel={`启用离线槽 ${slot.slotIndex + 1}`}
                    onChange={(val) => {
                      setOfflineData((prev) => ({
                        ...prev,
                        persistSlots: prev.persistSlots.map((s) =>
                          s.slotIndex === slot.slotIndex ? { ...s, enabled: val } : s,
                        ),
                      }));
                      setOfflineDirty(true);
                    }}
                  />
                </div>

                <div className="flex flex-wrap items-center gap-2.5">
                  <input
                    type="text"
                    value={slot.text}
                    onChange={(e) => {
                      const clean = filterTextByFontCharset(
                        e.target.value,
                        labelFontEntry,
                        supportsUtf8,
                        40,
                        supportsOfflineCanvasPersist,
                      ).value;
                      setOfflineData((prev) => ({
                        ...prev,
                        persistSlots: prev.persistSlots.map((s) =>
                          s.slotIndex === slot.slotIndex ? { ...s, text: clean } : s,
                        ),
                      }));
                      setOfflineDirty(true);
                    }}
                    placeholder={
                      supportsOfflineCanvasPersist
                        ? '输入标签文字（支持任意文字、符号与 Emoji）'
                        : supportsUtf8
                          ? '输入标签文字（支持中英文/符号）'
                          : '输入标签文字（仅支持英文/数字/符号）'
                    }
                    className="mica-btn min-w-[180px] flex-1 rounded-[8px] px-2.5 py-1 font-mono-num text-[12px] outline-none"
                  />
                  <div className="flex items-center gap-1.5 text-[11px] text-slate-600">
                    <span>底</span>
                    <ColorHexInput
                      compact
                      pickerAlign="right"
                      value={slot.bgColor}
                      onChange={(hex) => {
                        setOfflineData((prev) => ({
                          ...prev,
                          persistSlots: prev.persistSlots.map((s) =>
                            s.slotIndex === slot.slotIndex ? { ...s, bgColor: hex } : s,
                          ),
                        }));
                        setOfflineDirty(true);
                      }}
                    />
                  </div>
                  <div className="flex items-center gap-1.5 text-[11px] text-slate-600">
                    <span>字</span>
                    <ColorHexInput
                      compact
                      pickerAlign="right"
                      value={slot.fgColor}
                      onChange={(hex) => {
                        setOfflineData((prev) => ({
                          ...prev,
                          persistSlots: prev.persistSlots.map((s) =>
                            s.slotIndex === slot.slotIndex ? { ...s, fgColor: hex } : s,
                          ),
                        }));
                        setOfflineDirty(true);
                      }}
                    />
                  </div>
                </div>
              </div>
            ))}
          </div>
        </section>
      </div>
    );
  }

  // ==================== 视图 B：在线标签（手风琴列表，最多 5 项） ====================
  return (
    <div className="flex flex-col gap-3.5">
      {pixelPreviewUrl && (
        <section className="mica-card flex flex-col gap-1.5 rounded-[14px] px-4 py-3">
          <div className="flex items-center justify-between text-[11.5px]">
            <span className="font-semibold text-slate-700">
              实机 1:1 底栏预览（428×42 RGB565）
            </span>
            <span className="text-slate-400">
              {supportsBottomCanvas ? '像素画布模式 · 逐像素对齐屏幕' : '本地字库模拟'}
            </span>
          </div>
          <div className="flex items-center justify-center overflow-hidden rounded-[9px] border border-slate-800 bg-black p-1.5">
            <img
              src={pixelPreviewUrl}
              alt="在线底栏实机像素预览"
              className="h-[42px] w-[428px] max-w-full object-contain"
              style={{ imageRendering: 'pixelated' }}
            />
          </div>
        </section>
      )}

      {/* 顶部在线接管总开关 + 网速/硬件性能刷新率 */}
      <section className="mica-card flex flex-col gap-3 rounded-[14px] px-4 py-3.5">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 text-[14px] font-semibold text-slate-900">
              <span>连接后在线接管底部标签</span>
              <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[11px] font-medium text-slate-600">
                {tags.length} / {MAX_ONLINE_TAGS}
              </span>
            </div>
            <p className="mt-0.5 text-[11.5px] text-slate-500">
              开启后，连接设备时将自动显示下方在线标签；关闭则保持设备自身的离线标签。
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
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-black/[0.05] pt-2.5">
          <span className="text-[12px] font-medium text-slate-700">
            网速 / 硬件性能刷新率
          </span>
          <div className="flex flex-wrap items-center gap-1.5">
            <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
              {FAST_REFRESH_PRESETS.map((p) => (
                <button
                  key={p.ms}
                  type="button"
                  onClick={() =>
                    onUpdateConfig((c) => ({
                      ...c,
                      collectors: { ...c.collectors, fastRefreshMs: p.ms },
                    }))
                  }
                  className={`cursor-pointer rounded-[6px] px-2 py-0.5 font-mono-num text-[11px] font-medium transition ${
                    fastRefreshMs === p.ms
                      ? 'bg-white text-[#ff5b1c] shadow-xs'
                      : 'text-slate-600 hover:text-slate-900'
                  }`}
                >
                  {p.label}
                </button>
              ))}
            </div>
            <input
              type="number"
              min={100}
              max={10000}
              step={100}
              value={fastRefreshMs}
              onChange={(e) => {
                const v = Math.max(100, Math.min(10000, Number(e.target.value) || 100));
                onUpdateConfig((c) => ({
                  ...c,
                  collectors: { ...c.collectors, fastRefreshMs: v },
                }));
              }}
              className="mica-btn w-18 rounded-[7px] px-2 py-0.5 text-center font-mono-num text-[11.5px] outline-none"
            />
            <span className="font-mono-num text-[11px] text-slate-500">ms</span>
          </div>
        </div>
      </section>

      {/* 手风琴列表（最多 5 个） */}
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
            const previewObj = previews[item.id];
            const fmt = item.format ?? {};
            const isCustomScript = item.kind === 'custom' && fmt.mode === 'script';
            const liveText =
              previewObj?.text ??
              (isCustomScript
                ? `${fmt.primaryPrefix ?? ''}--${fmt.suffix ?? ''}`
                : item.param || meta.label);

            return (
              <div
                key={item.id}
                className="mica-card overflow-hidden rounded-[13px] transition-all"
              >
                {/* 折叠头部 */}
                <div className="flex items-center justify-between gap-2.5 px-3.5 py-2.5">
                  <button
                    type="button"
                    onClick={() => setExpandedId(isExpanded ? null : item.id)}
                    className="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 text-left"
                  >
                    <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-black/[0.06] font-mono-num text-[11px] font-semibold text-slate-600">
                      {idx + 1}
                    </span>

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
                      <span className="truncate text-[13px] font-semibold text-slate-900">
                        {item.name?.trim() || meta.label}
                      </span>
                      <span className="ml-2 text-[11px] text-slate-400">
                        {isCustomScript ? 'JS 脚本' : meta.group}
                      </span>
                    </div>
                  </button>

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
                      <span className="font-mono-num text-slate-600">实时输出：{liveText}</span>
                    </div>

                    {/* 在线数据源中文状态反馈（城市天气 / B站 / GitHub） */}
                    {previewObj?.statusText && (
                      <div
                        className={`rounded-[8px] px-3 py-1.5 text-[12px] font-medium ${
                          previewObj.statusTone === 'ok'
                            ? 'bg-emerald-100/80 text-emerald-800'
                            : previewObj.statusTone === 'error'
                              ? 'bg-red-100/80 text-red-700'
                              : 'bg-amber-100/85 text-amber-800'
                        }`}
                      >
                        {previewObj.statusText}
                      </div>
                    )}

                    {/* 局域网 IP（ip）专属配置：前缀留空仅显数字 + 精简模式 */}
                    {item.kind === 'ip' && (
                      <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.05] bg-white/60 p-3">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex items-center gap-2">
                            <span className="text-[12px] font-medium text-slate-700">
                              精简模式（不显示 192.168.）
                            </span>
                            <ToggleSwitch
                              checked={(fmt.mode ?? 'full') === 'compact'}
                              ariaLabel="IP 精简模式"
                              onChange={(v) =>
                                updateTagFormat(item.id, (f) => ({
                                  ...f,
                                  mode: v ? 'compact' : 'full',
                                }))
                              }
                            />
                          </div>
                        </div>
                        <div className="grid grid-cols-2 gap-2.5">
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">
                              自定义前缀（留空仅显示 IP 数字）
                            </label>
                            <input
                              type="text"
                              value={fmt.primaryPrefix ?? 'IP '}
                              onChange={(e) =>
                                handleAffixChange(item.id, 'primaryPrefix', e.target.value)
                              }
                              placeholder="留空不显示前缀"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:primaryPrefix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:primaryPrefix`]}
                              </span>
                            )}
                          </div>
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">自定义后缀（可选）</label>
                            <input
                              type="text"
                              value={fmt.suffix ?? ''}
                              onChange={(e) => handleAffixChange(item.id, 'suffix', e.target.value)}
                              placeholder="留空"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:suffix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:suffix`]}
                              </span>
                            )}
                          </div>
                        </div>
                      </div>
                    )}

                    {/* 城市天气（weather）专属配置：查询城市与显示前缀/单位分离 */}
                    {item.kind === 'weather' && (
                      <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.05] bg-white/60 p-3">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-[12px] font-medium text-slate-700">显示内容</span>
                          <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                            {(
                              [
                                ['temp_cond', '温度 + 天气'],
                                ['temp_only', '仅温度'],
                              ] as const
                            ).map(([m, label]) => (
                              <button
                                key={m}
                                type="button"
                                onClick={() => updateTagFormat(item.id, (f) => ({ ...f, mode: m }))}
                                className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                  (fmt.mode ?? 'temp_cond') === m
                                    ? 'bg-white text-[#ff5b1c] shadow-xs'
                                    : 'text-slate-600'
                                }`}
                              >
                                {label}
                              </button>
                            ))}
                          </div>
                        </div>
                        <div className="grid grid-cols-2 gap-2.5">
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">
                              显示前缀（与查询城市独立）
                            </label>
                            <input
                              type="text"
                              value={fmt.primaryPrefix ?? ''}
                              onChange={(e) =>
                                handleAffixChange(item.id, 'primaryPrefix', e.target.value)
                              }
                              placeholder="如 晴 或 SH 或留空"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:primaryPrefix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:primaryPrefix`]}
                              </span>
                            )}
                          </div>
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">
                              温度单位（默认 ℃）
                            </label>
                            <input
                              type="text"
                              value={fmt.suffix ?? '℃'}
                              onChange={(e) => handleAffixChange(item.id, 'suffix', e.target.value)}
                              placeholder="℃"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:suffix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:suffix`]}
                              </span>
                            )}
                          </div>
                        </div>
                        <p className="text-[10.5px] text-slate-400">
                          支持设备字库内的符号与汉字（如 ℃、℉、晴、阴）；旧版固件仅支持英文与基础符号。
                        </p>
                      </div>
                    )}

                    {/* B站粉丝数 / GitHub 专属配置：前缀 + K/W/完整数字单位 + 后缀 */}
                    {(item.kind === 'bilibili' || item.kind === 'github') && (
                      <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.05] bg-white/60 p-3">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-[12px] font-medium text-slate-700">数字单位</span>
                          <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                            {(
                              [
                                ['k', 'K 千'],
                                ['w', 'W 万'],
                                ['raw', '完整数字'],
                              ] as const
                            ).map(([m, label]) => (
                              <button
                                key={m}
                                type="button"
                                onClick={() => updateTagFormat(item.id, (f) => ({ ...f, mode: m }))}
                                className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                  (fmt.mode ?? 'k') === m
                                    ? 'bg-white text-[#ff5b1c] shadow-xs'
                                    : 'text-slate-600'
                                }`}
                              >
                                {label}
                              </button>
                            ))}
                          </div>
                        </div>
                        <div className="grid grid-cols-2 gap-2.5">
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">
                              自定义前缀（留空仅显示数字）
                            </label>
                            <input
                              type="text"
                              value={
                                fmt.primaryPrefix ?? (item.kind === 'bilibili' ? 'BILI ' : 'GH ')
                              }
                              onChange={(e) =>
                                handleAffixChange(item.id, 'primaryPrefix', e.target.value)
                              }
                              placeholder="留空不显示前缀"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:primaryPrefix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:primaryPrefix`]}
                              </span>
                            )}
                          </div>
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">
                              自定义后缀（如 * 或留空）
                            </label>
                            <input
                              type="text"
                              value={fmt.suffix ?? ''}
                              onChange={(e) => handleAffixChange(item.id, 'suffix', e.target.value)}
                              placeholder="留空"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:suffix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:suffix`]}
                              </span>
                            )}
                          </div>
                        </div>
                      </div>
                    )}

                    {/* 硬件性能（sys_load）专属精细配置 */}
                    {item.kind === 'sys_load' && (
                      <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.05] bg-white/60 p-3">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-[12px] font-medium text-slate-700">显示内容</span>
                          <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                            {(
                              [
                                ['both', 'CPU + RAM'],
                                ['cpu', '仅 CPU'],
                                ['ram', '仅 RAM'],
                                ['rotate', '自动轮换'],
                              ] as const
                            ).map(([m, label]) => (
                              <button
                                key={m}
                                type="button"
                                onClick={() => updateTagFormat(item.id, (f) => ({ ...f, mode: m }))}
                                className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                  (fmt.mode ?? 'both') === m
                                    ? 'bg-white text-[#ff5b1c] shadow-xs'
                                    : 'text-slate-600'
                                }`}
                              >
                                {label}
                              </button>
                            ))}
                          </div>
                        </div>

                        {(fmt.mode ?? 'both') === 'rotate' && (
                          <div className="flex items-center justify-between gap-2 rounded-[8px] bg-black/[0.03] px-2.5 py-1.5">
                            <span className="text-[12px] text-slate-700">
                              CPU / RAM 自动轮换间隔
                            </span>
                            <div className="flex items-center gap-1.5">
                              <input
                                type="number"
                                min={1}
                                max={60}
                                value={fmt.rotateSec ?? 3}
                                onChange={(e) => {
                                  const sec = Math.max(
                                    1,
                                    Math.min(60, Number(e.target.value) || 1),
                                  );
                                  updateTagFormat(item.id, (f) => ({ ...f, rotateSec: sec }));
                                }}
                                className="mica-btn w-16 rounded-[7px] px-2 py-0.5 text-center font-mono-num text-[12px] outline-none"
                              />
                              <span className="text-[11.5px] text-slate-500">秒</span>
                            </div>
                          </div>
                        )}

                        <div className="flex flex-wrap items-center gap-5">
                          <div className="flex items-center gap-2">
                            <span className="text-[12px] text-slate-700">显示 % 符号</span>
                            <ToggleSwitch
                              checked={fmt.showPercent ?? true}
                              ariaLabel="显示百分号"
                              onChange={(v) =>
                                updateTagFormat(item.id, (f) => ({ ...f, showPercent: v }))
                              }
                            />
                          </div>
                          <div className="flex items-center gap-2">
                            <span className="text-[12px] text-slate-700">显示前缀字符</span>
                            <ToggleSwitch
                              checked={fmt.showPrefix ?? true}
                              ariaLabel="显示前缀字符"
                              onChange={(v) =>
                                updateTagFormat(item.id, (f) => ({ ...f, showPrefix: v }))
                              }
                            />
                          </div>
                        </div>

                        <div className="grid grid-cols-3 gap-2.5">
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">CPU 前缀（如 负载 / CPU）</label>
                            <input
                              type="text"
                              disabled={!(fmt.showPrefix ?? true)}
                              value={fmt.primaryPrefix ?? 'CPU '}
                              onChange={(e) =>
                                handleAffixChange(item.id, 'primaryPrefix', e.target.value)
                              }
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none disabled:opacity-45"
                            />
                            {affixError[`${item.id}:primaryPrefix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:primaryPrefix`]}
                              </span>
                            )}
                          </div>
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">RAM 前缀（如 内存 / RAM）</label>
                            <input
                              type="text"
                              disabled={!(fmt.showPrefix ?? true)}
                              value={fmt.secondaryPrefix ?? 'RAM '}
                              onChange={(e) =>
                                handleAffixChange(item.id, 'secondaryPrefix', e.target.value)
                              }
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none disabled:opacity-45"
                            />
                            {affixError[`${item.id}:secondaryPrefix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:secondaryPrefix`]}
                              </span>
                            )}
                          </div>
                          <div className="flex flex-col gap-1">
                            <label className="text-[11px] text-slate-500">自定义后缀（可选）</label>
                            <input
                              type="text"
                              value={fmt.suffix ?? ''}
                              onChange={(e) => handleAffixChange(item.id, 'suffix', e.target.value)}
                              placeholder="留空"
                              className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                            />
                            {affixError[`${item.id}:suffix`] && (
                              <span className="text-[10.5px] text-red-600">
                                {affixError[`${item.id}:suffix`]}
                              </span>
                            )}
                          </div>
                        </div>
                      </div>
                    )}

                    {/* 实时网速（net）专属精细配置：显示方向 + 字节/比特 + 自动/固定单位 + 3档自定义单位 */}
                    {item.kind === 'net' && (() => {
                      const netBasis = fmt.netBasis ?? 'byte';
                      const netScale = fmt.netScale ?? 'auto';
                      const isFixed = netScale !== 'auto';
                      const defK = netBasis === 'bit' ? 'Kb' : 'KB/s';
                      const defM = netBasis === 'bit' ? 'Mb' : 'MB/s';
                      const defG = netBasis === 'bit' ? 'Gb' : 'GB/s';

                      return (
                        <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.05] bg-white/60 p-3">
                          <div className="flex items-center justify-between gap-3">
                            <label className="shrink-0 text-[12px] font-medium text-slate-700">
                              备注名称（仅用于列表区分）
                            </label>
                            <input
                              type="text"
                              maxLength={32}
                              value={item.name ?? ''}
                              onChange={(e) => {
                                const val = e.target.value;
                                updateTags((prev) =>
                                  prev.map((t) =>
                                    t.id === item.id
                                      ? { ...t, name: val.length > 0 ? val : undefined }
                                      : t,
                                  ),
                                );
                              }}
                              placeholder="如：当前网速 / 宽带速率"
                              className="mica-btn w-64 rounded-[8px] px-2.5 py-1.5 text-[12px] text-slate-900 outline-none"
                            />
                          </div>

                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-[12px] font-medium text-slate-700">显示方向</span>
                            <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                              {(
                                [
                                  ['both', '下载 + 上传'],
                                  ['down', '仅下载'],
                                  ['up', '仅上传'],
                                  ['auto', '自动最快'],
                                ] as const
                              ).map(([m, label]) => (
                                <button
                                  key={m}
                                  type="button"
                                  onClick={() => updateTagFormat(item.id, (f) => ({ ...f, mode: m }))}
                                  className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                    (fmt.mode ?? 'both') === m
                                      ? 'bg-white text-[#ff5b1c] shadow-xs'
                                      : 'text-slate-600'
                                  }`}
                                >
                                  {label}
                                </button>
                              ))}
                            </div>
                          </div>

                          {/* 单位制（字节每秒 vs 比特每秒） + 自动/固定换算模式 */}
                          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-black/[0.05] pt-2">
                            <div className="flex items-center gap-2">
                              <span className="text-[12px] font-medium text-slate-700">单位制</span>
                              <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                                {(
                                  [
                                    ['byte', '字节 (KB/s)'],
                                    ['bit', '比特 (Kb/Mb)'],
                                  ] as const
                                ).map(([basis, label]) => (
                                  <button
                                    key={basis}
                                    type="button"
                                    onClick={() =>
                                      updateTagFormat(item.id, (f) => ({
                                        ...f,
                                        netBasis: basis,
                                        unitK: undefined,
                                        unitM: undefined,
                                        unitG: undefined,
                                      }))
                                    }
                                    className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                      netBasis === basis
                                        ? 'bg-white text-[#ff5b1c] shadow-xs'
                                        : 'text-slate-600'
                                    }`}
                                  >
                                    {label}
                                  </button>
                                ))}
                              </div>
                            </div>

                            <div className="flex items-center gap-2">
                              <span className="text-[12px] font-medium text-slate-700">换算</span>
                              <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                                <button
                                  type="button"
                                  onClick={() =>
                                    updateTagFormat(item.id, (f) => ({ ...f, netScale: 'auto' }))
                                  }
                                  className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                    !isFixed
                                      ? 'bg-white text-[#ff5b1c] shadow-xs'
                                      : 'text-slate-600'
                                  }`}
                                >
                                  自动单位
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    updateTagFormat(item.id, (f) => ({
                                      ...f,
                                      netScale: isFixed ? f.netScale : 'm',
                                    }))
                                  }
                                  className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium ${
                                    isFixed
                                      ? 'bg-white text-[#ff5b1c] shadow-xs'
                                      : 'text-slate-600'
                                  }`}
                                >
                                  固定单位
                                </button>
                              </div>

                              {isFixed && (
                                <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5">
                                  {(
                                    [
                                      ['k', fmt.unitK || defK],
                                      ['m', fmt.unitM || defM],
                                      ['g', fmt.unitG || defG],
                                    ] as const
                                  ).map(([sc, label]) => (
                                    <button
                                      key={sc}
                                      type="button"
                                      onClick={() =>
                                        updateTagFormat(item.id, (f) => ({ ...f, netScale: sc }))
                                      }
                                      className={`cursor-pointer rounded-[6px] px-2 py-1 font-mono-num text-[11px] font-medium ${
                                        netScale === sc
                                          ? 'bg-white text-[#ff5b1c] shadow-xs'
                                          : 'text-slate-600'
                                      }`}
                                    >
                                      {label}
                                    </button>
                                  ))}
                                </div>
                              )}
                            </div>
                          </div>

                          {/* 3 档单位自定义（K / M / G） */}
                          <div className="grid grid-cols-3 gap-2.5">
                            {(
                              [
                                ['unitK', 'K 档单位', defK],
                                ['unitM', 'M 档单位', defM],
                                ['unitG', 'G 档单位', defG],
                              ] as const
                            ).map(([field, label, defVal]) => (
                              <div key={field} className="flex flex-col gap-1">
                                <label className="text-[11px] text-slate-500">{label}</label>
                                <input
                                  type="text"
                                  value={fmt[field] ?? defVal}
                                  onChange={(e) =>
                                    handleAffixChange(item.id, field, e.target.value)
                                  }
                                  placeholder={defVal}
                                  className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                                />
                                {affixError[`${item.id}:${field}`] && (
                                  <span className="text-[10.5px] text-red-600">
                                    {affixError[`${item.id}:${field}`]}
                                  </span>
                                )}
                              </div>
                            ))}
                          </div>

                          {/* 上传/下载前缀控制 */}
                          <div className="flex items-center gap-2 border-t border-black/[0.05] pt-2">
                            <span className="text-[12px] text-slate-700">显示上传/下载前缀</span>
                            <ToggleSwitch
                              checked={fmt.showPrefix ?? true}
                              ariaLabel="显示网速前缀"
                              onChange={(v) =>
                                updateTagFormat(item.id, (f) => ({ ...f, showPrefix: v }))
                              }
                            />
                          </div>

                          <div className="grid grid-cols-3 gap-2.5">
                            <div className="flex flex-col gap-1">
                              <label className="text-[11px] text-slate-500">下载前缀（如 ↓ / D）</label>
                              <input
                                type="text"
                                disabled={!(fmt.showPrefix ?? true)}
                                value={fmt.primaryPrefix ?? 'D'}
                                onChange={(e) =>
                                  handleAffixChange(item.id, 'primaryPrefix', e.target.value)
                                }
                                className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none disabled:opacity-45"
                              />
                              {affixError[`${item.id}:primaryPrefix`] && (
                                <span className="text-[10.5px] text-red-600">
                                  {affixError[`${item.id}:primaryPrefix`]}
                                </span>
                              )}
                            </div>
                            <div className="flex flex-col gap-1">
                              <label className="text-[11px] text-slate-500">上传前缀（如 ↑ / U）</label>
                              <input
                                type="text"
                                disabled={!(fmt.showPrefix ?? true)}
                                value={fmt.secondaryPrefix ?? 'U'}
                                onChange={(e) =>
                                  handleAffixChange(item.id, 'secondaryPrefix', e.target.value)
                                }
                                className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none disabled:opacity-45"
                              />
                              {affixError[`${item.id}:secondaryPrefix`] && (
                                <span className="text-[10.5px] text-red-600">
                                  {affixError[`${item.id}:secondaryPrefix`]}
                                </span>
                              )}
                            </div>
                            <div className="flex flex-col gap-1">
                              <label className="text-[11px] text-slate-500">自定义后缀（可选）</label>
                              <input
                                type="text"
                                value={fmt.suffix ?? ''}
                                onChange={(e) =>
                                  handleAffixChange(item.id, 'suffix', e.target.value)
                                }
                                placeholder="留空"
                                className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                              />
                              {affixError[`${item.id}:suffix`] && (
                                <span className="text-[10.5px] text-red-600">
                                  {affixError[`${item.id}:suffix`]}
                                </span>
                              )}
                            </div>
                          </div>
                        </div>
                      );
                    })()}

                    {/* 自定义文本（custom）专属配置：静态文本 / JS 沙箱脚本动态获取 */}
                    {item.kind === 'custom' && (() => {
                      const customMode = fmt.mode === 'script' ? 'script' : 'static';
                      const currentScript =
                        scriptDrafts[item.id] ?? item.scriptCode ?? DEFAULT_DEEPSEEK_SCRIPT;
                      const scriptDirty =
                        item.id in scriptDrafts &&
                        scriptDrafts[item.id] !== (item.scriptCode ?? DEFAULT_DEEPSEEK_SCRIPT);
                      const intervalSec = item.scriptIntervalSec ?? 300;
                      const isTesting = testingScriptId === item.id;

                      return (
                        <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.05] bg-white/60 p-3">
                          <div className="flex items-center justify-between gap-3">
                            <label className="shrink-0 text-[12px] font-medium text-slate-700">
                              备注名称（仅用于列表区分）
                            </label>
                            <input
                              type="text"
                              maxLength={32}
                              value={item.name ?? ''}
                              onChange={(e) => {
                                const val = e.target.value;
                                updateTags((prev) =>
                                  prev.map((t) =>
                                    t.id === item.id
                                      ? { ...t, name: val.length > 0 ? val : undefined }
                                      : t,
                                  ),
                                );
                              }}
                              placeholder="如：BTC 价格 / DeepSeek 余额"
                              className="mica-btn w-64 rounded-[8px] px-2.5 py-1.5 text-[12px] text-slate-900 outline-none"
                            />
                          </div>

                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-[12px] font-medium text-slate-700">数据来源</span>
                            <div className="inline-flex rounded-[8px] bg-black/[0.06] p-0.5">
                              {(
                                [
                                  ['static', '静态文本'],
                                  ['script', '动态脚本'],
                                ] as const
                              ).map(([m, label]) => (
                                <button
                                  key={m}
                                  type="button"
                                  onClick={() => handleSwitchCustomMode(item, m)}
                                  className={`cursor-pointer rounded-[6px] px-2.5 py-1 text-[11.5px] font-medium transition-all ${
                                    customMode === m
                                      ? 'bg-white text-[#ff5b1c] shadow-xs'
                                      : 'text-slate-600 hover:text-slate-900'
                                  }`}
                                >
                                  {label}
                                </button>
                              ))}
                            </div>
                          </div>

                          {customMode === 'static' ? (
                            <div className="flex items-center justify-between gap-3 pt-0.5">
                              <label className="shrink-0 text-[12px] font-medium text-slate-700">
                                {meta.paramLabel}
                              </label>
                              <input
                                type="text"
                                value={paramDrafts[item.id] ?? item.param ?? ''}
                                onChange={(e) => handleParamInput(item.id, item.kind, e.target.value)}
                                onBlur={(e) => {
                                  if (item.id in paramDrafts) {
                                    commitParamNow(item.id, e.target.value);
                                  }
                                }}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter' && item.id in paramDrafts) {
                                    commitParamNow(item.id, paramDrafts[item.id]);
                                  }
                                }}
                                placeholder={meta.paramPlaceholder}
                                className="mica-btn w-64 rounded-[8px] px-2.5 py-1.5 font-mono-num text-[12px] text-slate-900 outline-none"
                              />
                            </div>
                          ) : (
                            <div className="flex flex-col gap-2.5 border-t border-black/[0.05] pt-2.5">
                              {/* 定时刷新间隔 */}
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <span className="text-[11.5px] font-medium text-slate-600">
                                  定时刷新间隔
                                </span>
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <div className="inline-flex rounded-[7px] bg-black/[0.05] p-0.5">
                                    {SCRIPT_INTERVAL_PRESETS.map((preset) => (
                                      <button
                                        key={preset.sec}
                                        type="button"
                                        onClick={() =>
                                          updateTags((prev) =>
                                            prev.map((t) =>
                                              t.id === item.id
                                                ? { ...t, scriptIntervalSec: preset.sec }
                                                : t,
                                            ),
                                          )
                                        }
                                        className={`cursor-pointer rounded-[5px] px-2 py-0.5 font-mono-num text-[11px] font-medium transition-all ${
                                          intervalSec === preset.sec
                                            ? 'bg-white text-[#ff5b1c] shadow-xs'
                                            : 'text-slate-600 hover:text-slate-900'
                                        }`}
                                      >
                                        {preset.label}
                                      </button>
                                    ))}
                                  </div>
                                  <input
                                    type="number"
                                    min={10}
                                    max={86400}
                                    value={intervalSec}
                                    onChange={(e) => {
                                      const raw = Number(e.target.value);
                                      if (!Number.isFinite(raw)) return;
                                      const clamped = Math.max(10, Math.min(86400, Math.round(raw)));
                                      updateTags((prev) =>
                                        prev.map((t) =>
                                          t.id === item.id
                                            ? { ...t, scriptIntervalSec: clamped }
                                            : t,
                                        ),
                                      );
                                    }}
                                    className="mica-btn w-16 rounded-[7px] px-2 py-0.5 text-right font-mono-num text-[11.5px] text-slate-800 outline-none"
                                  />
                                  <span className="text-[11px] text-slate-500">秒</span>
                                </div>
                              </div>

                              {/* 显示前后缀 */}
                              <div className="grid grid-cols-2 gap-2.5">
                                <div className="flex flex-col gap-1">
                                  <label className="text-[11px] text-slate-500">
                                    显示前缀（如 DS ¥，留空不显示）
                                  </label>
                                  <input
                                    type="text"
                                    value={fmt.primaryPrefix ?? ''}
                                    onChange={(e) =>
                                      handleAffixChange(item.id, 'primaryPrefix', e.target.value)
                                    }
                                    placeholder="如：DS ¥"
                                    className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                                  />
                                  {affixError[`${item.id}:primaryPrefix`] && (
                                    <span className="text-[10.5px] text-red-600">
                                      {affixError[`${item.id}:primaryPrefix`]}
                                    </span>
                                  )}
                                </div>
                                <div className="flex flex-col gap-1">
                                  <label className="text-[11px] text-slate-500">
                                    显示后缀（可选，如 元 / $）
                                  </label>
                                  <input
                                    type="text"
                                    value={fmt.suffix ?? ''}
                                    onChange={(e) =>
                                      handleAffixChange(item.id, 'suffix', e.target.value)
                                    }
                                    placeholder="留空"
                                    className="mica-btn rounded-[7px] px-2 py-1 font-mono-num text-[11.5px] outline-none"
                                  />
                                  {affixError[`${item.id}:suffix`] && (
                                    <span className="text-[10.5px] text-red-600">
                                      {affixError[`${item.id}:suffix`]}
                                    </span>
                                  )}
                                </div>
                              </div>

                              {/* JS 沙箱脚本编辑区 */}
                              <div className="flex flex-col gap-1.5">
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <span className="text-[11.5px] font-medium text-slate-600">
                                    JavaScript 脚本
                                  </span>
                                  <div className="flex items-center gap-1.5">
                                    <button
                                      type="button"
                                      onClick={() => {
                                        setScriptDrafts((prev) => ({
                                          ...prev,
                                          [item.id]: DEFAULT_DEEPSEEK_SCRIPT,
                                        }));
                                        commitScriptCode(item.id, DEFAULT_DEEPSEEK_SCRIPT);
                                      }}
                                      title="恢复为 DeepSeek 余额默认示例脚本"
                                      className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] text-slate-600 hover:text-slate-900"
                                    >
                                      <RotateCcw className="h-3 w-3" />
                                      恢复示例
                                    </button>
                                    {scriptDirty && (
                                      <button
                                        type="button"
                                        onClick={() => commitScriptCode(item.id, currentScript)}
                                        className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11px] font-medium text-slate-800"
                                      >
                                        <Save className="h-3 w-3" />
                                        保存
                                      </button>
                                    )}
                                    <button
                                      type="button"
                                      disabled={isTesting}
                                      onClick={() => void handleTestScript(item)}
                                      className="flex cursor-pointer items-center gap-1 rounded-[7px] bg-[#ff5b1c] px-2.5 py-1 text-[11px] font-medium text-white transition hover:bg-[#e54f15] disabled:cursor-not-allowed disabled:opacity-55"
                                    >
                                      <Play className="h-3 w-3" />
                                      {isTesting ? '运行中...' : '测试运行'}
                                    </button>
                                  </div>
                                </div>

                                <textarea
                                  value={currentScript}
                                  onChange={(e) =>
                                    setScriptDrafts((prev) => ({
                                      ...prev,
                                      [item.id]: e.target.value,
                                    }))
                                  }
                                  onBlur={() => {
                                    if (scriptDirty) {
                                      commitScriptCode(item.id, currentScript);
                                    }
                                  }}
                                  rows={13}
                                  spellCheck={false}
                                  placeholder="粘贴或编写 JavaScript 代码，使用 return 返回要显示的文本"
                                  className="mica-btn w-full resize-y rounded-[8px] bg-slate-950/[0.03] px-3 py-2 font-mono text-[11.5px] leading-relaxed text-slate-800 outline-none focus:ring-1 focus:ring-[#ff5b1c]/40"
                                />
                              </div>
                            </div>
                          )}
                        </div>
                      );
                    })()}

                    {/* 常规参数输入框（天气 / B站 / GitHub，带 600ms 防抖与回车立即查询） */}
                    {meta.paramLabel && item.kind !== 'custom' && (
                      <div className="flex items-center justify-between gap-3">
                        <label className="shrink-0 text-[12px] font-medium text-slate-700">
                          {meta.paramLabel}
                        </label>
                        <input
                          type="text"
                          value={paramDrafts[item.id] ?? item.param ?? ''}
                          onChange={(e) => handleParamInput(item.id, item.kind, e.target.value)}
                          onBlur={(e) => {
                            if (item.id in paramDrafts) {
                              commitParamNow(item.id, e.target.value);
                            }
                          }}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter' && item.id in paramDrafts) {
                              commitParamNow(item.id, paramDrafts[item.id]);
                            }
                          }}
                          placeholder={meta.paramPlaceholder}
                          className="mica-btn w-64 rounded-[8px] px-2.5 py-1.5 font-mono-num text-[12px] text-slate-900 outline-none"
                        />
                      </div>
                    )}

                    {/* 背景色 & 字体色设置 + 推荐配色方案一键切换 */}
                    <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                      <div className="flex items-center gap-3">
                        <div className="flex items-center gap-1.5 text-[12px] text-slate-700">
                          <span>背景色</span>
                          <ColorHexInput
                            compact
                            pickerAlign="left"
                            value={item.bgColor}
                            onChange={(hex) =>
                              updateTags((prev) =>
                                prev.map((t) =>
                                  t.id === item.id ? { ...t, bgColor: hex } : t,
                                ),
                              )
                            }
                          />
                        </div>

                        <div className="flex items-center gap-1.5 text-[12px] text-slate-700">
                          <span>字体色</span>
                          <ColorHexInput
                            compact
                            pickerAlign="left"
                            value={item.fgColor}
                            onChange={(hex) =>
                              updateTags((prev) =>
                                prev.map((t) =>
                                  t.id === item.id ? { ...t, fgColor: hex } : t,
                                ),
                              )
                            }
                          />
                        </div>
                      </div>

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
          {tags.length >= MAX_ONLINE_TAGS ? '已达 5 个上限' : '添加标签'}
        </button>
      </section>

      {/* 在线 JS 脚本库（由规则仓库统一分发，支持联网热更新） */}
      <section className="mica-card flex flex-col gap-2.5 rounded-[13px] px-4 py-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <button
            type="button"
            onClick={() => setScriptMarketOpen((v) => !v)}
            className="flex cursor-pointer items-center gap-2 text-left"
          >
            <span className="text-[12.5px] font-semibold text-slate-800">在线 JS 脚本库</span>
            <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[10.5px] text-slate-600">
              {registry?.manifest.tagScripts.length ?? 0} 项
            </span>
            {scriptMarketOpen ? (
              <ChevronUp className="h-3.5 w-3.5 text-slate-400" />
            ) : (
              <ChevronDown className="h-3.5 w-3.5 text-slate-400" />
            )}
          </button>

          <button
            type="button"
            disabled={scriptSyncing}
            onClick={() => void handleSyncTagScripts()}
            className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 disabled:opacity-50"
          >
            <CloudDownload className={`h-3.5 w-3.5 ${scriptSyncing ? 'animate-pulse' : ''}`} />
            {scriptSyncing ? '同步中…' : '同步云端脚本'}
          </button>
        </div>

        {scriptSyncHint && (
          <div className="rounded-[8px] bg-black/[0.04] px-2.5 py-1.5 text-[11px] text-slate-600">
            {scriptSyncHint}
          </div>
        )}

        {scriptMarketOpen && (
          <div className="grid grid-cols-1 gap-2 pt-0.5 sm:grid-cols-2">
            {(registry?.manifest.tagScripts ?? []).map((script) => (
              <div
                key={script.id}
                className="flex items-center justify-between gap-2.5 rounded-[10px] border border-black/[0.06] bg-white/65 px-3 py-2"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5">
                    <span
                      className="h-2.5 w-2.5 shrink-0 rounded-full"
                      style={{ backgroundColor: script.bgColor }}
                    />
                    <span className="truncate text-[12px] font-semibold text-slate-800">
                      {script.name}
                    </span>
                    {script.version && (
                      <span className="font-mono-num text-[10px] text-slate-400">
                        v{script.version}
                      </span>
                    )}
                  </div>
                  <p className="mt-0.5 truncate text-[11px] text-slate-500" title={script.description}>
                    {script.description}
                  </p>
                </div>
                <button
                  type="button"
                  disabled={tags.length >= MAX_ONLINE_TAGS}
                  onClick={() => handleInstallRegistryScript(script)}
                  className="mica-btn shrink-0 cursor-pointer rounded-[7px] px-2.5 py-1 text-[11px] font-medium text-[#d94a12] hover:border-[#ff5b1c]/50 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  安装
                </button>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
