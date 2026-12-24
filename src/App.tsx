import { useEffect, useMemo, useState, type MouseEvent } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  Activity,
  AlertTriangle,
  Bell,
  Bot,
  Clock,
  Code2,
  ExternalLink,
  HardDriveDownload,
  Loader2,
  Minus,
  Monitor,
  Moon,
  Power,
  RefreshCw,
  Settings,
  SlidersHorizontal,
  Square,
  Tag,
  Type,
  X,
} from 'lucide-react';
import { ConfigBackupModal } from './components/ConfigBackupModal';
import { FontFamilyPicker } from './components/FontFamilyPicker';
import { ToggleSwitch } from './components/ToggleSwitch';
import { WorkspaceBoardCard } from './components/WorkspaceBoardCard';
import { AgentSettingsPanel } from './features/AgentSettingsPanel';
import { AlertsSettingsPanel } from './features/AlertsSettingsPanel';
import { FontCharsetPanel } from './features/FontCharsetPanel';
import { OnlineTagsPanel } from './features/OnlineTagsPanel';
import {
  applyDownloadedDaemonUpdate,
  applyHardwareDisplaySettings,
  checkDaemonUpdate,
  connectSerialPort,
  disconnectDevice,
  downloadDaemonUpdate,
  getDaemonConfig,
  getHardwareDisplaySettings,
  getHardwareFontResources,
  getRuntimeSummary,
  listSerialPorts,
  listSystemFonts,
  onDaemonUpdateProgress,
  onTrayCheckUpdate,
  openStudioUpgradeUrl,
  openStudioUrl,
  previewAgentCanvasImage,
  previewHardwareBrightness,
  previewHomeCanvasImage,
  pushOnlineTagsNow,
  saveDaemonConfig,
  syncDeviceTime,
  windowCloseDestroy,
  windowMinimize,
  windowToggleMaximize,
} from './services/daemonApi';
import type {
  DaemonConfig,
  DaemonRuntimeSummary,
  DaemonUpdateInfo,
  FirmwareProfileSelection,
  HardwareDisplaySettings,
  HardwareFontResources,
  SerialPortInfo,
  SystemFontItem,
} from './types/daemon';
import { renderSfntClockDataUrl } from './lib/sfntPreview';

type NavTab = 'device' | 'agent' | 'monitor' | 'display' | 'software' | 'alerts' | 'fonts';

// 暂时仅提供单一固件，隐藏设备页右上角工作模式/固件选择框；后续有可切换固件时改为 true
const SHOW_FIRMWARE_PROFILE_SELECTOR = false;

const NAV_ITEMS: Array<{ id: NavTab; label: string; icon: typeof Monitor }> = [
  { id: 'device', label: '设备', icon: Monitor },
  { id: 'agent', label: 'Agent', icon: Bot },
  { id: 'monitor', label: '标签', icon: Tag },
  { id: 'display', label: '硬件设置', icon: SlidersHorizontal },
  { id: 'software', label: '软件设置', icon: Settings },
  { id: 'alerts', label: '提醒', icon: Bell },
  { id: 'fonts', label: '字库查询', icon: Type },
];

function formatClock(date: Date): string {
  const pad = (v: number) => String(v).padStart(2, '0');
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

const DEFAULT_HW_DISPLAY: HardwareDisplaySettings = {
  syncedFromDevice: false,
  defaultBrightness: 75,
  nightBrightness: 15,
  nightStartHour: 22,
  nightEndHour: 7,
  nightDimEnabled: true,
  offlineDimSupported: true,
  offlineDimEnabled: false,
  offlineDimBrightness: 0,
  offlineDimDelaySec: 30,
  skin: 0,
  animation: 0,
  orientation: 0,
  minuteFaceEnabled: true,
  startupBeep: false,
};

export default function App() {
  const [activeTab, setActiveTab] = useState<NavTab>('device');
  const [tagViewMode, setTagViewMode] = useState<'offline' | 'online'>('online');
  const [config, setConfig] = useState<DaemonConfig | null>(null);
  const [summary, setSummary] = useState<DaemonRuntimeSummary | null>(null);
  const [ports, setPorts] = useState<SerialPortInfo[]>([]);
  const [selectedPort, setSelectedPort] = useState<string>('');
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [deviceFeedback, setDeviceFeedback] = useState<{ text: string; isError?: boolean } | null>(
    null,
  );
  const [nowText, setNowText] = useState(() => formatClock(new Date()));
  const [saveHint, setSaveHint] = useState<string>('');

  // 硬件显示设置：deviceHwDisplay 表示硬件当前实际生效配置（供设备页时钟跟随），hwDisplay 为硬件设置页草稿
  const [deviceHwDisplay, setDeviceHwDisplay] = useState<HardwareDisplaySettings>(
    () => ({ ...DEFAULT_HW_DISPLAY }),
  );
  const [hwDisplay, setHwDisplay] = useState<HardwareDisplaySettings>(
    () => ({ ...DEFAULT_HW_DISPLAY }),
  );
  const [hwDirty, setHwDirty] = useState(false);
  const [hwFeedback, setHwFeedback] = useState<{ text: string; isError?: boolean } | null>(null);

  // 软件自动更新与配置备份状态
  const [backupModalOpen, setBackupModalOpen] = useState(false);
  const [compatDismissedKey, setCompatDismissedKey] = useState<string>('');
  const [systemFonts, setSystemFonts] = useState<SystemFontItem[]>([]);
  const [fontPreviewUrl, setFontPreviewUrl] = useState<string | null>(null);
  const [agentFontPreviewUrl, setAgentFontPreviewUrl] = useState<string | null>(null);
  const [updateStage, setUpdateStage] = useState<
    'idle' | 'checking' | 'available' | 'downloading' | 'ready' | 'installing'
  >('idle');
  const [updateInfo, setUpdateInfo] = useState<DaemonUpdateInfo | null>(null);
  const [updatePercent, setUpdatePercent] = useState<number | null>(null);

  const runCheckDaemonUpdate = async () => {
    setUpdateStage((cur) =>
      cur === 'downloading' || cur === 'ready' || cur === 'installing' ? cur : 'checking',
    );
    try {
      const info = await checkDaemonUpdate();
      setUpdateInfo(info);
      setUpdateStage((cur) => {
        if (cur === 'downloading' || cur === 'ready' || cur === 'installing') return cur;
        return info.hasUpdate ? 'available' : 'idle';
      });
    } catch {
      setUpdateStage((cur) => (cur === 'checking' ? 'idle' : cur));
    }
  };

  const handleDownloadDaemonUpdate = async () => {
    setUpdateStage('downloading');
    setUpdatePercent(null);
    try {
      await downloadDaemonUpdate();
      setUpdatePercent(100);
      setUpdateStage('ready');
    } catch (e) {
      setUpdateStage('available');
      showFeedback(`下载更新失败: ${String(e)}`, true);
    }
  };

  const handleApplyDownloadedUpdate = async () => {
    setUpdateStage('installing');
    try {
      await applyDownloadedDaemonUpdate();
    } catch (e) {
      setUpdateStage('ready');
      showFeedback(`安装更新失败: ${String(e)}`, true);
    }
  };

  useEffect(() => {
    let unlistenProgress: (() => void) | null = null;
    let unlistenTray: (() => void) | null = null;
    void onDaemonUpdateProgress((ev) => {
      if (ev.stage === 'downloading') {
        setUpdateStage('downloading');
        if (ev.percent != null) setUpdatePercent(ev.percent);
      } else if (ev.stage === 'downloaded') {
        setUpdatePercent(100);
        setUpdateStage('ready');
      } else if (ev.stage === 'installing' || ev.stage === 'restarting') {
        setUpdateStage('installing');
      } else if (ev.stage === 'error') {
        setUpdateStage((cur) => (cur === 'downloading' ? 'available' : 'idle'));
      }
    }).then((fn) => {
      unlistenProgress = fn;
    });
    void onTrayCheckUpdate(() => {
      void runCheckDaemonUpdate();
    }).then((fn) => {
      unlistenTray = fn;
    });
    // 启动时自动检查一次更新
    void runCheckDaemonUpdate();
    return () => {
      unlistenProgress?.();
      unlistenTray?.();
    };
  }, []);

  const showFeedback = (text: string, isError = false) => {
    setDeviceFeedback({ text, isError });
    window.setTimeout(() => {
      setDeviceFeedback((cur) => (cur?.text === text ? null : cur));
    }, 3500);
  };

  const refreshPorts = async (silent = false) => {
    try {
      const list = await listSerialPorts();
      setPorts(list);
      setSelectedPort((prev) => {
        if (prev && list.some((p) => p.portName === prev)) return prev;
        return list[0]?.portName ?? '';
      });
      if (!silent) {
        showFeedback(list.length > 0 ? `发现 ${list.length} 个可用端口` : '未发现可用设备');
      }
    } catch (e) {
      if (!silent) showFeedback(`扫描端口失败: ${String(e)}`, true);
    }
  };

  useEffect(() => {
    void Promise.all([getDaemonConfig(), getRuntimeSummary(), listSerialPorts()]).then(
      ([cfg, sum, portList]) => {
        setConfig(cfg);
        setSummary(sum);
        setPorts(portList);
        setSelectedPort(sum.portName ?? portList[0]?.portName ?? '');
      },
    );
    const clockTimer = window.setInterval(() => setNowText(formatClock(new Date())), 1000);
    const pollTimer = window.setInterval(() => {
      void getRuntimeSummary().then(setSummary);
    }, 2000);
    return () => {
      window.clearInterval(clockTimer);
      window.clearInterval(pollTimer);
    };
  }, []);

  // 打开软件设置页时加载本机已安装字体列表，并实时生成中/英双字体 1:1 混排预览
  useEffect(() => {
    if (activeTab !== 'software' || systemFonts.length > 0) return;
    let active = true;
    void listSystemFonts()
      .then((list) => {
        if (active) setSystemFonts(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [activeTab, systemFonts.length]);

  const activeCjkFont = config?.bottomCanvasFonts?.cjkFontFamily ?? 'ZCOOL KuaiLe';
  const activeAsciiFont = config?.bottomCanvasFonts?.asciiFontFamily ?? 'Quantico';
  const activeAgentTitleCjkFont =
    config?.bottomCanvasFonts?.agentTitleCjkFontFamily ?? 'ZCOOL KuaiLe';
  const activeAgentTitleAsciiFont =
    config?.bottomCanvasFonts?.agentTitleAsciiFontFamily ?? 'Quantico';

  useEffect(() => {
    if (activeTab !== 'software') return;
    let active = true;
    const timer = window.setTimeout(() => {
      void previewHomeCanvasImage([
        { text: '12/25', bgColor: '#E73831', fgColor: '#FFFFFF' },
        { text: '周五', bgColor: '#18AA5A', fgColor: '#FFFFFF' },
        { text: 'CPU 42%', bgColor: '#219AFF', fgColor: '#FFFFFF' },
        { text: '自定义字符🚀', bgColor: '#7C4DFF', fgColor: '#FFFFFF' },
      ])
        .then((url) => {
          if (active) setFontPreviewUrl(url);
        })
        .catch(() => {});
      void previewAgentCanvasImage({
        title: '工作中',
        titleTopColor: '#FFFFFF',
        titleBottomColor: '#7DD3FC',
        barColor: '#38BDF8',
        cardModeEnabled: false,
        chips: [
          {
            iconKind: 1,
            bgColor: '#132433',
            fgColor: '#BAE6FD',
            accentColor: '#38BDF8',
            text: 'Codex',
          },
          {
            iconKind: 2,
            bgColor: '#212428',
            fgColor: '#FFFFFF',
            accentColor: '#A5A5A5',
            text: '18s',
          },
          {
            iconKind: 0,
            bgColor: '#212428',
            fgColor: '#FFFFFF',
            accentColor: '#A5A5A5',
            text: '3步',
          },
        ],
      })
        .then((url) => {
          if (active) setAgentFontPreviewUrl(url);
        })
        .catch(() => {});
    }, 120);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [
    activeTab,
    activeCjkFont,
    activeAsciiFont,
    activeAgentTitleCjkFont,
    activeAgentTitleAsciiFont,
  ]);

  const [hwFonts, setHwFonts] = useState<HardwareFontResources | null>(null);

  // 设备连接成功后自动回读硬件显示配置与自定义字库
  const isDeviceConnected = summary?.deviceConnected ?? false;
  const connectedDeviceKey = isDeviceConnected
    ? `${summary?.uid ?? ''}|${summary?.portName ?? ''}`
    : '';
  useEffect(() => {
    if (!isDeviceConnected) {
      setHwFonts(null);
      setDeviceHwDisplay({ ...DEFAULT_HW_DISPLAY });
      setHwDisplay({ ...DEFAULT_HW_DISPLAY });
      setHwDirty(false);
      return;
    }
    let cancelled = false;
    void (async () => {
      try {
        let hw = await getHardwareDisplaySettings(false);
        if (!hw.syncedFromDevice) {
          hw = await getHardwareDisplaySettings(true);
        }
        if (!cancelled && hw.syncedFromDevice) {
          setDeviceHwDisplay(hw);
          setHwDisplay(hw);
          setHwDirty(false);
        }
      } catch {
        // 忽略瞬时通信错误
      }
    })();
    void (async () => {
      try {
        let fonts = await getHardwareFontResources(false);
        const missingCustomSlot =
          !fonts.syncedFromDevice ||
          fonts.slots.some((s) => s.available && !s.incompatible && !s.sfntBytes);
        if (missingCustomSlot) {
          fonts = await getHardwareFontResources(true);
        }
        if (!cancelled) {
          setHwFonts(fonts);
        }
      } catch {
        // 忽略瞬时通信错误
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [isDeviceConnected, connectedDeviceKey]);

  const updateHwDraft = (updater: (prev: HardwareDisplaySettings) => HardwareDisplaySettings) => {
    setHwDisplay((prev) => updater(prev));
    setHwDirty(true);
  };

  const handleRefreshHwDisplay = async () => {
    setBusyAction('hw-read');
    try {
      const [hw, fonts] = await Promise.all([
        getHardwareDisplaySettings(true),
        getHardwareFontResources(true).catch(() => null),
      ]);
      if (hw.syncedFromDevice) {
        setDeviceHwDisplay(hw);
      }
      setHwDisplay(hw);
      if (fonts) setHwFonts(fonts);
      setHwDirty(false);
      setHwFeedback({
        text: hw.syncedFromDevice ? '已同步设备最新设置' : '未连接设备或同步失败',
        isError: !hw.syncedFromDevice,
      });
    } catch (e) {
      setHwFeedback({ text: `同步失败: ${String(e)}`, isError: true });
    } finally {
      setBusyAction(null);
    }
  };

  const handleApplyHwDisplay = async () => {
    setBusyAction('hw-save');
    try {
      const {
        syncedFromDevice: _ignored,
        offlineDimSupported: _ignoredSupported,
        ...patch
      } = hwDisplay;
      const saved = await applyHardwareDisplaySettings({
        ...patch,
        offlineDimDelaySec: Math.max(10, Math.min(3600, Math.round(patch.offlineDimDelaySec || 30))),
      });
      setDeviceHwDisplay(saved);
      setHwDisplay(saved);
      setHwDirty(false);
      setHwFeedback({ text: '已保存到设备（断电后也会保留）' });
    } catch (e) {
      setHwFeedback({ text: `保存失败: ${String(e)}`, isError: true });
    } finally {
      setBusyAction(null);
    }
  };

  const handleManualConnect = async () => {
    const targetPort = selectedPort || ports[0]?.portName;
    if (!targetPort) {
      await refreshPorts(false);
      return;
    }
    setBusyAction('connect');
    try {
      const nextSum = await connectSerialPort(targetPort);
      setSummary(nextSum);
      showFeedback(`已连接 ${targetPort}`);
    } catch (e) {
      showFeedback(`连接失败: ${String(e)}`, true);
    } finally {
      setBusyAction(null);
    }
  };

  const handleManualDisconnect = async () => {
    setBusyAction('disconnect');
    try {
      const nextSum = await disconnectDevice();
      setSummary(nextSum);
      persistConfig((c) => ({
        ...c,
        device: { ...c.device, autoConnect: false, preferredUid: null },
      }));
      showFeedback('已断开连接，并取消自动连接');
    } catch (e) {
      showFeedback(`断开失败: ${String(e)}`, true);
    } finally {
      setBusyAction(null);
    }
  };

  const handleSyncTime = async () => {
    setBusyAction('sync');
    try {
      await syncDeviceTime();
      showFeedback('设备时间已校准');
      setHwFeedback({ text: '设备时间已校准' });
    } catch (e) {
      showFeedback(`时间校准失败: ${String(e)}`, true);
      setHwFeedback({ text: `时间校准失败: ${String(e)}`, isError: true });
    } finally {
      setBusyAction(null);
    }
  };

  const persistConfig = (updater: (prev: DaemonConfig) => DaemonConfig) => {
    if (!config) return;
    const next = updater(config);
    setConfig(next);
    void saveDaemonConfig(next)
      .then(async (saved) => {
        setConfig(saved);
        const latestSum = await getRuntimeSummary();
        setSummary(latestSum);
        setSaveHint('已保存');
        window.setTimeout(() => setSaveHint(''), 1500);
      })
      .catch(() => setSaveHint('保存失败'));
  };

  const visibleNavItems = useMemo(() => {
    const caps = summary?.capabilities;
    const devEnabled = Boolean(config?.developerOptions);
    return NAV_ITEMS.filter((item) => {
      if (item.id === 'fonts') return devEnabled;
      if (!caps) return true;
      if (item.id === 'agent') return caps.supportsAgentStatus;
      if (item.id === 'monitor') return caps.supportsOnlineTags || caps.supportsHwMonitorStream;
      if (item.id === 'alerts') return caps.supportsBuzzer;
      return true;
    }).map((item) =>
      item.id === 'monitor' && caps?.supportsHwMonitorStream && !caps.supportsOnlineTags
        ? { ...item, label: '性能监控', icon: Activity }
        : item,
    );
  }, [summary?.capabilities, config?.developerOptions]);

  useEffect(() => {
    if (visibleNavItems.length > 0 && !visibleNavItems.some((item) => item.id === activeTab)) {
      setActiveTab('device');
    }
  }, [visibleNavItems, activeTab]);

  const tabMeta = useMemo(() => {
    const isHwMonitor = summary?.capabilities.supportsHwMonitorStream;
    switch (activeTab) {
      case 'device':
        return { title: '设备', desc: '' };
      case 'agent':
        return { title: 'Agent', desc: '管理 AI 助手的状态来源与多会话显示规则。' };
      case 'monitor':
        return isHwMonitor
          ? { title: '性能监控', desc: '配置电脑硬件监控数据源。' }
          : { title: '标签', desc: '自定义屏幕底部的轮播标签内容、顺序与配色。' };
      case 'display':
        return { title: '硬件设置', desc: '调整屏幕亮度、夜间模式、时钟字体与显示方向。' };
      case 'software':
        return { title: '软件设置', desc: '配置上位机底栏渲染字体与开发者调试选项。' };
      case 'alerts':
        return { title: '提醒', desc: '设置闹钟、状态提示音与自定义音效。' };
      case 'fonts':
        return { title: '字库查询', desc: '开发调试工具：检测设备内置字库支持范围并预览固件渲染效果。' };
    }
  }, [activeTab, summary?.capabilities.supportsHwMonitorStream]);

  if (!config || !summary) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-slate-500">
        正在加载 PeekBit...
      </div>
    );
  }

  const handleRootMouseDown = (e: MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0 || e.detail >= 2) return;
    const target = e.target as HTMLElement | null;
    if (!target) return;
    // 跳过按钮、输入控件、可选中文本或拖拽卡片等交互区域，其余空白处均可自由拖动窗口
    if (
      target.closest(
        'button, a, input, textarea, select, label, [role="button"], [contenteditable="true"], .select-text, [data-no-drag]',
      )
    ) {
      return;
    }
    if (
      typeof window !== 'undefined' &&
      Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__)
    ) {
      void getCurrentWindow().startDragging();
    }
  };

  return (
    <div
      onMouseDown={handleRootMouseDown}
      className="flex h-full w-full overflow-hidden text-[13px] text-[#181a1f]"
    >
      {/* 左侧导航栏（对齐 Win11 Mica 视觉稿） */}
      <aside className="mica-sidebar flex w-[200px] shrink-0 flex-col px-3 pb-4 pt-3">
        <div
          data-tauri-drag-region
          className="mb-4 flex items-center gap-2.5 px-2.5 py-1.5"
        >
          <img
            src="/logo.png"
            alt="PeekBit"
            draggable={false}
            className="h-7 w-7 shrink-0 object-contain"
          />
          <span className="text-[14px] font-semibold tracking-tight text-slate-900">
            PeekBit
          </span>
        </div>

        <nav className="flex flex-1 flex-col gap-1">
          {visibleNavItems.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setActiveTab(item.id)}
                className={`relative flex w-full cursor-pointer items-center gap-3 rounded-[10px] px-3 py-2.5 text-left text-[13.5px] transition-colors ${
                  active
                    ? 'mica-nav-active font-semibold text-slate-900'
                    : 'font-medium text-slate-700 hover:bg-white/40'
                }`}
              >
                {active && (
                  <span className="absolute left-1 top-2.5 bottom-2.5 w-[3px] rounded-full bg-[#ff5b1c]" />
                )}
                <Icon className={`h-[17px] w-[17px] ${active ? 'text-slate-900' : 'text-slate-600'}`} />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <div className="mt-2 flex items-center justify-between gap-1.5 px-2 pt-2">
          <div className="flex min-w-0 items-center gap-1.5">
            {updateStage === 'idle' || updateStage === 'checking' ? (
              <span
                role="button"
                tabIndex={0}
                onClick={() => {
                  if (updateStage === 'idle') void runCheckDaemonUpdate();
                }}
                onKeyDown={(e) => {
                  if ((e.key === 'Enter' || e.key === ' ') && updateStage === 'idle') {
                    e.preventDefault();
                    void runCheckDaemonUpdate();
                  }
                }}
                title={updateStage === 'checking' ? '正在检查更新…' : '点击检查更新'}
                className="inline-flex cursor-pointer select-none items-center gap-1.5 font-mono-num text-[11px] text-slate-500 transition-colors hover:text-slate-800"
              >
                <span className="truncate">
                  v{summary.daemonVersion}
                  {saveHint ? ` · ${saveHint}` : ''}
                </span>
                {updateStage === 'checking' && (
                  <Loader2 className="h-3 w-3 shrink-0 animate-spin text-slate-500" />
                )}
              </span>
            ) : (
              <button
                type="button"
                disabled={updateStage === 'downloading' || updateStage === 'installing'}
                onClick={() => {
                  if (updateStage === 'available') {
                    void handleDownloadDaemonUpdate();
                  } else if (updateStage === 'ready') {
                    void handleApplyDownloadedUpdate();
                  }
                }}
                title={
                  updateStage === 'available'
                    ? `发现新版本 v${updateInfo?.latestVersion ?? ''}，点击开始下载${
                        updateInfo?.notes ? `\n${updateInfo.notes}` : ''
                      }`
                    : updateStage === 'downloading'
                      ? `正在下载 v${updateInfo?.latestVersion ?? ''}${
                          updatePercent != null ? ` (${updatePercent}%)` : ''
                        }`
                      : updateStage === 'ready'
                        ? `v${updateInfo?.latestVersion ?? ''} 已就绪，点击立即安装并重启`
                        : '正在安装更新…'
                }
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-full bg-[#d94a12] px-2.5 py-0.5 text-[11px] font-semibold text-white shadow-xs transition-colors hover:bg-[#c2410c] disabled:cursor-default disabled:opacity-90"
              >
                <span>
                  {updateStage === 'available'
                    ? '有新版本'
                    : updateStage === 'downloading'
                      ? '下载中'
                      : updateStage === 'ready'
                        ? '立即安装'
                        : '安装中…'}
                </span>
                {updateStage === 'downloading' && (
                  <svg
                    className={`h-3.5 w-3.5 shrink-0 ${updatePercent == null ? 'animate-spin' : '-rotate-90'}`}
                    viewBox="0 0 16 16"
                    aria-hidden="true"
                  >
                    <circle
                      cx="8"
                      cy="8"
                      r="5.5"
                      fill="none"
                      stroke="rgba(255,255,255,0.3)"
                      strokeWidth="2"
                    />
                    <circle
                      cx="8"
                      cy="8"
                      r="5.5"
                      fill="none"
                      stroke="#ffffff"
                      strokeWidth="2"
                      strokeLinecap="round"
                      strokeDasharray={2 * Math.PI * 5.5}
                      strokeDashoffset={
                        2 * Math.PI * 5.5 * (1 - (updatePercent != null ? updatePercent / 100 : 0.28))
                      }
                    />
                  </svg>
                )}
              </button>
            )}
          </div>

          <button
            type="button"
            onClick={() => setBackupModalOpen(true)}
            title="配置导入 / 导出备份"
            className="flex shrink-0 cursor-pointer items-center gap-1 rounded-[7px] px-1.5 py-0.5 text-[11px] font-medium text-slate-500 transition-colors hover:bg-white/60 hover:text-slate-800"
          >
            <HardDriveDownload className="h-3 w-3" />
            <span>备份</span>
          </button>
        </div>
      </aside>

      {/* 右侧主区：融合标题栏 + 内容流 */}
      <div className="flex min-w-0 flex-1 flex-col">
        {/* 顶部融合拖拽标题栏 */}
        <header
          data-tauri-drag-region
          className="flex h-10 shrink-0 items-center justify-end px-2"
        >
          <div className="flex items-center gap-0.5">
            <button
              type="button"
              onClick={() => void windowMinimize()}
              title="最小化"
              className="flex h-8 w-10 cursor-pointer items-center justify-center rounded-md text-slate-600 hover:bg-black/5"
            >
              <Minus className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() => void windowToggleMaximize()}
              title="最大化 / 还原"
              className="flex h-8 w-10 cursor-pointer items-center justify-center rounded-md text-slate-600 hover:bg-black/5"
            >
              <Square className="h-3 w-3" />
            </button>
            <button
              type="button"
              onClick={() => void windowCloseDestroy()}
              title="关闭窗口并继续在托盘运行"
              className="flex h-8 w-10 cursor-pointer items-center justify-center rounded-md text-slate-600 hover:bg-red-500 hover:text-white"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </header>

        {/* 主内容滚动区 */}
        <main
          className={`mica-scroll flex flex-1 flex-col px-7 pt-1 ${
            activeTab === 'device' ? 'overflow-hidden pb-4' : 'overflow-y-auto pb-6'
          }`}
        >
          {(() => {
            const compat = summary.firmwareCompatibility;
            if (!summary.deviceConnected || !compat) return null;
            if (compat.status !== 'partial' && compat.status !== 'incompatible') return null;
            const compatKey = `${summary.uid ?? ''}:${compat.status}:${compat.missingRequired.length}:${compat.missingRecommended.length}`;
            if (compat.status === 'partial' && compatDismissedKey === compatKey) return null;
            const isIncompatible = compat.status === 'incompatible';
            const missingItems = [...compat.missingRequired, ...compat.missingRecommended];
            return (
              <div
                role="status"
                className={`mb-2.5 flex flex-wrap items-center justify-between gap-2.5 rounded-[11px] border px-3.5 py-2 text-[12px] ${
                  isIncompatible
                    ? 'border-rose-300/90 bg-rose-50/95 text-rose-900'
                    : 'border-amber-300/90 bg-amber-50/95 text-amber-950'
                }`}
              >
                <div className="flex min-w-0 flex-1 items-start gap-2">
                  <AlertTriangle
                    className={`mt-0.5 h-4 w-4 shrink-0 ${
                      isIncompatible ? 'text-rose-600' : 'text-amber-600'
                    }`}
                  />
                  <div className="flex min-w-0 flex-col gap-0.5">
                    <span className="font-semibold leading-snug">
                      {isIncompatible
                        ? '当前设备固件版本过旧，缺少核心运行能力，请升级固件'
                        : '当前设备固件缺少部分推荐能力，建议前往 Studio 升级以解锁完整体验'}
                    </span>
                    {missingItems.length > 0 && (
                      <div className="flex flex-wrap items-center gap-1 text-[11px]">
                        <span className="opacity-75">当前固件缺少：</span>
                        {missingItems.map((item) => (
                          <span
                            key={item.code}
                            className={`rounded-full px-2 py-0.5 font-medium ${
                              isIncompatible
                                ? 'bg-rose-500/12 text-rose-800'
                                : 'bg-amber-500/15 text-amber-900'
                            }`}
                          >
                            {item.label}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => void openStudioUpgradeUrl()}
                    className={`inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-semibold text-white shadow-xs transition ${
                      isIncompatible
                        ? 'bg-rose-600 hover:bg-rose-700'
                        : 'bg-[#FF611E] hover:bg-[#e85517]'
                    }`}
                  >
                    前往 Studio 升级
                    <ExternalLink className="h-3 w-3" />
                  </button>
                  {!isIncompatible && (
                    <button
                      type="button"
                      onClick={() => setCompatDismissedKey(compatKey)}
                      title="暂不提醒"
                      className="flex h-6 w-6 cursor-pointer items-center justify-center rounded-md text-amber-800/70 hover:bg-amber-500/15 hover:text-amber-950"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              </div>
            );
          })()}

          <div className="mb-3.5 flex items-center justify-between gap-4">
            <div>
              <h1 className="text-[22px] font-bold tracking-tight text-slate-900">
                {tabMeta.title}
              </h1>
              {activeTab !== 'device' && (
                <p className="mt-0.5 text-[12.5px] text-slate-600">{tabMeta.desc}</p>
              )}
            </div>

            {SHOW_FIRMWARE_PROFILE_SELECTOR && activeTab === 'device' && (
              <div className="flex shrink-0 items-center gap-2">
                <span className="text-[11.5px] text-slate-500">工作模式</span>
                <select
                  value={config.device.firmwareProfile}
                  onChange={(e) =>
                    persistConfig((c) => ({
                      ...c,
                      device: {
                        ...c.device,
                        firmwareProfile: e.target.value as FirmwareProfileSelection,
                      },
                    }))
                  }
                  aria-label="切换固件支持模式"
                  className="mica-btn cursor-pointer rounded-[9px] px-3 py-1.5 text-[12.5px] font-medium text-slate-800 outline-none"
                >
                  <option value="auto">
                    自动识别（{summary.capabilities.profileLabel}）
                  </option>
                  <option value="clock-agent">桌面时钟与 AI 助手</option>
                  <option value="hw-monitor">性能监视器（敬请期待）</option>
                </select>
              </div>
            )}

            {activeTab === 'monitor' && summary.capabilities.supportsOnlineTags && (
              <div
                role="tablist"
                aria-label="切换离线与在线标签"
                className="inline-flex shrink-0 rounded-[9px] bg-black/[0.06] p-0.5 pt-0.5"
              >
                {(
                  [
                    ['offline', '离线标签'],
                    ['online', '在线标签'],
                  ] as const
                ).map(([mode, label]) => {
                  const selected = tagViewMode === mode;
                  return (
                    <button
                      key={mode}
                      type="button"
                      onClick={() => setTagViewMode(mode)}
                      className={`cursor-pointer rounded-[7px] px-3 py-1 text-[12px] font-medium transition-all ${
                        selected
                          ? 'bg-white text-[#ff5b1c] shadow-xs'
                          : 'text-slate-600 hover:text-slate-900'
                      }`}
                    >
                      {label}
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          {activeTab === 'device' && (
            <div className="flex min-h-0 flex-1 flex-col gap-2.5">
              {/* 服务状态监控栏 + 个性化编辑器入口 */}
              <section className="mica-card flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3.5 py-2.5">
                <div className="flex flex-wrap items-center gap-2">
                  <span
                    className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-semibold ${
                      summary.agentRuntimeConnected
                        ? 'bg-emerald-500/12 text-emerald-700'
                        : 'bg-amber-500/15 text-amber-800'
                    }`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        summary.agentRuntimeConnected ? 'bg-[#2fbf71]' : 'bg-[#f5a524]'
                      }`}
                    />
                    {summary.agentRuntimeConnected ? 'Agent 监控服务运行中' : 'Agent 监控服务未连接'}
                  </span>

                  <span
                    className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-semibold ${
                      summary.yieldedToStudio
                        ? 'bg-sky-500/12 text-sky-700'
                        : 'bg-slate-200/75 text-slate-500'
                    }`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        summary.yieldedToStudio ? 'bg-sky-500 animate-pulse' : 'bg-slate-400'
                      }`}
                    />
                    {summary.yieldedToStudio ? 'Studio 已连接' : 'Studio 未连接'}
                  </span>
                </div>

                <div className="flex shrink-0 items-center">
                  <button
                    type="button"
                    onClick={() => void openStudioUrl()}
                    className="flex cursor-pointer items-center gap-1.5 rounded-[7.5px] bg-[#FF611E] px-[11px] py-[4.5px] text-[12.5px] font-bold text-white shadow-xs transition hover:bg-[#e85517]"
                  >
                    打开 PeekBit Studio
                    <ExternalLink className="h-[13px] w-[13px]" />
                  </button>
                </div>
              </section>

              {/* 主体一屏双栏：左栏（通栏时钟预览 + 设备信息 + 基础守护与串口） | 右栏（竖向工作区看板） */}
              <div className="grid min-h-0 flex-1 grid-cols-12 items-stretch gap-3">
                <section className="mica-card col-span-6 flex min-h-0 flex-col gap-2 rounded-[14px] px-4 py-3">
                  {/* 上部：时钟预览放大占满卡片宽度 */}
                  <div className="flex flex-col items-center gap-1">
                    <div className="flex h-[82px] w-full items-center justify-center overflow-hidden rounded-[13px] border-[2.5px] border-slate-900 bg-gradient-to-b from-[#0b1018] to-[#05070b] px-4 shadow-sm">
                      {(() => {
                        const activeClockSkin =
                          isDeviceConnected && deviceHwDisplay.syncedFromDevice
                            ? deviceHwDisplay.skin
                            : 0;
                        const customSlot =
                          activeClockSkin === 2
                            ? hwFonts?.slots?.[0]
                            : activeClockSkin === 3
                              ? hwFonts?.slots?.[1]
                              : null;
                        const customUrl = customSlot?.sfntBytes
                          ? renderSfntClockDataUrl(
                              customSlot.sfntBytes,
                              customSlot.crc32c,
                              nowText,
                              '#62C8FF',
                            )
                          : null;
                        if (customUrl) {
                          return (
                            <img
                              src={customUrl}
                              alt={nowText}
                              className="max-h-[64px] max-w-full object-contain"
                              style={{ imageRendering: 'pixelated' }}
                            />
                          );
                        }
                        return (
                          <span
                            className={`inline-flex items-center text-[#62c8ff] ${
                              activeClockSkin === 1
                                ? 'font-clock-builtin-1 text-[44px]'
                                : 'font-clock-builtin-0 text-[40px]'
                            }`}
                          >
                            {Array.from(nowText).map((ch, idx) => (
                              <span
                                key={idx}
                                className={`inline-block text-center ${
                                  ch === ':' ? 'w-[0.32em]' : 'w-[0.66em]'
                                }`}
                              >
                                {ch}
                              </span>
                            ))}
                          </span>
                        );
                      })()}
                    </div>
                  </div>

                  {/* 设备信息（移至时钟下方，完整展示不截断） */}
                  <div className="flex flex-col gap-0.5">
                    <div className="flex items-center justify-between gap-2">
                      <h2 className="truncate text-[15px] font-bold text-slate-900">
                        {summary.boardName}
                      </h2>
                      <span className="inline-flex shrink-0 items-center gap-1.5 text-[11.5px] font-medium text-slate-700">
                        <span
                          className={`h-2 w-2 rounded-full ${
                            summary.deviceConnected
                              ? 'bg-[#2fbf71]'
                              : summary.yieldedToStudio
                                ? 'bg-sky-500 animate-pulse'
                                : summary.manualDisconnectLatched
                                  ? 'bg-slate-400'
                                  : 'bg-[#f5a524]'
                          }`}
                        />
                        {summary.deviceConnected
                          ? `已连接 · ${summary.portName ?? 'USB'}`
                          : summary.yieldedToStudio
                            ? '正由 Studio 使用'
                            : summary.manualDisconnectLatched
                              ? '已手动断开'
                              : '等待设备插入'}
                      </span>
                    </div>
                    <p
                      className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 font-sans text-[11px] text-slate-500 tabular-nums"
                      style={{ fontVariantNumeric: 'tabular-nums' }}
                    >
                      <span>
                        {summary.boardResolution
                          .replace(/^\s*\d+(?:\.\d+)?\s*英寸\s*/i, '')
                          .replace(/(\d+)\s*[xX]\s*(\d+)/g, '$1×$2')}
                      </span>
                      <span className="text-slate-300">·</span>
                      <span>设备 ID: {summary.uid ? summary.uid.slice(0, 12) : '未识别'}</span>
                      <span className="text-slate-300">·</span>
                      <span>
                        {summary.deviceConnected ? (summary.firmwareLabel ?? '—') : '—'}
                      </span>
                    </p>
                  </div>

                  {deviceFeedback?.isError && (
                    <div className="rounded-[8px] bg-red-50 px-2.5 py-1 text-[11.5px] text-red-600">
                      {deviceFeedback.text}
                    </div>
                  )}

                  {/* 中部：手动选择串口 + 断开/连接按钮（自动连接对齐下拉框右缘） */}
                  <div className="grid grid-cols-[1fr_auto] items-center gap-x-2 gap-y-1.5 border-t border-black/[0.06] pt-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <label className="text-[11.5px] font-medium text-slate-600">
                        选择设备端口
                      </label>
                      <label
                        className={`inline-flex items-center gap-1.5 text-[11px] font-medium select-none ${
                          summary.deviceConnected
                            ? 'cursor-pointer text-slate-600'
                            : 'cursor-not-allowed text-slate-400'
                        }`}
                        title={
                          summary.deviceConnected
                            ? '勾选后记住当前设备并自动连接；手动断开后将取消自动连接'
                            : '请先连接设备后再操作自动连接'
                        }
                      >
                        <input
                          type="checkbox"
                          checked={config.device.autoConnect}
                          disabled={!summary.deviceConnected}
                          onChange={(e) => {
                            const val = e.target.checked;
                            persistConfig((c) => ({
                              ...c,
                              device: {
                                ...c.device,
                                autoConnect: val,
                                preferredUid: val
                                  ? (summary.uid ?? c.device.preferredUid)
                                  : null,
                              },
                            }));
                          }}
                          className="sr-only"
                        />
                        <span
                          aria-hidden="true"
                          className={`flex h-4 w-4 shrink-0 items-center justify-center rounded-[4px] border transition-colors ${
                            config.device.autoConnect
                              ? 'border-[#FF611E] bg-[#FF611E] text-white'
                              : 'border-[#D6D3D1] bg-white hover:border-[#FF611E]/60'
                          } ${!summary.deviceConnected ? 'opacity-50' : ''}`}
                        >
                          {config.device.autoConnect && (
                            <svg viewBox="0 0 12 12" className="h-2.5 w-2.5" fill="none">
                              <path
                                d="M2.5 6.2L5 8.7L9.5 3.5"
                                stroke="currentColor"
                                strokeWidth="1.8"
                                strokeLinecap="round"
                                strokeLinejoin="round"
                              />
                            </svg>
                          )}
                        </span>
                        <span>自动连接</span>
                      </label>
                    </div>
                    <button
                      type="button"
                      onClick={() => void refreshPorts()}
                      className="flex cursor-pointer items-center justify-self-end gap-1 text-[11px] font-medium text-[#ff5b1c] hover:underline"
                    >
                      <RefreshCw className="h-3 w-3" />
                      扫描
                    </button>
                    <select
                      value={selectedPort}
                      onChange={(e) => setSelectedPort(e.target.value)}
                      className="mica-btn min-w-0 w-full rounded-[8px] px-2.5 py-1.5 font-mono-num text-[12px] text-slate-800 outline-none"
                    >
                      {ports.length === 0 ? (
                        <option value="">未检测到设备</option>
                      ) : (
                        ports.map((p) => (
                          <option key={p.portName} value={p.portName}>
                            {p.portName}
                            {p.modeHint === 'app'
                              ? ' · PeekBit'
                              : p.modeHint === 'boot'
                                ? ' · PeekBit (升级模式)'
                                : p.product
                                  ? ` · ${p.product}`
                                  : ''}
                          </option>
                        ))
                      )}
                    </select>
                    {summary.deviceConnected ? (
                      <button
                        type="button"
                        disabled={busyAction !== null}
                        onClick={() => void handleManualDisconnect()}
                        className="mica-btn-danger shrink-0 cursor-pointer rounded-[8px] px-3 py-1.5 text-[12px] font-medium disabled:opacity-50"
                      >
                        断开
                      </button>
                    ) : (
                      <button
                        type="button"
                        disabled={busyAction !== null}
                        onClick={() => void handleManualConnect()}
                        className="shrink-0 cursor-pointer rounded-[8px] bg-[#ff5b1c] px-3 py-1.5 text-[12px] font-medium text-white transition hover:bg-[#e54f15] disabled:opacity-50"
                      >
                        {busyAction === 'connect'
                          ? '连接中...'
                          : summary.yieldedToStudio
                            ? '重新连接'
                            : '连接'}
                      </button>
                    )}
                  </div>

                  {/* 下部：基础守护开关（自适应占满剩余纵向空间，分段滑块风格） */}
                  <div className="flex flex-1 flex-col justify-around border-t border-black/[0.06] pt-2">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[12px] text-slate-700">开机自动启动</span>
                      <div className="flex gap-[3px] rounded-[7.5px] bg-black/5 p-[3px]">
                        {([true, false] as const).map((val) => (
                          <button
                            key={String(val)}
                            type="button"
                            onClick={() =>
                              persistConfig((c) => ({
                                ...c,
                                device: { ...c.device, autoStart: val },
                              }))
                            }
                            className={`cursor-pointer rounded-[5.5px] px-[11px] py-[3px] text-[12px] font-medium transition-all ${
                              config.device.autoStart === val
                                ? 'bg-white text-[#ff5b1c] shadow-xs'
                                : 'text-slate-600'
                            }`}
                          >
                            {val ? '开启' : '关闭'}
                          </button>
                        ))}
                      </div>
                    </div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[12px] text-slate-700">自动同步时间</span>
                      <div className="flex gap-[3px] rounded-[7.5px] bg-black/5 p-[3px]">
                        {([true, false] as const).map((val) => (
                          <button
                            key={String(val)}
                            type="button"
                            onClick={() =>
                              persistConfig((c) => ({
                                ...c,
                                device: { ...c.device, autoTimeSync: val },
                              }))
                            }
                            className={`cursor-pointer rounded-[5.5px] px-[11px] py-[3px] text-[12px] font-medium transition-all ${
                              config.device.autoTimeSync === val
                                ? 'bg-white text-[#ff5b1c] shadow-xs'
                                : 'text-slate-600'
                            }`}
                          >
                            {val ? '开启' : '关闭'}
                          </button>
                        ))}
                      </div>
                    </div>
                    <div className="flex items-center justify-between gap-2" title="夜间静音时段不响">
                      <span className="text-[12px] text-slate-700">连接提示音</span>
                      <div className="flex gap-[3px] rounded-[7.5px] bg-black/5 p-[3px]">
                        {([true, false] as const).map((val) => (
                          <button
                            key={String(val)}
                            type="button"
                            onClick={() =>
                              persistConfig((c) => ({
                                ...c,
                                device: { ...c.device, playConnectBeep: val },
                              }))
                            }
                            className={`cursor-pointer rounded-[5.5px] px-[11px] py-[3px] text-[12px] font-medium transition-all ${
                              config.device.playConnectBeep === val
                                ? 'bg-white text-[#ff5b1c] shadow-xs'
                                : 'text-slate-600'
                            }`}
                          >
                            {val ? '开启' : '关闭'}
                          </button>
                        ))}
                      </div>
                    </div>
                  </div>
                </section>

                {/* 右栏：竖向工作区看板（与左栏等高，最多 20 条，超出高度自动整条裁剪） */}
                <WorkspaceBoardCard
                  sessions={summary.workspaceSessions ?? []}
                  maxItems={20}
                  className="col-span-6"
                />
              </div>
            </div>
          )}

          {activeTab === 'agent' && (
            <AgentSettingsPanel
              config={config}
              summary={summary}
              onUpdateConfig={persistConfig}
            />
          )}

          {activeTab === 'monitor' &&
            (summary.capabilities.supportsOnlineTags ? (
              <OnlineTagsPanel
                viewMode={tagViewMode}
                config={config}
                summary={summary}
                onUpdateConfig={persistConfig}
              />
            ) : (
              <div className="flex flex-col gap-3.5">
                <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
                  <h3 className="text-[14px] font-semibold text-slate-900">
                    外部 PC 硬件监控数据源
                  </h3>
                  <div className="grid grid-cols-4 gap-1.5 rounded-[10px] bg-black/5 p-1">
                    {(
                      [
                        ['none', '关闭'],
                        ['librehardwaremonitor-http', 'LibreHardwareMonitor'],
                        ['aida64-shm', 'AIDA64 共享内存'],
                        ['custom-json-http', '自定义数据源'],
                      ] as const
                    ).map(([val, label]) => (
                      <button
                        key={val}
                        type="button"
                        onClick={() =>
                          persistConfig((c) => ({
                            ...c,
                            hardwareMetrics: { ...c.hardwareMetrics, provider: val },
                          }))
                        }
                        className={`cursor-pointer rounded-[8px] px-2 py-1.5 text-[12px] font-medium transition ${
                          config.hardwareMetrics.provider === val
                            ? 'bg-white text-[#ff5b1c] shadow-xs'
                            : 'text-slate-600 hover:text-slate-900'
                        }`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                  {config.hardwareMetrics.provider !== 'none' &&
                    config.hardwareMetrics.provider !== 'aida64-shm' && (
                      <input
                        type="text"
                        value={config.hardwareMetrics.endpointUrl ?? ''}
                        onChange={(e) =>
                          persistConfig((c) => ({
                            ...c,
                            hardwareMetrics: {
                              ...c.hardwareMetrics,
                              endpointUrl: e.target.value || null,
                            },
                          }))
                        }
                        placeholder="http://127.0.0.1:8085/data.json"
                        className="mica-btn rounded-[8px] px-3 py-1.5 font-mono-num text-[12.5px] outline-none"
                      />
                    )}
                </section>

                <section className="mica-card flex flex-col gap-1.5 rounded-[14px] p-4">
                  <h3 className="text-[14px] font-semibold text-slate-900">
                    性能监控推送（即将推出）
                  </h3>
                  <p className="text-[12.5px] text-slate-500">
                    此模式将实时把电脑硬件监控数据推送至设备屏幕，相关功能正在开发中。
                  </p>
                </section>
              </div>
            ))}

          {activeTab === 'display' && (
            <div className="flex flex-col gap-3.5">
              {/* 顶部同步状态与写入操作条（有未写入修改时高亮提醒） */}
              <section
                className={`flex flex-wrap items-center justify-between gap-2.5 rounded-[14px] px-4 py-3 transition ${
                  hwDirty && summary.deviceConnected
                    ? 'border border-amber-400/80 bg-amber-50/90 shadow-xs'
                    : 'mica-card'
                }`}
              >
                <div className="flex items-center gap-2 text-[12.5px]">
                  <span
                    className={`h-2.5 w-2.5 shrink-0 rounded-full ${
                      !summary.deviceConnected
                        ? 'bg-[#f5a524]'
                        : hwDirty
                          ? 'bg-[#ff5b1c] animate-pulse'
                          : hwDisplay.syncedFromDevice
                            ? 'bg-[#2fbf71]'
                            : 'bg-[#f5a524]'
                    }`}
                  />
                  <span
                    className={`font-medium ${
                      hwDirty && summary.deviceConnected ? 'text-amber-950' : 'text-slate-800'
                    }`}
                  >
                    {!summary.deviceConnected
                      ? '未连接设备，连接后将自动同步设置'
                      : hwDirty
                        ? '设置已修改，请点击右侧「保存到设备」生效'
                        : hwDisplay.syncedFromDevice
                          ? '已与设备设置同步'
                          : '已连接设备，点击「同步设置」读取当前配置'}
                  </span>
                </div>

                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    disabled={!summary.deviceConnected || busyAction !== null}
                    onClick={() => void handleSyncTime()}
                    className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-slate-700 disabled:cursor-not-allowed disabled:opacity-45"
                  >
                    <Clock className="h-3.5 w-3.5" />
                    时间校准
                  </button>
                  <button
                    type="button"
                    disabled={!summary.deviceConnected || busyAction !== null}
                    onClick={() => void handleRefreshHwDisplay()}
                    className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-3 py-1.5 text-[12px] font-medium text-slate-700 disabled:cursor-not-allowed disabled:opacity-45"
                  >
                    <RefreshCw className="h-3.5 w-3.5" />
                    同步设置
                  </button>
                  <button
                    type="button"
                    disabled={!summary.deviceConnected || busyAction !== null}
                    onClick={() => void handleApplyHwDisplay()}
                    className={`relative cursor-pointer rounded-[8px] bg-[#ff5b1c] px-3.5 py-1.5 text-[12px] font-medium text-white transition hover:bg-[#e54f15] disabled:cursor-not-allowed disabled:opacity-45 ${
                      hwDirty && summary.deviceConnected
                        ? 'ring-2 ring-[#ff5b1c]/40 ring-offset-1'
                        : ''
                    }`}
                  >
                    {busyAction === 'hw-save' ? '保存中...' : '保存到设备'}
                  </button>
                </div>
              </section>

              {hwFeedback && (
                <div
                  className={`rounded-[10px] px-3.5 py-2 text-[12px] ${
                    hwFeedback.isError
                      ? 'bg-red-100/80 text-red-700'
                      : 'bg-emerald-100/80 text-emerald-800'
                  }`}
                >
                  {hwFeedback.text}
                </div>
              )}

              {/* 亮度与夜间控制卡片 */}
              <section className="mica-card flex flex-col gap-3.5 rounded-[14px] p-4">
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <span className="text-[13.5px] font-semibold text-slate-800">日常屏幕亮度</span>
                    <span className="ml-2 text-[11px] text-slate-400">拖动时实时预览</span>
                  </div>
                  <div className="flex items-center gap-3">
                    <input
                      type="range"
                      min={1}
                      max={100}
                      value={hwDisplay.defaultBrightness}
                      onChange={(e) => {
                        const val = Number(e.target.value);
                        updateHwDraft((d) => ({ ...d, defaultBrightness: val }));
                        if (summary.deviceConnected) {
                          void previewHardwareBrightness(val, true).catch(() => {});
                        }
                      }}
                      className="w-48 accent-[#ff5b1c]"
                    />
                    <span className="w-10 text-right font-mono-num text-[12.5px] font-medium text-slate-700">
                      {hwDisplay.defaultBrightness}%
                    </span>
                  </div>
                </div>

                {/* 夜间控制统一分区：夜间静音 -> 夜间亮度 -> 统一夜间时间设定 */}
                <div className="flex flex-col gap-3 rounded-[11px] bg-black/[0.025] p-3.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <Moon className="h-3.5 w-3.5 text-[#ff5b1c]" />
                      <span className="text-[12.5px] font-semibold text-slate-800">夜间控制</span>
                    </div>
                    <span className="text-[11px] text-slate-400">
                      夜间调暗与静音共用下方时段
                    </span>
                  </div>

                  {/* 1. 夜间静音（上位机逻辑控制，开启后同步使用下方统一夜间时段） */}
                  <div className="flex items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                    <div className="flex items-center gap-2">
                      <span className="text-[12.5px] font-medium text-slate-800">夜间静音</span>
                      <span className="rounded-full bg-black/[0.05] px-2 py-0.2 text-[10px] text-slate-500">
                        夜间静音闹钟与各类提示音
                      </span>
                    </div>
                    <ToggleSwitch
                      checked={config.alerts.quietStartHour !== config.alerts.quietEndHour}
                      onChange={(val) => {
                        const start =
                          hwDisplay.nightStartHour !== hwDisplay.nightEndHour
                            ? hwDisplay.nightStartHour
                            : 22;
                        const end =
                          hwDisplay.nightStartHour !== hwDisplay.nightEndHour
                            ? hwDisplay.nightEndHour
                            : 7;
                        if (val && hwDisplay.nightStartHour === hwDisplay.nightEndHour) {
                          updateHwDraft((d) => ({
                            ...d,
                            nightStartHour: start,
                            nightEndHour: end,
                          }));
                        }
                        persistConfig((c) => ({
                          ...c,
                          alerts: {
                            ...c.alerts,
                            quietStartHour: val ? start : 0,
                            quietEndHour: val ? end : 0,
                          },
                        }));
                      }}
                      ariaLabel="启用夜间静音"
                    />
                  </div>

                  {/* 2. 夜间亮度（滑块与开关同行水平对齐，写入设备 Flash） */}
                  <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                    <div className="flex items-center gap-2">
                      <span className="text-[12.5px] font-medium text-slate-800">夜间亮度</span>
                      <span className="rounded-full bg-black/[0.05] px-2 py-0.2 text-[10px] text-slate-500">
                        夜间自动降低屏幕亮度
                      </span>
                    </div>
                    <div className="flex items-center gap-3">
                      {hwDisplay.nightDimEnabled && (
                        <div className="flex items-center gap-2.5">
                          <input
                            type="range"
                            min={0}
                            max={100}
                            value={hwDisplay.nightBrightness}
                            onChange={(e) => {
                              const val = Number(e.target.value);
                              updateHwDraft((d) => ({ ...d, nightBrightness: val }));
                              if (summary.deviceConnected) {
                                void previewHardwareBrightness(val, true).catch(() => {});
                              }
                            }}
                            className="w-36 accent-[#ff5b1c] sm:w-44"
                          />
                          <span className="w-9 text-right font-mono-num text-[12px] font-medium text-slate-700">
                            {hwDisplay.nightBrightness}%
                          </span>
                        </div>
                      )}
                      <ToggleSwitch
                        checked={hwDisplay.nightDimEnabled}
                        onChange={(val) =>
                          updateHwDraft((d) => ({
                            ...d,
                            nightDimEnabled: val,
                            nightStartHour:
                              val && d.nightStartHour === d.nightEndHour ? 22 : d.nightStartHour,
                            nightEndHour:
                              val && d.nightStartHour === d.nightEndHour ? 7 : d.nightEndHour,
                          }))
                        }
                        ariaLabel="夜间分时调暗"
                      />
                    </div>
                  </div>

                  {/* 3. 统一夜间时间设定（写入 Flash，且夜间静音开启时同步更新上位机静音时段） */}
                  <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                    <div className="flex items-center gap-2">
                      <span className="text-[12.5px] font-medium text-slate-800">
                        夜间时间设定
                      </span>
                      <span className="text-[11px] text-slate-400">同时作用于调暗与静音</span>
                    </div>
                    <div className="flex items-center gap-1.5 font-mono-num text-[12px] text-slate-700">
                      <input
                        type="number"
                        min={0}
                        max={23}
                        value={hwDisplay.nightStartHour}
                        onChange={(e) => {
                          const nextStart = Math.max(0, Math.min(23, Number(e.target.value) || 0));
                          updateHwDraft((d) => ({ ...d, nightStartHour: nextStart }));
                          if (config.alerts.quietStartHour !== config.alerts.quietEndHour) {
                            persistConfig((c) => ({
                              ...c,
                              alerts: {
                                ...c.alerts,
                                quietStartHour: nextStart,
                                quietEndHour: hwDisplay.nightEndHour,
                              },
                            }));
                          }
                        }}
                        className="mica-btn w-14 rounded-[7px] px-2 py-1 text-center outline-none"
                      />
                      <span className="text-[11px] text-slate-400">:00 至</span>
                      <input
                        type="number"
                        min={0}
                        max={23}
                        value={hwDisplay.nightEndHour}
                        onChange={(e) => {
                          const nextEnd = Math.max(0, Math.min(23, Number(e.target.value) || 0));
                          updateHwDraft((d) => ({ ...d, nightEndHour: nextEnd }));
                          if (config.alerts.quietStartHour !== config.alerts.quietEndHour) {
                            persistConfig((c) => ({
                              ...c,
                              alerts: {
                                ...c.alerts,
                                quietStartHour: hwDisplay.nightStartHour,
                                quietEndHour: nextEnd,
                              },
                            }));
                          }
                        }}
                        className="mica-btn w-14 rounded-[7px] px-2 py-1 text-center outline-none"
                      />
                      <span className="text-[11px] text-slate-400">:00</span>
                    </div>
                  </div>
                </div>

                {/* 断联自动降亮分区（写入设备 Flash，解决机箱副屏关机后 USB 不断电常亮问题） */}
                <div className="flex flex-col gap-3 rounded-[11px] bg-black/[0.025] p-3.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <Power className="h-3.5 w-3.5 text-[#ff5b1c]" />
                      <span className="text-[12.5px] font-semibold text-slate-800">断联自动降亮</span>
                      <span className="rounded-full bg-black/[0.05] px-2 py-0.2 text-[10px] text-slate-500">
                        机箱副屏关机息屏
                      </span>
                    </div>
                    <ToggleSwitch
                      checked={hwDisplay.offlineDimEnabled}
                      disabled={hwDisplay.syncedFromDevice && !hwDisplay.offlineDimSupported}
                      onChange={(val) =>
                        updateHwDraft((d) => ({
                          ...d,
                          offlineDimEnabled: val,
                          offlineDimDelaySec:
                            d.offlineDimDelaySec >= 10 && d.offlineDimDelaySec <= 3600
                              ? d.offlineDimDelaySec
                              : 30,
                        }))
                      }
                      ariaLabel="启用断联自动降亮"
                    />
                  </div>

                  {hwDisplay.syncedFromDevice && !hwDisplay.offlineDimSupported ? (
                    <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-amber-700">
                      <span>当前设备固件暂不支持断联自动降亮，请升级至新版固件后启用。</span>
                      <button
                        type="button"
                        onClick={() => void openStudioUpgradeUrl()}
                        className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-[6px] bg-amber-600 px-2 py-0.5 text-[11px] font-medium text-white hover:bg-amber-700"
                      >
                        前往 Studio 升级
                        <ExternalLink className="h-2.5 w-2.5" />
                      </button>
                    </div>
                  ) : (
                    <>
                      <p className="text-[11px] text-slate-500">
                        断开上位机连接并超过设定秒数后，固件自动切换至目标亮度（可设 0% 息屏）；可与夜间亮度同时开启，断联时优先生效。
                      </p>

                      {hwDisplay.offlineDimEnabled && (
                        <>
                          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                            <div className="flex items-center gap-2">
                              <span className="text-[12.5px] font-medium text-slate-800">断联目标亮度</span>
                              <span className="text-[11px] text-slate-400">0% 为关闭背光</span>
                            </div>
                            <div className="flex items-center gap-2.5">
                              <input
                                type="range"
                                min={0}
                                max={100}
                                value={hwDisplay.offlineDimBrightness}
                                onChange={(e) => {
                                  const val = Number(e.target.value);
                                  updateHwDraft((d) => ({ ...d, offlineDimBrightness: val }));
                                  if (summary.deviceConnected) {
                                    void previewHardwareBrightness(val, true).catch(() => {});
                                  }
                                }}
                                className="w-36 accent-[#ff5b1c] sm:w-44"
                              />
                              <span className="w-16 text-right font-mono-num text-[12px] font-medium text-slate-700">
                                {hwDisplay.offlineDimBrightness === 0
                                  ? '0% 息屏'
                                  : `${hwDisplay.offlineDimBrightness}%`}
                              </span>
                            </div>
                          </div>

                          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-black/[0.05] pt-2.5">
                            <div className="flex items-center gap-2">
                              <span className="text-[12.5px] font-medium text-slate-800">断联等待时长</span>
                              <span className="text-[11px] text-slate-400">10 ~ 3600 秒</span>
                            </div>
                            <div className="flex flex-wrap items-center gap-1.5 font-mono-num text-[12px] text-slate-700">
                              {[15, 30, 60, 300].map((sec) => (
                                <button
                                  key={sec}
                                  type="button"
                                  onClick={() =>
                                    updateHwDraft((d) => ({ ...d, offlineDimDelaySec: sec }))
                                  }
                                  className={`rounded-[7px] px-2 py-1 text-[11px] transition ${
                                    hwDisplay.offlineDimDelaySec === sec
                                      ? 'bg-[#ff5b1c] text-white'
                                      : 'mica-btn text-slate-600'
                                  }`}
                                >
                                  {sec < 60 ? `${sec}s` : `${sec / 60}m`}
                                </button>
                              ))}
                              <input
                                type="number"
                                min={10}
                                max={3600}
                                value={hwDisplay.offlineDimDelaySec}
                                onChange={(e) => {
                                  const raw = Number(e.target.value);
                                  updateHwDraft((d) => ({
                                    ...d,
                                    offlineDimDelaySec: Number.isFinite(raw) ? raw : 10,
                                  }));
                                }}
                                onBlur={() =>
                                  updateHwDraft((d) => ({
                                    ...d,
                                    offlineDimDelaySec: Math.max(
                                      10,
                                      Math.min(3600, Math.round(d.offlineDimDelaySec || 30)),
                                    ),
                                  }))
                                }
                                className="mica-btn w-16 rounded-[7px] px-2 py-1 text-center outline-none"
                              />
                              <span className="text-[11px] text-slate-400">秒</span>
                            </div>
                          </div>
                        </>
                      )}
                    </>
                  )}
                </div>
              </section>

              {/* 界面与显示习惯卡片 */}
              <section className="mica-card flex flex-col gap-3.5 rounded-[14px] p-4">
                {/* 数字时钟字体可视化预览选择 */}
                <div className="flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[13px] font-semibold text-slate-800">数字时钟字体</span>
                    <span className="text-[11px] text-slate-400">
                      {hwFonts?.syncedFromDevice
                        ? '已同步自定义字体'
                        : summary.deviceConnected
                          ? '正在读取字体…'
                          : '连接设备后可预览自定义字体'}
                    </span>
                  </div>
                  <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
                    {(
                      [
                        { skin: 0, label: 'Chakra Petch', sub: '内置 1', slotIdx: null },
                        { skin: 1, label: 'Rajdhani', sub: '内置 2', slotIdx: null },
                        { skin: 2, label: '自定义字体 1', sub: '未安装', slotIdx: 0 },
                        { skin: 3, label: '自定义字体 2', sub: '未安装', slotIdx: 1 },
                      ] as const
                    ).map((item) => {
                      const active = hwDisplay.skin === item.skin;
                      const slot =
                        item.slotIdx !== null ? hwFonts?.slots?.[item.slotIdx] ?? null : null;
                      const previewUrl =
                        slot?.sfntBytes
                          ? renderSfntClockDataUrl(
                              slot.sfntBytes,
                              slot.crc32c,
                              '12:34',
                              '#62C8FF',
                            )
                          : null;
                      const isUnavailableCustom =
                        item.slotIdx !== null &&
                        hwFonts?.syncedFromDevice &&
                        (!slot?.available || slot?.incompatible);

                      return (
                        <button
                          key={item.skin}
                          type="button"
                          disabled={Boolean(isUnavailableCustom)}
                          onClick={() => updateHwDraft((d) => ({ ...d, skin: item.skin }))}
                          className={`flex flex-col gap-1.5 rounded-[10px] border p-2 text-left transition ${
                            active
                              ? 'border-[#ff5b1c] bg-[#ff5b1c]/[0.05] ring-2 ring-[#ff5b1c]/15'
                              : isUnavailableCustom
                                ? 'cursor-not-allowed border-black/[0.06] bg-black/[0.02] opacity-55'
                                : 'cursor-pointer border-black/[0.08] bg-white/75 hover:border-slate-300'
                          }`}
                        >
                          <div className="flex h-11 w-full items-center justify-center overflow-hidden rounded-[7px] bg-[#0b0f16] px-2">
                            {previewUrl ? (
                              <img
                                src={previewUrl}
                                alt={item.label}
                                className="max-h-7 max-w-full object-contain"
                                style={{ imageRendering: 'pixelated' }}
                              />
                            ) : item.slotIdx !== null ? (
                              <span className="text-[10.5px] text-slate-500">
                                {!summary.deviceConnected
                                  ? '未连接'
                                  : slot?.incompatible
                                    ? '字库不兼容'
                                    : isUnavailableCustom
                                      ? '未安装字体'
                                      : '读取中…'}
                              </span>
                            ) : (
                              <span
                                className={`tracking-wider text-[#62c8ff] ${
                                  item.skin === 1
                                    ? 'font-clock-builtin-1 text-[23px]'
                                    : 'font-clock-builtin-0 text-[21px]'
                                }`}
                              >
                                12:34
                              </span>
                            )}
                          </div>
                          <div className="flex items-center justify-between gap-1 px-0.5">
                            <span className="truncate text-[11.5px] font-semibold text-slate-800">
                              {item.label}
                            </span>
                            <span className="shrink-0 text-[10px] text-slate-400">
                              {item.slotIdx !== null && slot?.available ? '已安装' : item.sub}
                            </span>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex items-center justify-between border-t border-black/[0.05] pt-3">
                  <span className="font-medium text-slate-800">数字切换动画</span>
                  <select
                    value={hwDisplay.animation}
                    onChange={(e) =>
                      updateHwDraft((d) => ({ ...d, animation: Number(e.target.value) }))
                    }
                    className="mica-btn rounded-[8px] px-2.5 py-1 text-[12px] outline-none"
                  >
                    <option value={0}>无动画</option>
                    <option value={1}>上下滚动</option>
                    <option value={2}>水平擦除</option>
                    <option value={3}>淡入淡出</option>
                    <option value={4}>机械翻页</option>
                  </select>
                </div>

                <div className="flex items-center justify-between border-t border-black/[0.05] pt-3">
                  <div>
                    <span className="font-medium text-slate-800">显示方向</span>
                    <span className="ml-2 text-[11px] text-slate-400">
                      保存后需重启设备生效
                    </span>
                  </div>
                  <div className="flex gap-1 rounded-[8px] bg-black/5 p-1">
                    {([0, 1] as const).map((ori) => (
                      <button
                        key={ori}
                        type="button"
                        onClick={() => updateHwDraft((d) => ({ ...d, orientation: ori }))}
                        className={`cursor-pointer rounded-[6px] px-3 py-1 text-[12px] font-medium ${
                          hwDisplay.orientation === ori
                            ? 'bg-white text-[#ff5b1c] shadow-xs'
                            : 'text-slate-600'
                        }`}
                      >
                        {ori === 0 ? '标准 0°' : '倒置 180°'}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="flex items-center justify-between">
                  <span className="font-medium text-slate-800">每分钟显示随机表情</span>
                  <ToggleSwitch
                    checked={hwDisplay.minuteFaceEnabled}
                    onChange={(val) => updateHwDraft((d) => ({ ...d, minuteFaceEnabled: val }))}
                    ariaLabel="每分钟随机表情"
                  />
                </div>
                <div className="flex items-center justify-between">
                  <span className="font-medium text-slate-800">开机提示音</span>
                  <ToggleSwitch
                    checked={hwDisplay.startupBeep}
                    onChange={(val) => updateHwDraft((d) => ({ ...d, startupBeep: val }))}
                    ariaLabel="开机提示音"
                  />
                </div>
              </section>
            </div>
          )}

          {activeTab === 'software' &&
            (() => {
              const handleUpdateFonts = (patch: {
                cjkFontFamily?: string;
                asciiFontFamily?: string;
                agentTitleCjkFontFamily?: string;
                agentTitleAsciiFontFamily?: string;
              }) => {
                persistConfig((c) => ({
                  ...c,
                  bottomCanvasFonts: {
                    cjkFontFamily:
                      patch.cjkFontFamily ??
                      c.bottomCanvasFonts?.cjkFontFamily ??
                      'ZCOOL KuaiLe',
                    asciiFontFamily:
                      patch.asciiFontFamily ??
                      c.bottomCanvasFonts?.asciiFontFamily ??
                      'Quantico',
                    agentTitleCjkFontFamily:
                      patch.agentTitleCjkFontFamily ??
                      c.bottomCanvasFonts?.agentTitleCjkFontFamily ??
                      'ZCOOL KuaiLe',
                    agentTitleAsciiFontFamily:
                      patch.agentTitleAsciiFontFamily ??
                      c.bottomCanvasFonts?.agentTitleAsciiFontFamily ??
                      'Quantico',
                  },
                }));
                if (summary.deviceConnected && config.collectors.onlineTagsEnabled) {
                  window.setTimeout(() => {
                    void pushOnlineTagsNow().catch(() => {});
                  }, 220);
                }
              };

              return (
                <div className="flex flex-col gap-3.5">
                  {/* 底栏标签与胶囊字体卡片 */}
                  <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div>
                        <h3 className="text-[13px] font-semibold text-slate-800">
                          底栏标签与胶囊字体（中 / 英分设）
                        </h3>
                        <p className="mt-0.5 text-[11px] text-slate-500">
                          用于主页底部标签与 Agent 右侧胶囊；按字符切换中/英字体，缺字自动回退系统默认字体。
                        </p>
                      </div>
                      <button
                        type="button"
                        onClick={() =>
                          handleUpdateFonts({
                            cjkFontFamily: 'ZCOOL KuaiLe',
                            asciiFontFamily: 'Quantico',
                          })
                        }
                        className="mica-btn cursor-pointer rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-slate-600 hover:text-slate-900"
                      >
                        恢复默认
                      </button>
                    </div>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <FontFamilyPicker
                        label="中文 / 非 ASCII 选用字体"
                        value={activeCjkFont}
                        fonts={systemFonts}
                        sampleText="自定义字符"
                        onChange={(family) => handleUpdateFonts({ cjkFontFamily: family })}
                      />
                      <FontFamilyPicker
                        label="ASCII / 英文数字选用字体"
                        value={activeAsciiFont}
                        fonts={systemFonts}
                        sampleText="CPU 12:34"
                        onChange={(family) => handleUpdateFonts({ asciiFontFamily: family })}
                      />
                    </div>

                    {fontPreviewUrl && (
                      <div className="flex flex-col gap-1 border-t border-black/[0.05] pt-2.5">
                        <div className="flex items-center justify-between text-[11px] text-slate-500">
                          <span>底栏胶囊 1:1 像素预览（428×42 RGB565）</span>
                          <span>在线与 Agent 实时生效；离线标签重新保存后生效</span>
                        </div>
                        <div className="flex items-center justify-center overflow-hidden rounded-[9px] border border-slate-800 bg-black p-1.5">
                          <img
                            src={fontPreviewUrl}
                            alt="底栏中英双字体混排预览"
                            className="h-[42px] w-[428px] max-w-full object-contain"
                            style={{ imageRendering: 'pixelated' }}
                          />
                        </div>
                      </div>
                    )}
                  </section>

                  {/* Agent 状态大字字体卡片 */}
                  <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div>
                        <h3 className="text-[13px] font-semibold text-slate-800">
                          Agent 状态大字字体（中 / 英分设）
                        </h3>
                        <p className="mt-0.5 text-[11px] text-slate-500">
                          独立控制 Agent 画面左侧主状态大字（如「工作中」「任务完成」），与右侧小胶囊字体互不干扰。
                        </p>
                      </div>
                      <button
                        type="button"
                        onClick={() =>
                          handleUpdateFonts({
                            agentTitleCjkFontFamily: 'ZCOOL KuaiLe',
                            agentTitleAsciiFontFamily: 'Quantico',
                          })
                        }
                        className="mica-btn cursor-pointer rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-slate-600 hover:text-slate-900"
                      >
                        恢复默认
                      </button>
                    </div>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <FontFamilyPicker
                        label="状态大字中文 / 非 ASCII 字体"
                        value={activeAgentTitleCjkFont}
                        fonts={systemFonts}
                        sampleText="工作中"
                        onChange={(family) =>
                          handleUpdateFonts({ agentTitleCjkFontFamily: family })
                        }
                      />
                      <FontFamilyPicker
                        label="状态大字 ASCII / 英文数字字体"
                        value={activeAgentTitleAsciiFont}
                        fonts={systemFonts}
                        sampleText="READY"
                        onChange={(family) =>
                          handleUpdateFonts({ agentTitleAsciiFontFamily: family })
                        }
                      />
                    </div>

                    {agentFontPreviewUrl && (
                      <div className="flex flex-col gap-1 border-t border-black/[0.05] pt-2.5">
                        <div className="flex items-center justify-between text-[11px] text-slate-500">
                          <span>Agent 底栏 1:1 像素预览（428×42 RGB565）</span>
                          <span>下次 Agent 状态刷新实时生效</span>
                        </div>
                        <div className="flex items-center justify-center overflow-hidden rounded-[9px] border border-slate-800 bg-black p-1.5">
                          <img
                            src={agentFontPreviewUrl}
                            alt="Agent 状态大字与胶囊 1:1 预览"
                            className="h-[42px] w-[428px] max-w-full object-contain"
                            style={{ imageRendering: 'pixelated' }}
                          />
                        </div>
                      </div>
                    )}
                  </section>

                  {/* 开发者选项卡片 */}
                  <section className="mica-card flex flex-col gap-3 rounded-[14px] p-4">
                    <div className="flex items-center justify-between gap-3">
                      <div className="flex items-start gap-2.5">
                        <Code2 className="mt-0.5 h-4 w-4 shrink-0 text-[#ff5b1c]" />
                        <div>
                          <h3 className="text-[13px] font-semibold text-slate-800">
                            开启开发者选项
                          </h3>
                          <p className="mt-0.5 text-[11px] text-slate-500">
                            可开启调试相关功能或预览版功能，请谨慎使用
                          </p>
                        </div>
                      </div>
                      <ToggleSwitch
                        checked={Boolean(config.developerOptions)}
                        onChange={(val) =>
                          persistConfig((c) => ({
                            ...c,
                            developerOptions: val,
                          }))
                        }
                        ariaLabel="开启开发者选项"
                      />
                    </div>
                  </section>
                </div>
              );
            })()}

          {activeTab === 'alerts' && (
            <AlertsSettingsPanel
              config={config}
              summary={summary}
              onUpdateConfig={persistConfig}
            />
          )}

          {activeTab === 'fonts' && <FontCharsetPanel summary={summary} />}
        </main>
      </div>

      <ConfigBackupModal
        open={backupModalOpen}
        onClose={() => setBackupModalOpen(false)}
        onConfigReplaced={(next, reason) => {
          setConfig(next);
          setSaveHint(reason === 'reset' ? '已重置' : '已导入');
          window.setTimeout(() => setSaveHint(''), 2000);
        }}
      />
    </div>
  );
}
