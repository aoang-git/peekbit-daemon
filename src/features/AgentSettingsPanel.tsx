import { useEffect, useMemo, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import {
  AlertTriangle,
  ChevronDown,
  Clock,
  CloudDownload,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  HelpCircle,
  Image as ImageIcon,
  ListVideo,
  Palette,
  Play,
  Plug,
  Plus,
  Power,
  RefreshCw,
  RotateCcw,
  ScrollText,
  Shapes,
  Shuffle,
  SlidersHorizontal,
  Smile,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  Volume2,
  X,
} from 'lucide-react';
import { BuiltinFaceCanvas } from '../components/BuiltinFaceCanvas';
import { ColorHexInput } from '../components/ColorHexInput';
import { MixedFontText } from '../components/FontFamilyPicker';
import { ToggleSwitch } from '../components/ToggleSwitch';
import {
  BUILTIN_BUZZER_PRESETS,
  normalizeLegacySoundId,
  previewBuzzerInBrowser,
  resolveSoundForBrowser,
} from '../lib/buzzerPresets';
import { filterTextByFontCharset } from '../lib/fontCharset';
import {
  AGENT_PLAYLIST_MAX,
  DEFAULT_BUILTIN_FACES,
  FACE_WIRE_AUTO,
  FACE_WIRE_RANDOM,
  customSlotIndexFromWireId,
  formatBuiltinFaceLabel,
  normalizeFaceWireId,
  renderSgpkSlotThumbnail,
} from '../lib/sgpkPreview';
import {
  checkRuntimeUpdate,
  clearAgentStatusLogs,
  clearExternalAgentSession,
  exportAgentStatusLogs,
  getAgentIngressStatus,
  getDeviceFontCharset,
  getHardwareFaceResources,
  getRegistryState,
  installOrUpdateRuntime,
  onRuntimeManageProgress,
  openAgentRuntimeDir,
  openConnectRepoUrl,
  playBuzzerPreset,
  previewAgentStatus,
  previewHardwareFace,
  reconnectAgentRuntime,
  restartAgentRuntime,
  simulateExternalAgentReport,
  stopAgentRuntime,
  syncRegistry,
  uninstallRuntime,
} from '../services/daemonApi';
import {
  PEEKBIT_CONNECT_REPO_URL,
  RECOMMENDED_EXTENDED_STATES,
  STANDARD_STATE_TABS,
  STATE_BEHAVIOR_OPTIONS,
  buildDefaultAgentStates,
  buildExternalAiIntegrationPrompt,
  buildExternalPowerShellExample,
  buildGenericExternalAiIntegrationPrompt,
  buildStateOverrideFromSpec,
  listOrderedStateKeys,
  resolveProfileEnabled,
  resolveProfileSourceType,
  resolveStateDefaultMeta,
  sortDiscoveredStates,
} from '../lib/externalAgentPrompt';
import type {
  AgentGlobalOverrideConfig,
  AgentIngressSnapshot,
  AgentLiveStatus,
  AgentProfileConfig,
  AgentSourceType,
  AgentStateBehavior,
  AgentStateOverride,
  AgentStatusLogEntry,
  DaemonConfig,
  DaemonRuntimeSummary,
  DeviceFontCharsetInfo,
  DiscoveredAgentState,
  HardwareFaceCatalogItemView,
  HardwareFaceResources,
  HardwareMediaSlotView,
  RegistryState,
  RuntimeManageProgressEvent,
  RuntimeUpdateInfo,
} from '../types/daemon';

/** 与附件一致的纵向三滑块配置图标 */
function VerticalSlidersIcon({ className = 'h-4 w-4' }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      className={className}
    >
      {/* 左滑块 */}
      <rect x="4.1" y="2" width="2.4" height="6.2" rx="1.2" />
      <rect x="2.1" y="9.8" width="6.4" height="3.8" rx="1.9" />
      <rect x="4.1" y="15.2" width="2.4" height="6.8" rx="1.2" />
      {/* 中滑块 */}
      <rect x="10.8" y="2" width="2.4" height="11.2" rx="1.2" />
      <rect x="8.8" y="14.8" width="6.4" height="3.8" rx="1.9" />
      <rect x="10.8" y="20.2" width="2.4" height="1.8" rx="0.9" />
      {/* 右滑块 */}
      <rect x="17.5" y="2" width="2.4" height="3.4" rx="1.2" />
      <rect x="15.5" y="7" width="6.4" height="3.8" rx="1.9" />
      <rect x="17.5" y="12.4" width="2.4" height="9.6" rx="1.2" />
    </svg>
  );
}

const GLOBAL_CARD_ID = '__global__';
const SELECTED_SOURCE_STORAGE_KEY = 'peekbit.agentPanel.selectedSourceId';
let lastSelectedSourceId: string | null = null;

const DEFAULT_GLOBAL_OVERRIDE: AgentGlobalOverrideConfig = {
  enabled: false,
  dotColor: '#38BDF8',
  dotFollowBarColor: true,
  chipBgColor: '#2A384C',
  chipFgColor: '#F8FAFC',
  states: {
    working: {
      faceIds: [0],
      barColor: '#38BDF8',
      maxDisplaySeconds: 0,
      staleTimeoutSeconds: 300,
      customTitle: '工作中',
      soundId: 'coin',
    },
    waiting_confirmation: {
      faceIds: [0x02000002],
      barColor: '#F5A524',
      maxDisplaySeconds: 0,
      staleTimeoutSeconds: 1800,
      soundId: 'boot',
    },
    completed: {
      faceIds: [0x01000020],
      barColor: '#2FBF71',
      maxDisplaySeconds: 10,
      staleTimeoutSeconds: 0,
      customTitle: '任务完成',
      soundId: 'done',
      soundRepeat: 2,
    },
    failed: {
      faceIds: [0x0100000e],
      barColor: '#EF4444',
      maxDisplaySeconds: 15,
      staleTimeoutSeconds: 0,
      soundId: 'error',
    },
    interrupted: {
      faceIds: [0x0100001a],
      barColor: '#A855F7',
      maxDisplaySeconds: 10,
      staleTimeoutSeconds: 0,
      soundId: 'alert',
      soundRepeat: 2,
    },
  },
};

const STATE_TABS = STANDARD_STATE_TABS;

const BAR_PRESETS = ['#38BDF8', '#FF5B1C', '#F5A524', '#2FBF71', '#EF4444', '#A855F7'];

interface AgentSettingsPanelProps {
  config: DaemonConfig;
  summary: DaemonRuntimeSummary;
  onUpdateConfig: (updater: (prev: DaemonConfig) => DaemonConfig) => void;
}

export function AgentSettingsPanel({
  config,
  summary,
  onUpdateConfig,
}: AgentSettingsPanelProps) {
  const profiles = config.agentRuntime.agentProfiles;
  // 仅当明确连接到不支持像素画布的旧固件时，才按旧本机字库拦截输入；未连接或新版固件一律放开任意字符/Emoji
  const supportsBottomCanvas =
    !summary.deviceConnected || Boolean(summary.firmwareCompatibility?.supportsBottomCanvas);
  const configuredOrder = config.agentRuntime.agentOrder ?? [];
  const sortedIds = [
    ...configuredOrder.filter((id) => id in profiles),
    ...Object.keys(profiles)
      .filter((id) => !configuredOrder.includes(id))
      .sort(),
  ];

  const [selectedId, setSelectedId] = useState<string>(() => {
    const candidates: Array<string | null> = [lastSelectedSourceId];
    try {
      candidates.push(window.localStorage.getItem(SELECTED_SOURCE_STORAGE_KEY));
    } catch {
      // ignore storage errors
    }
    for (const saved of candidates) {
      if (saved === GLOBAL_CARD_ID || (saved && saved in profiles)) {
        return saved;
      }
    }
    return sortedIds[0] ?? GLOBAL_CARD_ID;
  });
  const [cardsExpanded, setCardsExpanded] = useState(false);
  const cardsRowRef = useRef<HTMLDivElement | null>(null);
  const soundRowRef = useRef<HTMLDivElement | null>(null);
  const hasAlignedCardRowRef = useRef(false);
  const [cardDragFrom, setCardDragFrom] = useState<string | null>(null);
  const [cardDragOver, setCardDragOver] = useState<string | null>(null);
  const suppressCardClickRef = useRef(false);
  const [globalDisplayOpen, setGlobalDisplayOpen] = useState(false);
  const [registry, setRegistry] = useState<RegistryState | null>(null);
  const [registrySyncing, setRegistrySyncing] = useState(false);
  const [registrySyncHint, setRegistrySyncHint] = useState<string | null>(null);
  const [activeStateKey, setActiveStateKey] = useState<string>('working');
  const [addingCustomState, setAddingCustomState] = useState(false);
  const [newStateKey, setNewStateKey] = useState('');
  const [newStateLabel, setNewStateLabel] = useState('');
  const [newStateBehavior, setNewStateBehavior] = useState<AgentStateBehavior>('active');
  const [newStateError, setNewStateError] = useState<string | null>(null);
  const [newAgentError, setNewAgentError] = useState<string | null>(null);
  const [externalGuideOpen, setExternalGuideOpen] = useState(false);
  const [guideExternalId, setGuideExternalId] = useState<string>('');
  const [externalGuideHint, setExternalGuideHint] = useState<string | null>(null);
  const [externalSimBusy, setExternalSimBusy] = useState(false);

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

  useEffect(() => {
    const el = cardsRowRef.current;
    if (!el || cardsExpanded) return;
    const handleWheel = (e: WheelEvent) => {
      // 在横向滚动区域内完全屏蔽窗口纵向滚动，将滚轮转为横向滚动
      if (e.deltaY !== 0 || e.deltaX !== 0) {
        e.preventDefault();
        e.stopPropagation();
        el.scrollLeft += Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      }
    };
    el.addEventListener('wheel', handleWheel, { passive: false });
    return () => el.removeEventListener('wheel', handleWheel);
  }, [cardsExpanded]);

  useEffect(() => {
    const el = soundRowRef.current;
    if (!el) return;
    const handleWheel = (e: WheelEvent) => {
      // 仅在音效标签超出单行宽度（存在自定义音效）时转为横向滚动，平时不拦截页面纵滚
      if (el.scrollWidth <= el.clientWidth) return;
      if (e.deltaY !== 0 || e.deltaX !== 0) {
        e.preventDefault();
        e.stopPropagation();
        el.scrollLeft += Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      }
    };
    el.addEventListener('wheel', handleWheel, { passive: false });
    return () => el.removeEventListener('wheel', handleWheel);
  }, [selectedId]);
  const [activeColorPopover, setActiveColorPopover] = useState<
    'status_text' | 'status_bar' | 'source_chip' | 'timer_chip' | 'parallel_chip' | null
  >(null);
  const previewContainerRef = useRef<HTMLDivElement | null>(null);
  const [addingCustom, setAddingCustom] = useState(false);
  const [newAgentId, setNewAgentId] = useState('');
  const [newAgentLabel, setNewAgentLabel] = useState('');

  // 硬件已保存的图片/GIF 槽位与内置表情目录回读状态
  const [hwFaces, setHwFaces] = useState<HardwareFaceResources | null>(null);
  const [hwFacesLoading, setHwFacesLoading] = useState(false);
  const [fontCharset, setFontCharset] = useState<DeviceFontCharsetInfo | null>(null);
  const [sourceDraft, setSourceDraft] = useState<string>('');
  const [titleDraft, setTitleDraft] = useState<string>('');
  const [stepsPrefixDraft, setStepsPrefixDraft] = useState<string>(' [');
  const [stepsSuffixDraft, setStepsSuffixDraft] = useState<string>(']');
  const [parallelPrefixDraft, setParallelPrefixDraft] = useState<string>('#');
  const [parallelSuffixDraft, setParallelSuffixDraft] = useState<string>('');
  const sourceComposingRef = useRef(false);
  const titleComposingRef = useRef(false);
  const stepsPrefixComposingRef = useRef(false);
  const stepsSuffixComposingRef = useRef(false);
  const parallelPrefixComposingRef = useRef(false);
  const parallelSuffixComposingRef = useRef(false);
  const [blockedHint, setBlockedHint] = useState<string | null>(null);
  const blockedTimerRef = useRef<number | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [pickerTab, setPickerTab] = useState<'all' | 'media' | 'face' | 'icon'>('all');
  const [plDragFrom, setPlDragFrom] = useState<number | null>(null);
  const [plDragOver, setPlDragOver] = useState<number | null>(null);
  const [previewPlayingId, setPreviewPlayingId] = useState<number | null>(null);
  const [statusPreviewBusy, setStatusPreviewBusy] = useState(false);
  const [statusPreviewSent, setStatusPreviewSent] = useState(false);

  // Agent_Status_Runtime 实时连接与配置入口状态
  const [ingress, setIngress] = useState<AgentIngressSnapshot | null>(null);
  const [serviceConfigOpen, setServiceConfigOpen] = useState(false);
  const [runtimeDirDraft, setRuntimeDirDraft] = useState<string>(
    () => config.agentRuntime.runtimeDir ?? '',
  );
  const [reconnecting, setReconnecting] = useState(false);
  const [serviceBusy, setServiceBusy] = useState<
    'stop' | 'restart' | 'check_update' | 'install' | 'uninstall' | null
  >(null);
  const [runtimeUpdateInfo, setRuntimeUpdateInfo] = useState<RuntimeUpdateInfo | null>(null);
  const [runtimeManageProgress, setRuntimeManageProgress] =
    useState<RuntimeManageProgressEvent | null>(null);
  const [runtimeUninstallConfirm, setRuntimeUninstallConfirm] = useState(false);
  const [logFilter, setLogFilter] = useState<'all' | 'ingress' | 'push' | 'system'>('all');
  const [logsExpanded, setLogsExpanded] = useState(false);
  const [logActionHint, setLogActionHint] = useState<string | null>(null);
  const [serviceActionMsg, setServiceActionMsg] = useState<{
    text: string;
    isError?: boolean;
  } | null>(null);

  useEffect(() => {
    setRuntimeDirDraft(config.agentRuntime.runtimeDir ?? '');
  }, [config.agentRuntime.runtimeDir]);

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

  const notifyBlockedChars = (fieldName: string, blocked: string[]) => {
    if (blocked.length === 0) return;
    if (blockedTimerRef.current !== null) {
      window.clearTimeout(blockedTimerRef.current);
    }
    setBlockedHint(`${fieldName}已拦截不支持的字符：${blocked.join(' ')}`);
    blockedTimerRef.current = window.setTimeout(() => {
      setBlockedHint(null);
      blockedTimerRef.current = null;
    }, 2600);
  };

  useEffect(() => {
    if (!activeColorPopover) return;
    const handleOutside = (e: MouseEvent) => {
      if (
        previewContainerRef.current &&
        !previewContainerRef.current.contains(e.target as Node)
      ) {
        setActiveColorPopover(null);
      }
    };
    window.addEventListener('mousedown', handleOutside);
    return () => window.removeEventListener('mousedown', handleOutside);
  }, [activeColorPopover]);

  useEffect(() => {
    let active = true;
    const poll = () => {
      void getAgentIngressStatus()
        .then((snap) => {
          if (active) setIngress(snap);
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

  const flashServiceMsg = (text: string, isError = false) => {
    setServiceActionMsg({ text, isError });
    window.setTimeout(() => {
      setServiceActionMsg((cur) => (cur?.text === text ? null : cur));
    }, 3500);
  };

  const handleReconnect = async () => {
    setReconnecting(true);
    try {
      const snap = await reconnectAgentRuntime();
      setIngress(snap);
      if (snap.status === 'connected') {
        flashServiceMsg('已连接到 Agent 监控服务');
      } else {
        flashServiceMsg(`检测完成：${snap.statusLabel}`, snap.status !== 'connecting');
      }
    } catch (e) {
      flashServiceMsg(`重连失败: ${String(e)}`, true);
    } finally {
      setReconnecting(false);
    }
  };

  const handleOpenRuntimeDir = async () => {
    try {
      await openAgentRuntimeDir();
    } catch (e) {
      flashServiceMsg(`打开目录失败: ${String(e)}`, true);
    }
  };

  const handleStopRuntime = async () => {
    setServiceBusy('stop');
    try {
      const snap = await stopAgentRuntime();
      setIngress(snap);
      flashServiceMsg('已停止 Agent 监控服务');
    } catch (e) {
      flashServiceMsg(`停止服务失败: ${String(e)}`, true);
    } finally {
      setServiceBusy(null);
    }
  };

  const handleRestartRuntime = async () => {
    setServiceBusy('restart');
    try {
      const snap = await restartAgentRuntime();
      setIngress(snap);
      flashServiceMsg(
        snap.status === 'connected'
          ? '已重启并重新连接到 Agent 监控服务'
          : '正在重启服务，等待重新连接…',
      );
    } catch (e) {
      flashServiceMsg(`重启服务失败: ${String(e)}`, true);
    } finally {
      setServiceBusy(null);
    }
  };

  const handleCheckRuntimeUpdate = async (silent = false) => {
    if (!silent) {
      setServiceBusy('check_update');
    }
    try {
      const info = await checkRuntimeUpdate();
      setRuntimeUpdateInfo(info);
      if (!silent) {
        if (!info.installed) {
          flashServiceMsg(
            info.latestVersion
              ? `尚未安装监控服务，云端最新 v${info.latestVersion} 可一键安装`
              : '尚未安装监控服务',
          );
        } else if (info.hasUpdate) {
          flashServiceMsg(
            `发现监控服务新版本：v${info.currentVersion ?? '?'} → v${info.latestVersion ?? '?'}`,
          );
        } else {
          flashServiceMsg(`Agent 监控服务已是最新（v${info.currentVersion ?? info.latestVersion ?? '?'}）`);
        }
      }
    } catch (e) {
      if (!silent) {
        flashServiceMsg(`检查监控服务更新失败: ${String(e)}`, true);
      }
    } finally {
      if (!silent) {
        setServiceBusy(null);
      }
    }
  };

  const handleInstallOrUpdateRuntime = async () => {
    setServiceBusy('install');
    setRuntimeUninstallConfirm(false);
    setRuntimeManageProgress({
      action: runtimeUpdateInfo?.installed ? 'update' : 'install',
      stage: 'checking',
      downloadedBytes: 0,
      message: '正在准备下载监控服务安装包…',
    });
    try {
      const msg = await installOrUpdateRuntime();
      flashServiceMsg(msg);
      const [snap, info] = await Promise.all([
        getAgentIngressStatus().catch(() => null),
        checkRuntimeUpdate().catch(() => null),
      ]);
      if (snap) setIngress(snap);
      if (info) setRuntimeUpdateInfo(info);
    } catch (e) {
      flashServiceMsg(String(e), true);
    } finally {
      setServiceBusy(null);
    }
  };

  const handleUninstallRuntime = async () => {
    setServiceBusy('uninstall');
    setRuntimeUninstallConfirm(false);
    setRuntimeManageProgress({
      action: 'uninstall',
      stage: 'uninstalling',
      downloadedBytes: 0,
      message: '正在停止并卸载 Agent 监控服务…',
    });
    try {
      const msg = await uninstallRuntime();
      flashServiceMsg(msg);
      const [snap, info] = await Promise.all([
        getAgentIngressStatus().catch(() => null),
        checkRuntimeUpdate().catch(() => null),
      ]);
      if (snap) setIngress(snap);
      if (info) setRuntimeUpdateInfo(info);
    } catch (e) {
      flashServiceMsg(String(e), true);
    } finally {
      setServiceBusy(null);
    }
  };

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void onRuntimeManageProgress((ev) => {
      setRuntimeManageProgress(ev);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (serviceConfigOpen && !runtimeUpdateInfo) {
      void handleCheckRuntimeUpdate(true);
    }
  }, [serviceConfigOpen]);

  const flashLogHint = (text: string) => {
    setLogActionHint(text);
    window.setTimeout(() => {
      setLogActionHint((cur) => (cur === text ? null : cur));
    }, 3000);
  };

  const handleClearLogs = async () => {
    try {
      await clearAgentStatusLogs();
      setIngress((prev) => (prev ? { ...prev, recentLogs: [] } : prev));
      flashLogHint('已清空日志');
    } catch {
      // ignore
    }
  };

  const formatLogTime = (tsMs: number): string => {
    const d = new Date(tsMs);
    const pad = (n: number, len = 2) => String(n).padStart(len, '0');
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  };

  const formatLogDateTime = (tsMs: number): string => {
    const d = new Date(tsMs);
    const pad = (n: number, len = 2) => String(n).padStart(len, '0');
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${formatLogTime(tsMs)}`;
  };

  const allLogs: AgentStatusLogEntry[] = ingress?.recentLogs ?? [];
  const filteredChronological =
    logFilter === 'all' ? allLogs : allLogs.filter((item) => item.channel === logFilter);
  const visibleLogs = filteredChronological.slice().reverse();

  const buildLogExportText = (entries: AgentStatusLogEntry[]): string =>
    entries
      .map((entry) => {
        const ch =
          entry.channel === 'push' ? '推送' : entry.channel === 'ingress' ? '传入' : '系统';
        const agentPart = entry.agentId ? ` [${entry.agentId}]` : '';
        const dataPart = entry.dataPreview ? ` | ${entry.dataPreview}` : '';
        return `[${formatLogDateTime(entry.timestampMs)}] [${ch}]${agentPart} [${entry.eventType}] ${entry.summary}${dataPart}`;
      })
      .join('\n');

  const handleCopyLogs = async () => {
    if (filteredChronological.length === 0) return;
    const text = buildLogExportText(filteredChronological);
    try {
      await navigator.clipboard.writeText(text);
      flashLogHint(`已复制 ${filteredChronological.length} 条日志`);
    } catch {
      // WebView2 剪贴板回退
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
      flashLogHint(`已复制 ${filteredChronological.length} 条日志`);
    }
  };

  const handleExportLogs = async () => {
    if (filteredChronological.length === 0) return;
    const text = buildLogExportText(filteredChronological);
    try {
      const savedPath = await exportAgentStatusLogs(text);
      const shortName = savedPath.split(/[/\\]/).pop() ?? savedPath;
      flashLogHint(`已导出: ${shortName}`);
    } catch (e) {
      flashLogHint(`导出失败: ${String(e)}`);
    }
  };

  const handleSaveRuntimeDir = (nextDir: string | null) => {
    const cleaned = nextDir?.trim() ? nextDir.trim() : null;
    onUpdateConfig((c) => ({
      ...c,
      agentRuntime: {
        ...c.agentRuntime,
        runtimeDir: cleaned,
      },
    }));
    flashServiceMsg(cleaned ? '已更新发现目录并重新检测' : '已恢复默认发现目录');
    window.setTimeout(() => {
      void getAgentIngressStatus()
        .then(setIngress)
        .catch(() => {});
    }, 450);
  };

  const globalOverride: AgentGlobalOverrideConfig =
    config.agentRuntime.globalOverride ?? DEFAULT_GLOBAL_OVERRIDE;
  const isGlobalSelected = selectedId === GLOBAL_CARD_ID;
  const effectiveSelectedId = isGlobalSelected
    ? GLOBAL_CARD_ID
    : selectedId in profiles
      ? selectedId
      : (sortedIds[0] ?? GLOBAL_CARD_ID);

  useEffect(() => {
    lastSelectedSourceId = effectiveSelectedId;
    try {
      window.localStorage.setItem(SELECTED_SOURCE_STORAGE_KEY, effectiveSelectedId);
    } catch {
      // ignore storage errors
    }
  }, [effectiveSelectedId]);

  useEffect(() => {
    if (cardsExpanded) {
      hasAlignedCardRowRef.current = false;
      return;
    }
    const container = cardsRowRef.current;
    if (!container) return;

    const rafId = window.requestAnimationFrame(() => {
      const escaped =
        typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
          ? CSS.escape(effectiveSelectedId)
          : effectiveSelectedId.replace(/["\\]/g, '\\$&');
      const card = container.querySelector<HTMLElement>(`[data-source-card-id="${escaped}"]`);
      if (!card) {
        hasAlignedCardRowRef.current = true;
        return;
      }

      const containerRect = container.getBoundingClientRect();
      const cardRect = card.getBoundingClientRect();
      if (containerRect.width > 0 && cardRect.width > 0) {
        const pad = 2;
        const alreadyVisible =
          cardRect.left >= containerRect.left - pad &&
          cardRect.right <= containerRect.right + pad;
        if (!alreadyVisible) {
          const cardLeftInContent = cardRect.left - containerRect.left + container.scrollLeft;
          const targetLeft = Math.max(
            0,
            cardLeftInContent - (container.clientWidth - cardRect.width) / 2,
          );
          container.scrollTo({
            left: targetLeft,
            behavior: hasAlignedCardRowRef.current ? 'smooth' : 'auto',
          });
        }
      }
      hasAlignedCardRowRef.current = true;
    });

    return () => window.cancelAnimationFrame(rafId);
  }, [effectiveSelectedId, cardsExpanded, sortedIds.length]);
  const selectedProfile: AgentProfileConfig | undefined = isGlobalSelected
    ? {
        mode: 'hybrid',
        label: 'Agent Name',
        dotColor: globalOverride.dotColor,
        dotFollowBarColor: globalOverride.dotFollowBarColor ?? true,
        chipBgColor: globalOverride.chipBgColor,
        chipFgColor: globalOverride.chipFgColor,
        timerChipBgColor: globalOverride.timerChipBgColor,
        timerChipFgColor: globalOverride.timerChipFgColor,
        parallelChipBgColor: globalOverride.parallelChipBgColor,
        parallelChipFgColor: globalOverride.parallelChipFgColor,
        states: globalOverride.states,
      }
    : effectiveSelectedId
      ? profiles[effectiveSelectedId]
      : undefined;

  const updateGlobalOverride = (
    updater: (prev: AgentGlobalOverrideConfig) => AgentGlobalOverrideConfig,
  ) => {
    onUpdateConfig((c) => {
      const current = c.agentRuntime.globalOverride ?? DEFAULT_GLOBAL_OVERRIDE;
      return {
        ...c,
        agentRuntime: {
          ...c.agentRuntime,
          globalOverride: updater(current),
        },
      };
    });
  };

  const updateProfile = (
    agentId: string,
    updater: (prev: AgentProfileConfig) => AgentProfileConfig,
  ) => {
    if (agentId === GLOBAL_CARD_ID) {
      updateGlobalOverride((cur) => {
        const asProfile: AgentProfileConfig = {
          mode: 'hybrid',
          label: 'Agent Name',
          dotColor: cur.dotColor,
          dotFollowBarColor: cur.dotFollowBarColor ?? true,
          chipBgColor: cur.chipBgColor,
          chipFgColor: cur.chipFgColor,
          timerChipBgColor: cur.timerChipBgColor,
          timerChipFgColor: cur.timerChipFgColor,
          parallelChipBgColor: cur.parallelChipBgColor,
          parallelChipFgColor: cur.parallelChipFgColor,
          states: cur.states,
        };
        const next = updater(asProfile);
        return {
          ...cur,
          dotColor: next.dotColor,
          dotFollowBarColor: next.dotFollowBarColor,
          chipBgColor: next.chipBgColor,
          chipFgColor: next.chipFgColor,
          timerChipBgColor: next.timerChipBgColor,
          timerChipFgColor: next.timerChipFgColor,
          parallelChipBgColor: next.parallelChipBgColor,
          parallelChipFgColor: next.parallelChipFgColor,
          states: next.states,
        };
      });
      return;
    }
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
    stateKey: string,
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

  // 设备连接后自动回读硬件已保存的图片/GIF 槽位与内置表情目录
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

  const handleRefreshHwFaces = async () => {
    if (!summary.deviceConnected) return;
    setHwFacesLoading(true);
    try {
      const res = await getHardwareFaceResources(true);
      setHwFaces(res);
    } catch {
      // ignore
    } finally {
      setHwFacesLoading(false);
    }
  };

  const handlePreviewFace = async (wireId: number) => {
    if (!summary.deviceConnected) return;
    setPreviewPlayingId(wireId >>> 0);
    try {
      await previewHardwareFace(wireId >>> 0, 8000);
    } catch {
      // ignore
    } finally {
      window.setTimeout(() => {
        setPreviewPlayingId((cur) => (cur === (wireId >>> 0) ? null : cur));
      }, 1000);
    }
  };

  const mediaSlotList = hwFaces?.mediaSlots ?? [];
  const mediaSlotMap = useMemo(() => {
    const map = new Map<number, { slot: HardwareMediaSlotView; thumbUrl: string | null }>();
    for (const slot of mediaSlotList) {
      map.set(slot.slotIndex, {
        slot,
        thumbUrl: renderSgpkSlotThumbnail(slot, hwFaces?.mediaCrc32c ?? null),
      });
    }
    return map;
  }, [mediaSlotList, hwFaces?.mediaCrc32c]);

  const builtinFaces: readonly HardwareFaceCatalogItemView[] = useMemo(() => {
    if (hwFaces && hwFaces.builtinFaces.length > 0) {
      return hwFaces.builtinFaces;
    }
    return DEFAULT_BUILTIN_FACES;
  }, [hwFaces]);

  const builtinFaceMap = useMemo(() => {
    const map = new Map<number, HardwareFaceCatalogItemView>();
    for (const item of builtinFaces) {
      map.set(item.wireId >>> 0, item);
    }
    return map;
  }, [builtinFaces]);

  const builtinFaceItems = useMemo(
    () => builtinFaces.filter((f) => f.kind !== 'builtin-icon'),
    [builtinFaces],
  );
  const builtinIconItems = useMemo(
    () => builtinFaces.filter((f) => f.kind === 'builtin-icon'),
    [builtinFaces],
  );

  const formatWireIdShort = (rawId: number): string => {
    const u = normalizeFaceWireId(rawId);
    if (u === FACE_WIRE_AUTO) return 'AUTO';
    if (u === FACE_WIRE_RANDOM) return '随机';
    const slotIdx = customSlotIndexFromWireId(u);
    if (slotIdx !== null) return `#${String(slotIdx + 1).padStart(2, '0')}`;
    const builtin = builtinFaceMap.get(u);
    if (builtin) return formatBuiltinFaceLabel(builtin.key);
    return `0x${u.toString(16).toUpperCase()}`;
  };

  const appendPlaylistItem = (wireId: number) => {
    if (!effectiveSelectedId) return;
    const normalized = normalizeFaceWireId(wireId);
    updateStateRule(effectiveSelectedId, activeStateKey, (r) => {
      const prev = (r.faceIds ?? []).map(normalizeFaceWireId);
      if (prev.length >= AGENT_PLAYLIST_MAX) return r;
      return { ...r, faceIds: [...prev, normalized] };
    });
  };

  const removePlaylistItem = (index: number) => {
    if (!effectiveSelectedId) return;
    updateStateRule(effectiveSelectedId, activeStateKey, (r) => {
      const prev = (r.faceIds ?? []).map(normalizeFaceWireId);
      return { ...r, faceIds: prev.filter((_, i) => i !== index) };
    });
  };

  const reorderPlaylistItem = (fromIdx: number, toIdx: number) => {
    if (!effectiveSelectedId || fromIdx === toIdx) return;
    updateStateRule(effectiveSelectedId, activeStateKey, (r) => {
      const next = (r.faceIds ?? []).map(normalizeFaceWireId);
      if (fromIdx < 0 || fromIdx >= next.length || toIdx < 0 || toIdx >= next.length) {
        return r;
      }
      const [moved] = next.splice(fromIdx, 1);
      next.splice(toIdx, 0, moved);
      return { ...r, faceIds: next };
    });
  };

  const clearPlaylist = () => {
    if (!effectiveSelectedId) return;
    updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
      ...r,
      faceIds: [],
    }));
  };

  const fileMonitorSupportedSet = useMemo(() => {
    const caps = ingress?.capabilities ?? [];
    if (caps.length > 0) {
      return new Set(
        caps
          .filter((c) => c.source === 'file' || !c.source)
          .map((c) => c.agent.toLowerCase()),
      );
    }
    const regAgents = registry?.manifest.agents ?? [];
    return new Set(
      regAgents
        .filter((a) => a.supportsFileMonitor)
        .map((a) => a.id.toLowerCase()),
    );
  }, [ingress?.capabilities, registry?.manifest.agents]);

  const discoveredLocalIds = useMemo(() => {
    const found = new Set<string>();
    for (const cap of ingress?.capabilities ?? []) {
      const id = cap.agent.toLowerCase();
      if (id && !(id in profiles)) found.add(id);
    }
    for (const [id, live] of Object.entries(ingress?.agents ?? {})) {
      if (!(id in profiles) && live.sourceOrigin !== 'external') {
        found.add(id);
      }
    }
    return Array.from(found).sort();
  }, [ingress?.agents, ingress?.capabilities, profiles]);

  const discoveredExternalItems = useMemo(() => {
    const out: Array<{
      id: string;
      suggestedLabel?: string;
      discoveredStates: DiscoveredAgentState[];
    }> = [];
    for (const [id, live] of Object.entries(ingress?.agents ?? {})) {
      if (!(id in profiles) && live.sourceOrigin === 'external') {
        const discoveredStates = sortDiscoveredStates(
          Object.values(live.discoveredStates ?? {}),
        );
        out.push({ id, suggestedLabel: live.suggestedLabel, discoveredStates });
      }
    }
    return out.sort((a, b) => a.id.localeCompare(b.id));
  }, [ingress?.agents, profiles]);

  const totalDiscoveredCount = discoveredLocalIds.length + discoveredExternalItems.length;

  /** 完整展示 Runtime / 清单支持的全部本地监测来源（已添加的灰态标记，未添加的可点击添加） */
  const allLocalSupportedItems = useMemo(() => {
    const map = new Map<
      string,
      {
        id: string;
        label: string;
        dotColor: string;
        chipBgColor?: string;
        chipFgColor?: string;
        description?: string;
        added: boolean;
      }
    >();
    const regAgents = registry?.manifest.agents ?? [];
    for (const item of regAgents) {
      const id = item.id.toLowerCase();
      if (item.supportsFileMonitor || fileMonitorSupportedSet.has(id)) {
        map.set(id, {
          id,
          label: item.label,
          dotColor: item.dotColor,
          chipBgColor: item.chipBgColor,
          chipFgColor: item.chipFgColor,
          description: item.description,
          added: id in profiles,
        });
      }
    }
    for (const cap of ingress?.capabilities ?? []) {
      const id = cap.agent.toLowerCase();
      if (!id || map.has(id)) continue;
      map.set(id, {
        id,
        label: id.slice(0, 1).toUpperCase() + id.slice(1),
        dotColor: '#0EA5E9',
        added: id in profiles,
      });
    }
    for (const id of discoveredLocalIds) {
      if (!map.has(id)) {
        map.set(id, {
          id,
          label: id.slice(0, 1).toUpperCase() + id.slice(1),
          dotColor: '#0EA5E9',
          added: id in profiles,
        });
      }
    }
    return Array.from(map.values());
  }, [registry?.manifest.agents, ingress?.capabilities, discoveredLocalIds, fileMonitorSupportedSet, profiles]);

  const handleSyncRegistry = async () => {
    setRegistrySyncing(true);
    setRegistrySyncHint(null);
    try {
      const next = await syncRegistry(true);
      setRegistry(next);
      setRegistrySyncHint(`已同步规则清单 v${next.manifest.version}`);
    } catch (e) {
      setRegistrySyncHint(`同步失败：${String(e)}`);
    } finally {
      setRegistrySyncing(false);
    }
  };

  const addAgentProfile = (spec: {
    id: string;
    label: string;
    sourceType: AgentSourceType;
    dotColor?: string;
    chipBgColor?: string;
    chipFgColor?: string;
    extraStates?: Record<string, AgentStateOverride>;
  }): string | null => {
    const cleanId = spec.id
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9_-]/g, '');
    if (!cleanId) return '来源 ID 不能为空（仅支持小写字母、数字、下划线或连字符）';
    if (cleanId in profiles) {
      const existingType = resolveProfileSourceType(cleanId, profiles[cleanId]);
      return existingType === 'local'
        ? `ID "${cleanId}" 已被本地监测来源占用，请换一个独立外部 ID（如 ${cleanId}-ext）或先移除本地项`
        : `来源 ID "${cleanId}" 已存在`;
    }
    const cleanLabel = filterTextByFontCharset(
      spec.label.trim() || cleanId,
      fontCharset?.labelFont ?? null,
      Boolean(fontCharset?.supportsUtf8AndCustomAgent) || supportsBottomCanvas,
      16,
      supportsBottomCanvas,
    ).value;
    if (!cleanLabel) return '副屏显示名不能为空';

    const mode = spec.sourceType === 'local' ? 'file' : 'plugin';
    const initialStates: Record<string, AgentStateOverride> = {
      ...buildDefaultAgentStates(),
      ...(spec.extraStates ?? {}),
    };

    onUpdateConfig((c) => {
      const prevOrder = c.agentRuntime.agentOrder ?? sortedIds;
      const nextOrder = prevOrder.includes(cleanId) ? prevOrder : [...prevOrder, cleanId];
      return {
        ...c,
        agentRuntime: {
          ...c.agentRuntime,
          agentOrder: nextOrder,
          agentProfiles: {
            ...c.agentRuntime.agentProfiles,
            [cleanId]: {
              mode,
              sourceType: spec.sourceType,
              enabled: true,
              label: cleanLabel,
              dotColor: spec.dotColor ?? (spec.sourceType === 'external' ? '#0284C7' : '#0EA5E9'),
              dotFollowBarColor: true,
              chipBgColor: spec.chipBgColor ?? '#132433',
              chipFgColor: spec.chipFgColor ?? '#BAE6FD',
              states: initialStates,
            },
          },
        },
      };
    });
    setSelectedId(cleanId);
    setActiveStateKey('working');
    return null;
  };

  const handleAddLocalItem = (item: {
    id: string;
    label: string;
    dotColor: string;
    chipBgColor?: string;
    chipFgColor?: string;
  }) => {
    setNewAgentError(null);
    const err = addAgentProfile({
      id: item.id,
      label: item.label,
      sourceType: 'local',
      dotColor: item.dotColor,
      chipBgColor: item.chipBgColor,
      chipFgColor: item.chipFgColor,
    });
    if (err) setNewAgentError(err);
  };

  const handleAddCustomExternalAgent = () => {
    const err = addAgentProfile({
      id: newAgentId,
      label: newAgentLabel || newAgentId,
      sourceType: 'external',
    });
    if (err) {
      setNewAgentError(err);
      return;
    }
    setNewAgentError(null);
    setNewAgentId('');
    setNewAgentLabel('');
  };

  const handleDeleteAgent = (agentId: string) => {
    onUpdateConfig((c) => {
      const nextProfiles = { ...c.agentRuntime.agentProfiles };
      delete nextProfiles[agentId];
      const nextOrder = (c.agentRuntime.agentOrder ?? sortedIds).filter((id) => id !== agentId);
      return {
        ...c,
        agentRuntime: {
          ...c.agentRuntime,
          agentOrder: nextOrder,
          agentProfiles: nextProfiles,
        },
      };
    });
    if (selectedId === agentId) {
      const fallback = sortedIds.find((id) => id !== agentId) ?? GLOBAL_CARD_ID;
      setSelectedId(fallback);
    }
  };

  const handleReorderAgentCard = (fromId: string, toId: string) => {
    if (!fromId || !toId || fromId === toId) return;
    onUpdateConfig((c) => {
      const ids = Object.keys(c.agentRuntime.agentProfiles);
      const baseOrder = [
        ...(c.agentRuntime.agentOrder ?? []).filter((id) => id in c.agentRuntime.agentProfiles),
        ...ids.filter((id) => !(c.agentRuntime.agentOrder ?? []).includes(id)).sort(),
      ];
      const fromIdx = baseOrder.indexOf(fromId);
      const toIdx = baseOrder.indexOf(toId);
      if (fromIdx < 0 || toIdx < 0) return c;
      const nextOrder = [...baseOrder];
      const [moved] = nextOrder.splice(fromIdx, 1);
      nextOrder.splice(toIdx, 0, moved);
      return {
        ...c,
        agentRuntime: {
          ...c.agentRuntime,
          agentOrder: nextOrder,
        },
      };
    });
  };

  const handleCardPointerDown = (e: React.PointerEvent<HTMLDivElement>, agentId: string) => {
    if (!addingCustom || e.button !== 0) return;
    if ((e.target as HTMLElement).closest('[data-card-delete]')) return;

    const startX = e.clientX;
    const startY = e.clientY;
    let dragging = false;
    let currentOver: string | null = null;

    const onMove = (ev: PointerEvent) => {
      if (!dragging) {
        if (Math.hypot(ev.clientX - startX, ev.clientY - startY) < 5) return;
        dragging = true;
        setCardDragFrom(agentId);
        document.body.style.cursor = 'grabbing';
        document.body.style.userSelect = 'none';
      }
      const el = document.elementFromPoint(ev.clientX, ev.clientY);
      const hitId = el?.closest<HTMLElement>('[data-agent-card-id]')?.dataset.agentCardId ?? null;
      if (hitId !== currentOver) {
        currentOver = hitId;
        setCardDragOver(hitId);
      }
    };

    const onUp = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      window.removeEventListener('pointercancel', onUp);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      if (dragging) {
        suppressCardClickRef.current = true;
        window.setTimeout(() => {
          suppressCardClickRef.current = false;
        }, 0);
        if (currentOver && currentOver !== agentId) {
          handleReorderAgentCard(agentId, currentOver);
        }
      }
      setCardDragFrom(null);
      setCardDragOver(null);
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    window.addEventListener('pointercancel', onUp);
  };

  const effectiveStatus = ingress?.status ?? (summary.agentRuntimeConnected ? 'connected' : 'not_installed');
  const effectiveStatusLabel =
    ingress?.statusLabel ?? (summary.agentRuntimeConnected ? '已连接' : '未检测到服务');
  const isConnected = effectiveStatus === 'connected';
  const isConnecting = effectiveStatus === 'connecting';
  const isDisabled = !config.agentRuntime.enabled || effectiveStatus === 'disabled';
  const hasServiceIssue = config.agentRuntime.enabled && !isConnected && !isConnecting;

  const headerDotClass = isConnected
    ? 'bg-[#2fbf71]'
    : isConnecting
      ? 'bg-[#38bdf8] animate-pulse'
      : isDisabled
        ? 'bg-slate-300'
        : effectiveStatus === 'not_installed' || effectiveStatus === 'service_offline'
          ? 'bg-[#f5a524]'
          : 'bg-[#ef4444]';

  const getRepairSteps = (status: string): { title: string; steps: string[] } | null => {
    switch (status) {
      case 'not_installed':
        return {
          title: '未检测到 Agent 监控服务',
          steps: [
            '点击上方「一键安装服务」自动安装并启动监控服务。',
            '如果你已手动安装到自定义目录，请在下方填写服务数据目录并点击「保存路径」，然后点击「重新检测」。',
          ],
        };
      case 'service_offline':
        return {
          title: '监控服务未运行',
          steps: [
            '请点击上方「启动服务」或「重启服务」启动后台监控服务。',
            '启动完成后，点击上方「重新检测」即可恢复连接。',
          ],
        };
      case 'auth_error':
        return {
          title: '服务连接凭证已失效',
          steps: [
            '监控服务重启后会刷新本地连接凭证。',
            '请先点击上方「重新检测」刷新连接；如仍失败，请点击「重启服务」。',
          ],
        };
      case 'schema_mismatch':
        return {
          title: '监控服务版本不兼容',
          steps: [
            '当前安装的监控服务版本与 PeekBit 不匹配。',
            '请点击上方「检查更新」并升级监控服务至最新版本后重新连接。',
          ],
        };
      case 'config_error':
      case 'error':
        return {
          title: '服务连接异常',
          steps: [
            '监控服务连接配置异常，请尝试点击上方「重启服务」重新生成配置。',
            '也可点击上方「打开目录」检查本地配置文件，或重新安装监控服务。',
          ],
        };
      default:
        return null;
    }
  };

  const repairGuide = hasServiceIssue ? getRepairSteps(effectiveStatus) : null;

  const getStatusInfo = (
    agentId: string,
    profile: AgentProfileConfig,
  ): { text: string; dot: string; title?: string } => {
    const sourceType = resolveProfileSourceType(agentId, profile);
    const enabled = resolveProfileEnabled(profile);
    if (!enabled) {
      return { text: '已关闭', dot: 'bg-slate-300' };
    }

    const live: AgentLiveStatus | undefined = ingress?.agents?.[agentId.toLowerCase()];

    // 外部 HTTP 自主上报来源完全独立于本地 Agent_Status_Runtime
    if (sourceType === 'external') {
      if (!live || live.liveState === 'idle' || live.liveState === 'unknown') {
        if (!summary.bridgeListening) {
          return { text: '本地端口未监听', dot: 'bg-[#f5a524]' };
        }
        return {
          text: 'API 就绪 · 等待上报',
          dot: 'bg-sky-500',
          title: `POST http://127.0.0.1:${summary.bridgePort || 17307}/v1/agent/report`,
        };
      }
      const sessionSuffix = live.activeSessions > 0 ? ` · ${live.activeSessions} 会话` : '';
      const stMeta = resolveStateDefaultMeta(live.liveState, profile.states?.[live.liveState]);
      const stLabel = profile.states?.[live.liveState]?.customTitle?.trim() || stMeta.label;
      const dotCls =
        stMeta.behavior === 'attention'
          ? 'bg-[#f5a524] animate-pulse'
          : stMeta.behavior === 'terminal_error'
            ? 'bg-[#ef4444]'
            : stMeta.behavior === 'terminal'
              ? 'bg-[#2fbf71]'
              : 'bg-[#38bdf8] animate-pulse';
      return {
        text: `${stLabel}${sessionSuffix}`,
        dot: dotCls,
        title: live.lastFactKind ? `最近上报: ${live.lastFactKind}` : undefined,
      };
    }

    // 本地监测来源：跟随 Agent_Status_Runtime 状态
    if (!config.agentRuntime.enabled) {
      return { text: '本地监控已关闭', dot: 'bg-slate-300' };
    }
    if (!isConnected) {
      if (isConnecting) {
        return { text: '连接服务中…', dot: 'bg-[#38bdf8] animate-pulse' };
      }
      if (effectiveStatus === 'not_installed') {
        return { text: '未检测到服务', dot: 'bg-[#f5a524]' };
      }
      if (effectiveStatus === 'service_offline') {
        return { text: '服务未运行', dot: 'bg-[#f5a524]' };
      }
      return { text: '服务连接异常', dot: 'bg-[#ef4444]' };
    }

    if (!live) {
      return { text: '已连接 · 等待活动', dot: 'bg-[#2fbf71]' };
    }

    const sessionSuffix = live.activeSessions > 0 ? ` · ${live.activeSessions} 会话` : '';
    const tooltip = [
      live.healthDetail ? `状态说明: ${live.healthDetail}` : null,
      live.lastFactKind ? `最近事件: ${live.lastFactKind}` : null,
    ]
      .filter(Boolean)
      .join(' | ');

    switch (live.liveState) {
      case 'working':
        return {
          text: `工作中${sessionSuffix}`,
          dot: 'bg-[#38bdf8] animate-pulse',
          title: tooltip || undefined,
        };
      case 'waiting_confirmation':
        return {
          text: `等待确认${sessionSuffix}`,
          dot: 'bg-[#f5a524] animate-pulse',
          title: tooltip || undefined,
        };
      case 'completed':
        return {
          text: `已完成${sessionSuffix}`,
          dot: 'bg-[#2fbf71]',
          title: tooltip || undefined,
        };
      case 'failed':
        return {
          text: `执行失败${sessionSuffix}`,
          dot: 'bg-[#ef4444]',
          title: tooltip || undefined,
        };
      case 'interrupted':
        return {
          text: `已中断${sessionSuffix}`,
          dot: 'bg-[#a855f7]',
          title: tooltip || undefined,
        };
      case 'idle':
        if (live.health === 'unavailable') {
          return {
            text: '监测不可用',
            dot: 'bg-[#ef4444]',
            title: tooltip || undefined,
          };
        }
        if (live.health === 'degraded') {
          return {
            text: '监测降级',
            dot: 'bg-[#f5a524]',
            title: tooltip || undefined,
          };
        }
        return {
          text: `监测中 · 空闲${sessionSuffix}`,
          dot: 'bg-[#2fbf71]',
          title: tooltip || undefined,
        };
      default:
        if (live.health === 'unavailable') {
          return { text: '监测不可用', dot: 'bg-[#ef4444]', title: tooltip || undefined };
        }
        if (live.health === 'degraded') {
          return { text: '监测降级', dot: 'bg-[#f5a524]', title: tooltip || undefined };
        }
        if (live.health === 'healthy') {
          return { text: '监测就绪', dot: 'bg-[#2fbf71]', title: tooltip || undefined };
        }
        return { text: '已接入 · 待事件', dot: 'bg-[#2fbf71]', title: tooltip || undefined };
    }
  };

  const selectedSourceType: AgentSourceType =
    !isGlobalSelected && selectedProfile
      ? resolveProfileSourceType(effectiveSelectedId, selectedProfile)
      : 'local';
  const isExternalSelected = !isGlobalSelected && selectedSourceType === 'external';
  const selectedProfileEnabled =
    !isGlobalSelected && selectedProfile ? resolveProfileEnabled(selectedProfile) : true;

  const orderedStateKeys = useMemo(() => {
    if (!selectedProfile) return STATE_TABS.map((t) => t.key as string);
    return listOrderedStateKeys(selectedProfile, isExternalSelected);
  }, [selectedProfile, isExternalSelected]);

  useEffect(() => {
    if (!orderedStateKeys.includes(activeStateKey)) {
      setActiveStateKey(orderedStateKeys[0] ?? 'working');
    }
  }, [orderedStateKeys, activeStateKey]);

  useEffect(() => {
    setAddingCustomState(false);
    setNewStateError(null);
  }, [effectiveSelectedId]);

  const externalSourceIds = useMemo(
    () =>
      sortedIds.filter(
        (id) => resolveProfileSourceType(id, profiles[id]) === 'external',
      ),
    [sortedIds, profiles],
  );
  const targetExternalId = isExternalSelected
    ? effectiveSelectedId
    : guideExternalId && externalSourceIds.includes(guideExternalId)
      ? guideExternalId
      : '';
  const targetExternalProfile = targetExternalId ? profiles[targetExternalId] : undefined;
  const targetExternalStateKey = isExternalSelected ? activeStateKey : 'working';
  const targetExternalRule: AgentStateOverride =
    targetExternalProfile?.states?.[targetExternalStateKey] ?? {};
  const targetExternalStateMeta = resolveStateDefaultMeta(
    targetExternalStateKey,
    targetExternalRule,
  );
  const targetExternalStateTitle =
    targetExternalRule.customTitle?.trim() || targetExternalStateMeta.label;
  const targetExternalEnabled = targetExternalProfile
    ? resolveProfileEnabled(targetExternalProfile)
    : false;
  const targetExternalStateEnabled = targetExternalRule.enabled ?? true;
  const isLocalOverriddenByGlobal =
    !isGlobalSelected && !isExternalSelected && globalOverride.enabled;

  const currentStateRule: AgentStateOverride = selectedProfile?.states?.[activeStateKey] ?? {};
  const stateTabMeta = resolveStateDefaultMeta(activeStateKey, currentStateRule);
  const currentStateEnabled = currentStateRule.enabled ?? true;
  const displayStateTitle = currentStateRule.customTitle?.trim() || stateTabMeta.label;

  const flashExternalHint = (text: string) => {
    setExternalGuideHint(text);
    window.setTimeout(() => {
      setExternalGuideHint((cur) => (cur === text ? null : cur));
    }, 3200);
  };

  const copyTextSafe = async (text: string, okMsg: string) => {
    try {
      await navigator.clipboard.writeText(text);
      flashExternalHint(okMsg);
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      document.body.removeChild(ta);
      flashExternalHint(okMsg);
    }
  };

  const pendingDiscoveredStates = useMemo(() => {
    if (!isExternalSelected || !effectiveSelectedId) return [];
    const live = ingress?.agents?.[effectiveSelectedId];
    if (!live?.discoveredStates) return [];
    const existingSet = new Set(orderedStateKeys);
    return sortDiscoveredStates(
      Object.values(live.discoveredStates).filter((item) => !existingSet.has(item.key)),
    );
  }, [isExternalSelected, effectiveSelectedId, ingress?.agents, orderedStateKeys]);

  const availablePresetStates = useMemo(() => {
    if (!isExternalSelected) return [];
    const existingSet = new Set(orderedStateKeys);
    const discoveredKeys = new Set(pendingDiscoveredStates.map((d) => d.key));
    return RECOMMENDED_EXTENDED_STATES.filter(
      (item) => !existingSet.has(item.key) && !discoveredKeys.has(item.key),
    );
  }, [isExternalSelected, orderedStateKeys, pendingDiscoveredStates]);

  const handleQuickAddExternalStates = (
    items: Array<{
      key: string;
      label?: string;
      behavior?: string;
      barColor?: string;
      maxDisplaySeconds?: number;
      staleTimeoutSeconds?: number;
    }>,
    selectAdded = true,
  ) => {
    if (!isExternalSelected || !selectedProfile || items.length === 0) return;
    const addedKeys: string[] = [];
    updateProfile(effectiveSelectedId, (p) => {
      const nextStates: Record<string, AgentStateOverride> = { ...(p.states ?? {}) };
      for (const item of items) {
        const cleanKey = item.key
          .trim()
          .toLowerCase()
          .replace(/[^a-z0-9_-]/g, '');
        if (!cleanKey || cleanKey === 'idle' || cleanKey in nextStates) continue;
        nextStates[cleanKey] = buildStateOverrideFromSpec({
          ...item,
          key: cleanKey,
        });
        addedKeys.push(cleanKey);
      }
      return { ...p, states: nextStates };
    });
    if (selectAdded && addedKeys.length > 0) {
      setActiveStateKey(addedKeys[0]);
    }
    setNewStateError(null);
  };

  const handleAddExternalState = () => {
    if (!isExternalSelected || !selectedProfile) return;
    const cleanKey = newStateKey
      .trim()
      .toLowerCase()
      .replace(/[^a-z0-9_-]/g, '');
    if (!cleanKey || cleanKey === 'idle') {
      setNewStateError('状态标识需为小写字母/数字/_/-，且不能为 idle');
      return;
    }
    if (cleanKey.length > 48) {
      setNewStateError('状态标识不能超过 48 字符');
      return;
    }
    if (orderedStateKeys.includes(cleanKey)) {
      setNewStateError(`状态 "${cleanKey}" 已存在`);
      return;
    }
    const behMeta =
      STATE_BEHAVIOR_OPTIONS.find((b) => b.value === newStateBehavior) ?? STATE_BEHAVIOR_OPTIONS[0];
    const cleanTitle = newStateLabel.trim() || cleanKey;

    updateProfile(effectiveSelectedId, (p) => ({
      ...p,
      states: {
        ...(p.states ?? {}),
        [cleanKey]: {
          enabled: true,
          behavior: newStateBehavior,
          faceIds: [0],
          barColor: behMeta.defaultBar,
          maxDisplaySeconds: behMeta.defaultMaxSec,
          staleTimeoutSeconds: behMeta.defaultTimeoutSec,
          customTitle: cleanTitle,
        },
      },
    }));
    setActiveStateKey(cleanKey);
    setNewStateKey('');
    setNewStateLabel('');
    setNewStateError(null);
    setAddingCustomState(false);
  };

  const handleDeleteCustomState = (stateKey: string) => {
    if (!isExternalSelected) return;
    updateProfile(effectiveSelectedId, (p) => {
      const nextStates = { ...(p.states ?? {}) };
      delete nextStates[stateKey];
      return { ...p, states: nextStates };
    });
    setActiveStateKey('working');
  };
  const supportsUtf8Charset =
    Boolean(fontCharset?.supportsUtf8AndCustomAgent) || supportsBottomCanvas;
  const showActionSteps = config.agentRuntime.showActionSteps ?? true;
  const actionStepsPrefix = config.agentRuntime.actionStepsPrefix ?? ' [';
  const actionStepsSuffix = config.agentRuntime.actionStepsSuffix ?? ']';
  const showParallelCount = config.agentRuntime.showParallelCount ?? true;
  const showParallelWhenSingle = config.agentRuntime.showParallelWhenSingle ?? false;
  const parallelCountPrefix = config.agentRuntime.parallelCountPrefix ?? '#';
  const parallelCountSuffix = config.agentRuntime.parallelCountSuffix ?? '';

  useEffect(() => {
    if (!sourceComposingRef.current) {
      setSourceDraft(selectedProfile?.label ?? '');
    }
  }, [effectiveSelectedId, selectedProfile?.label]);

  useEffect(() => {
    if (!titleComposingRef.current) {
      setTitleDraft(currentStateRule.customTitle ?? '');
    }
  }, [effectiveSelectedId, activeStateKey, currentStateRule.customTitle]);

  useEffect(() => {
    if (!stepsPrefixComposingRef.current) {
      setStepsPrefixDraft(actionStepsPrefix);
    }
  }, [actionStepsPrefix]);

  useEffect(() => {
    if (!stepsSuffixComposingRef.current) {
      setStepsSuffixDraft(actionStepsSuffix);
    }
  }, [actionStepsSuffix]);

  useEffect(() => {
    if (!parallelPrefixComposingRef.current) {
      setParallelPrefixDraft(parallelCountPrefix);
    }
  }, [parallelCountPrefix]);

  const chipCjkFont = config.bottomCanvasFonts?.cjkFontFamily ?? 'ZCOOL KuaiLe';
  const chipAsciiFont = config.bottomCanvasFonts?.asciiFontFamily ?? 'Quantico';
  const agentTitleCjkFont =
    config.bottomCanvasFonts?.agentTitleCjkFontFamily ?? 'ZCOOL KuaiLe';
  const agentTitleAsciiFont =
    config.bottomCanvasFonts?.agentTitleAsciiFontFamily ?? 'Quantico';

  useEffect(() => {
    if (!parallelSuffixComposingRef.current) {
      setParallelSuffixDraft(parallelCountSuffix);
    }
  }, [parallelCountSuffix]);
  const barColor = currentStateRule.barColor ?? stateTabMeta.defaultBar;
  const textTopColor = currentStateRule.textTopColor ?? '#FFFFFF';
  const textBottomColor = currentStateRule.textBottomColor ?? '#86D2FF';
  const faceIds = currentStateRule.faceIds ?? [];
  const maxSec = currentStateRule.maxDisplaySeconds ?? stateTabMeta.defaultSec;
  const staleTimeoutSec =
    currentStateRule.staleTimeoutSeconds ?? stateTabMeta.defaultTimeoutSec;
  const sourceChipBg = selectedProfile?.chipBgColor ?? '#2A384C';
  const sourceChipFg = selectedProfile?.chipFgColor ?? '#F8FAFC';
  const timerChipBg = selectedProfile?.timerChipBgColor ?? sourceChipBg;
  const timerChipFg = selectedProfile?.timerChipFgColor ?? sourceChipFg;
  const parallelChipBg = selectedProfile?.parallelChipBgColor ?? sourceChipBg;
  const parallelChipFg = selectedProfile?.parallelChipFgColor ?? sourceChipFg;

  return (
    <div className="flex flex-col gap-3.5">
      {/* 1. 顶部本地监控服务状态栏（明确仅影响本地自动监测，外部插件独立运行） */}
      <section className="mica-card flex flex-col rounded-[14px]">
        {/* 顶部 Runtime 连接状态行 */}
        <div className="flex items-center justify-between gap-3 px-4 py-2.5">
          <div className="min-w-0">
            <div className="flex items-center gap-2 text-[13px] font-semibold text-slate-900">
              <span className={`h-2 w-2 shrink-0 rounded-full ${headerDotClass}`} />
              <span className="truncate">本地监控服务</span>
              <span
                className={`shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-medium ${
                  isConnected
                    ? 'bg-emerald-500/12 text-emerald-700'
                    : isDisabled
                      ? 'bg-slate-200/80 text-slate-500'
                      : 'bg-amber-500/15 text-amber-800'
                }`}
              >
                {effectiveStatusLabel}
              </span>
            </div>
            <p className="mt-0.5 truncate font-mono-num text-[11px] text-slate-500">
              {isConnected
                ? `仅用于本地自动监测（外部插件不受影响） · ${ingress?.runtimeVersion ? `v${ingress.runtimeVersion} · ` : ''}已接收 ${ingress?.factCount ?? 0} 条事件`
                : '仅用于本地自动监测，外部插件不受此开关影响 · 点击右侧按钮安装或诊断'}
            </p>
          </div>

          <div className="flex shrink-0 items-center gap-2.5">
            <button
              type="button"
              title="Agent 监控服务配置与修复指引"
              aria-label="打开 Agent 监控服务配置与修复指引"
              aria-expanded={serviceConfigOpen}
              onClick={() => setServiceConfigOpen((v) => !v)}
              className={`relative flex h-8 w-8 cursor-pointer items-center justify-center rounded-[9px] border transition ${
                serviceConfigOpen
                  ? 'border-[#ff5b1c]/50 bg-[#ff5b1c]/12 text-[#ff5b1c]'
                  : 'border-black/[0.08] bg-white/70 text-slate-700 hover:border-slate-300 hover:bg-white hover:text-slate-950'
              }`}
            >
              <VerticalSlidersIcon className="h-[17px] w-[17px]" />
              {hasServiceIssue && (
                <span className="absolute -right-0.5 -top-0.5 h-2 w-2 rounded-full bg-[#ff5b1c] ring-2 ring-white" />
              )}
            </button>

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
          </div>
        </div>

        {/* 展开的服务配置与修复指引区 */}
        {serviceConfigOpen && (
          <div className="flex flex-col gap-3 border-t border-black/[0.06] bg-black/[0.02] px-4 py-3.5">
            {/* 顶栏：精简标题 + 单行不折行操作按钮组 */}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex shrink-0 items-center gap-2">
                <VerticalSlidersIcon className="h-3.5 w-3.5 text-[#ff5b1c]" />
                <span className="text-[12.5px] font-semibold text-slate-800">
                  服务诊断与控制
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  disabled={reconnecting || serviceBusy !== null}
                  onClick={() => void handleReconnect()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 disabled:opacity-50"
                >
                  <RefreshCw className={`h-3 w-3 ${reconnecting ? 'animate-spin' : ''}`} />
                  {reconnecting ? '检测中…' : '重新检测'}
                </button>
                <button
                  type="button"
                  disabled={serviceBusy !== null}
                  onClick={() => void handleRestartRuntime()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-[#d94a12] disabled:opacity-50"
                >
                  <Power className={`h-3 w-3 ${serviceBusy === 'restart' ? 'animate-pulse' : ''}`} />
                  {serviceBusy === 'restart'
                    ? '重启中…'
                    : isConnected || ingress?.runtimePid
                      ? '重启服务'
                      : '启动服务'}
                </button>
                {(isConnected || Boolean(ingress?.runtimePid)) && (
                  <button
                    type="button"
                    disabled={serviceBusy !== null}
                    onClick={() => void handleStopRuntime()}
                    className="mica-btn-danger flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium disabled:opacity-50"
                  >
                    <Square className="h-2.5 w-2.5 fill-current" />
                    {serviceBusy === 'stop' ? '停止中…' : '停止服务'}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => void handleOpenRuntimeDir()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700"
                >
                  <FolderOpen className="h-3 w-3" />
                  打开目录
                </button>
              </div>
            </div>

            {serviceActionMsg && (
              <div
                className={`rounded-[9px] px-3 py-1.5 text-[11.5px] ${
                  serviceActionMsg.isError
                    ? 'bg-red-50/90 text-red-700'
                    : 'bg-emerald-50/90 text-emerald-700'
                }`}
              >
                {serviceActionMsg.text}
              </div>
            )}

            {/* 监控服务安装 / 更新 / 卸载管理栏 */}
            <div className="flex flex-col gap-2 rounded-[10px] border border-black/[0.06] bg-white/80 px-3 py-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
                  <span className="font-semibold text-slate-800">服务部署与更新</span>
                  <span className="font-mono-num text-slate-500">
                    {runtimeUpdateInfo
                      ? runtimeUpdateInfo.installed
                        ? `本地 v${runtimeUpdateInfo.currentVersion ?? ingress?.runtimeVersion ?? '?'}${
                            runtimeUpdateInfo.latestVersion
                              ? ` · 云端 v${runtimeUpdateInfo.latestVersion}`
                              : ''
                          }`
                        : runtimeUpdateInfo.latestVersion
                          ? `未安装 · 云端 v${runtimeUpdateInfo.latestVersion}`
                          : '未安装'
                      : ingress?.runtimeVersion
                        ? `本地 v${ingress.runtimeVersion}`
                        : '点击检查云端版本'}
                  </span>
                  {runtimeUpdateInfo?.hasUpdate && (
                    <span className="rounded-full bg-[#ff5b1c]/12 px-2 py-0.5 text-[10.5px] font-semibold text-[#d94a12]">
                      可更新
                    </span>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    disabled={serviceBusy !== null}
                    onClick={() => void handleCheckRuntimeUpdate(false)}
                    className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 disabled:opacity-50"
                  >
                    <RefreshCw
                      className={`h-3 w-3 ${serviceBusy === 'check_update' ? 'animate-spin' : ''}`}
                    />
                    {serviceBusy === 'check_update' ? '检查中…' : '检查更新'}
                  </button>

                  {(!runtimeUpdateInfo || !runtimeUpdateInfo.installed || runtimeUpdateInfo.hasUpdate) && (
                    <button
                      type="button"
                      disabled={
                        serviceBusy !== null ||
                        (runtimeUpdateInfo !== null && !runtimeUpdateInfo.canInstallFromCloud)
                      }
                      onClick={() => void handleInstallOrUpdateRuntime()}
                      title={
                        runtimeUpdateInfo && !runtimeUpdateInfo.canInstallFromCloud
                          ? '暂未提供云端安装包'
                          : '无需管理员权限，自动下载校验并安装'
                      }
                      className="flex cursor-pointer items-center gap-1 rounded-[7px] bg-[#ff5b1c] px-2.5 py-1 text-[11.5px] font-semibold text-white shadow-xs hover:bg-[#e84f14] disabled:opacity-50"
                    >
                      <Download className="h-3 w-3" />
                      {serviceBusy === 'install'
                        ? '部署中…'
                        : runtimeUpdateInfo?.installed
                          ? `更新至 v${runtimeUpdateInfo.latestVersion ?? ''}`
                          : '一键安装服务'}
                    </button>
                  )}

                  {runtimeUpdateInfo?.installed && !runtimeUninstallConfirm && (
                    <button
                      type="button"
                      disabled={serviceBusy !== null}
                      onClick={() => setRuntimeUninstallConfirm(true)}
                      className="mica-btn-danger flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium disabled:opacity-50"
                    >
                      <Trash2 className="h-3 w-3" />
                      卸载服务
                    </button>
                  )}

                  {runtimeUpdateInfo?.installed && runtimeUninstallConfirm && (
                    <div className="flex items-center gap-1">
                      <button
                        type="button"
                        disabled={serviceBusy !== null}
                        onClick={() => void handleUninstallRuntime()}
                        className="cursor-pointer rounded-[7px] bg-red-600 px-2.5 py-1 text-[11.5px] font-semibold text-white hover:bg-red-700 disabled:opacity-50"
                      >
                        {serviceBusy === 'uninstall' ? '卸载中…' : '确认卸载'}
                      </button>
                      <button
                        type="button"
                        disabled={serviceBusy !== null}
                        onClick={() => setRuntimeUninstallConfirm(false)}
                        className="mica-btn cursor-pointer rounded-[7px] px-2 py-1 text-[11.5px] text-slate-600"
                      >
                        取消
                      </button>
                    </div>
                  )}
                </div>
              </div>

              {(serviceBusy === 'install' || serviceBusy === 'uninstall') && runtimeManageProgress && (
                <div className="space-y-1 pt-0.5">
                  <div className="flex items-center justify-between text-[11px] text-slate-600">
                    <span>{runtimeManageProgress.message}</span>
                    {runtimeManageProgress.percent != null && (
                      <span className="font-mono-num font-semibold text-[#ff5b1c]">
                        {runtimeManageProgress.percent}%
                      </span>
                    )}
                  </div>
                  <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-200/80">
                    <div
                      className="h-full rounded-full bg-[#ff5b1c] transition-all duration-150"
                      style={{ width: `${runtimeManageProgress.percent ?? 100}%` }}
                    />
                  </div>
                </div>
              )}
            </div>

            {/* 诊断摘要：4 列紧凑上下结构，彻底避免标签挤压折行与列间粘连 */}
            <div className="flex flex-col gap-2.5 rounded-[10px] border border-black/[0.06] bg-white/80 p-3">
              <div className="grid grid-cols-2 gap-x-4 gap-y-2.5 sm:grid-cols-4">
                <div className="flex min-w-0 flex-col gap-0.5">
                  <span className="text-[10.5px] text-slate-400">当前状态</span>
                  <span className="flex items-center gap-1.5 truncate text-[12px] font-semibold text-slate-800">
                    <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${headerDotClass}`} />
                    {effectiveStatusLabel}
                  </span>
                </div>
                <div className="flex min-w-0 flex-col gap-0.5">
                  <span className="text-[10.5px] text-slate-400">连接配置</span>
                  <span className="truncate text-[12px] font-medium text-slate-800">
                    {ingress?.connectionFileExists ? '已找到' : '未找到'}
                  </span>
                </div>
                <div className="flex min-w-0 flex-col gap-0.5">
                  <span className="text-[10.5px] text-slate-400">服务地址</span>
                  <span
                    className="truncate font-mono-num text-[12px] text-slate-700"
                    title={ingress?.endpointUrl ?? undefined}
                  >
                    {ingress?.endpointUrl ?? '—'}
                  </span>
                </div>
                <div className="flex min-w-0 flex-col gap-0.5">
                  <span className="text-[10.5px] text-slate-400">进程信息</span>
                  <span
                    className="truncate font-mono-num text-[12px] text-slate-700"
                    title={ingress?.runtimePid ? `PID ${ingress.runtimePid}` : undefined}
                  >
                    {ingress?.runtimePid ? `PID ${ingress.runtimePid}` : 'PID —'}
                  </span>
                </div>
              </div>

              {ingress?.runtimeExePath && (
                <div className="flex items-center justify-between gap-3 border-t border-black/[0.05] pt-2 text-[11px]">
                  <span className="shrink-0 text-slate-400">服务程序路径</span>
                  <span
                    className="truncate font-mono-num text-slate-600"
                    title={ingress.runtimeExePath}
                  >
                    {ingress.runtimeExePath}
                  </span>
                </div>
              )}
            </div>

            {/* 仅在连接异常时展示修复指引，正常连接时不重复堆叠绿色横幅 */}
            {!isConnected && repairGuide && (
              <div className="flex flex-col gap-2 rounded-[10px] border border-amber-200/90 bg-amber-50/75 px-3.5 py-3 text-[12px] text-amber-950">
                <div className="flex items-center gap-2 font-semibold text-amber-900">
                  <AlertTriangle className="h-4 w-4 shrink-0 text-amber-600" />
                  <span>修复指引：{repairGuide.title}</span>
                </div>
                {ingress?.detail && (
                  <p className="rounded-[7px] bg-white/70 px-2.5 py-1.5 font-mono-num text-[11px] text-amber-900/90">
                    {ingress.detail}
                  </p>
                )}
                <ol className="list-decimal space-y-1 pl-4 text-[11.5px] leading-relaxed text-amber-900/90">
                  {repairGuide.steps.map((step, i) => (
                    <li key={i}>{step}</li>
                  ))}
                </ol>
              </div>
            )}

            {/* 自定义发现目录覆盖 */}
            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between gap-2">
                <label className="text-[11.5px] font-medium text-slate-600">
                  自定义服务数据目录
                </label>
                <span className="text-[10.5px] text-slate-400">
                  留空使用默认目录
                </span>
              </div>
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  value={runtimeDirDraft}
                  onChange={(e) => setRuntimeDirDraft(e.target.value)}
                  placeholder="例如 C:\Users\you\AppData\Roaming\AgentStatusRuntime"
                  className="mica-btn min-w-0 flex-1 rounded-[8px] px-2.5 py-1.5 font-mono-num text-[11.5px] text-slate-800 outline-none"
                />
                <button
                  type="button"
                  onClick={() => handleSaveRuntimeDir(runtimeDirDraft)}
                  className="shrink-0 cursor-pointer rounded-[8px] bg-[#ff5b1c] px-3 py-1.5 text-[11.5px] font-medium text-white hover:bg-[#e54f15]"
                >
                  保存路径
                </button>
                {config.agentRuntime.runtimeDir && (
                  <button
                    type="button"
                    onClick={() => {
                      setRuntimeDirDraft('');
                      handleSaveRuntimeDir(null);
                    }}
                    className="mica-btn shrink-0 cursor-pointer rounded-[8px] px-2.5 py-1.5 text-[11.5px] text-slate-600"
                  >
                    恢复默认
                  </button>
                )}
              </div>
            </div>
          </div>
        )}
      </section>

      {/* 2. 上方来源单选区（浅凹底板 + 实体描边阴影卡片，清晰区分全局/本地/外部来源） */}
      <section className="flex items-start gap-2 rounded-[14px] border border-slate-900/[0.06] bg-slate-900/[0.03] p-1.5 transition-opacity">
        <div
          ref={cardsRowRef}
          className={
            cardsExpanded
              ? 'grid min-w-0 flex-1 grid-cols-3 gap-2'
              : 'flex min-w-0 flex-1 flex-nowrap gap-2 overflow-x-auto overscroll-contain [scrollbar-width:none] [&::-webkit-scrollbar]:hidden'
          }
        >
          {/* 第一位：全局配置卡片（锁定首位，不可拖动、不可删除，仅接管本地监测来源） */}
          <button
            type="button"
            data-source-card-id={GLOBAL_CARD_ID}
            onClick={() => setSelectedId(GLOBAL_CARD_ID)}
            className={`flex h-[60px] cursor-pointer flex-col justify-between rounded-[11px] border px-3.5 py-2 text-left transition-all ${
              cardsExpanded ? '' : 'w-[calc((100%-16px)/3)] shrink-0'
            } ${
              isGlobalSelected
                ? 'border-[#ff5b1c] bg-white shadow-[0_3px_10px_rgba(255,91,28,0.16)] ring-2 ring-[#ff5b1c]/18'
                : globalOverride.enabled
                  ? 'border-[#ff5b1c]/40 bg-gradient-to-br from-[#fff7f3] to-white shadow-[0_1px_3px_rgba(255,91,28,0.08)] hover:border-[#ff5b1c]/70 hover:shadow-[0_3px_8px_rgba(255,91,28,0.12)]'
                  : 'border-slate-900/[0.09] bg-white/92 shadow-[0_1px_2px_rgba(15,23,42,0.05)] hover:border-slate-900/20 hover:bg-white hover:shadow-[0_3px_8px_rgba(15,23,42,0.08)]'
            } !border-l-[3.5px] !border-l-[#ff5b1c]`}
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2">
                <Sparkles
                  className={`h-3.5 w-3.5 shrink-0 ${
                    globalOverride.enabled ? 'text-[#ff5b1c]' : 'text-slate-500'
                  }`}
                />
                <span className="truncate text-[13px] font-semibold text-slate-900">
                  全局配置
                </span>
              </div>
              <span
                className={`shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-semibold ${
                  globalOverride.enabled
                    ? 'bg-[#ff5b1c] text-white'
                    : 'bg-slate-200/90 text-slate-500'
                }`}
              >
                {globalOverride.enabled ? '生效中' : '未启动'}
              </span>
            </div>

            <div className="flex items-center justify-between gap-2 text-[11px] text-slate-500">
              <span className="truncate">
                {globalOverride.enabled ? '接管全部本地来源' : '仅管本地，外部独立'}
              </span>
            </div>
          </button>

          {sortedIds.map((agentId) => {
            const profile = profiles[agentId];
            const isSelected = agentId === effectiveSelectedId;
            const sourceType = resolveProfileSourceType(agentId, profile);
            const isExternal = sourceType === 'external';
            const enabled = resolveProfileEnabled(profile);
            const badgeText = !enabled ? '已关闭' : isExternal ? '外部' : '本地';
            const badgeClass = !enabled
              ? 'bg-slate-200/80 text-slate-500'
              : isExternal
                ? 'bg-sky-500/12 text-sky-700'
                : 'bg-[#ff5b1c]/12 text-[#d94a12]';
            const status = getStatusInfo(agentId, profile);
            const isDragging = cardDragFrom === agentId;
            const isDragTarget = cardDragOver === agentId && cardDragFrom !== agentId;

            return (
              <div
                key={agentId}
                data-agent-card-id={agentId}
                data-source-card-id={agentId}
                onPointerDown={(e) => handleCardPointerDown(e, agentId)}
                className={`relative h-[60px] select-none ${cardsExpanded ? '' : 'w-[calc((100%-16px)/3)] shrink-0'} ${
                  isDragging ? 'opacity-45 scale-[0.98]' : ''
                }`}
              >
                <button
                  type="button"
                  onClick={() => {
                    if (suppressCardClickRef.current) return;
                    setSelectedId(agentId);
                  }}
                  className={`flex h-full w-full flex-col justify-between rounded-[11px] border px-3.5 py-2 text-left transition-all ${
                    addingCustom ? 'cursor-grab active:cursor-grabbing' : 'cursor-pointer'
                  } ${
                    isDragTarget
                      ? 'border-[#ff5b1c] bg-[#ff5b1c]/[0.08] ring-2 ring-[#ff5b1c]/30'
                      : isSelected
                        ? isExternal
                          ? 'border-sky-500 bg-white shadow-[0_3px_10px_rgba(14,165,233,0.16)] ring-2 ring-sky-500/18'
                          : 'border-[#ff5b1c] bg-white shadow-[0_3px_10px_rgba(255,91,28,0.16)] ring-2 ring-[#ff5b1c]/18'
                        : 'border-slate-900/[0.09] bg-white/92 shadow-[0_1px_2px_rgba(15,23,42,0.05)] hover:border-slate-900/20 hover:bg-white hover:shadow-[0_3px_8px_rgba(15,23,42,0.08)]'
                  } ${
                    !isSelected && enabled && isExternal ? '!border-l-[3px] !border-l-sky-500/75' : ''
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
                      className={`shrink-0 rounded-full px-2 py-0.5 text-[10.5px] font-medium ${badgeClass}`}
                    >
                      {badgeText}
                    </span>
                  </div>

                  <div className="flex items-center justify-between gap-2 text-[11px] text-slate-500">
                    <span
                      className="flex min-w-0 flex-1 items-center gap-1.5"
                      title={status.title}
                    >
                      <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${status.dot}`} />
                      <span className="truncate">{status.text}</span>
                    </span>
                    <span
                      title={agentId}
                      className="max-w-[92px] shrink-0 truncate whitespace-nowrap font-mono-num text-[10.5px] text-slate-400"
                    >
                      {agentId}
                    </span>
                  </div>
                </button>

                {/* 管理模式下显示右上角删除角标 */}
                {addingCustom && (
                  <button
                    type="button"
                    data-card-delete="true"
                    title={`删除 ${profile.label}`}
                    aria-label={`删除 ${profile.label}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      handleDeleteAgent(agentId);
                    }}
                    className="absolute -right-1.5 -top-1.5 z-10 flex h-4.5 w-4.5 cursor-pointer items-center justify-center rounded-full bg-rose-500 text-white shadow-sm ring-2 ring-white transition hover:bg-rose-600"
                  >
                    <X className="h-2.5 w-2.5 stroke-[2.8]" />
                  </button>
                )}
              </div>
            );
          })}

          {/* 末尾虚线「+ 管理来源」卡片 */}
          <button
            type="button"
            onClick={() => {
              const next = !addingCustom;
              setAddingCustom(next);
              if (next) setCardsExpanded(true);
            }}
            className={`relative flex h-[60px] cursor-pointer items-center justify-center gap-1.5 rounded-[11px] border border-dashed px-3 py-2 text-[12.5px] font-medium transition-all ${
              cardsExpanded ? '' : 'w-[calc((100%-16px)/3)] shrink-0'
            } ${
              addingCustom
                ? 'border-[#ff5b1c] bg-[#ff5b1c]/[0.07] text-[#ff5b1c]'
                : 'border-slate-400/55 bg-white/60 text-slate-600 hover:border-[#ff5b1c]/70 hover:bg-white hover:text-[#ff5b1c]'
            }`}
          >
            <Plus className={`h-4 w-4 transition-transform ${addingCustom ? 'rotate-45' : ''}`} />
            {addingCustom ? '完成管理' : '管理来源'}
            {totalDiscoveredCount > 0 && !addingCustom && (
              <span className="rounded-full bg-[#ff5b1c] px-1.5 py-0.5 text-[10px] font-semibold leading-none text-white">
                +{totalDiscoveredCount}
              </span>
            )}
          </button>
        </div>

        {/* 最右侧三角图标展开/收起按钮 */}
        <button
          type="button"
          onClick={() => setCardsExpanded((v) => !v)}
          title={cardsExpanded ? '收起为单行' : '展开全部 Agent 卡片'}
          aria-label={cardsExpanded ? '收起为单行' : '展开全部 Agent 卡片'}
          className="flex h-[60px] w-7 shrink-0 cursor-pointer items-center justify-center rounded-[11px] border border-slate-900/[0.09] bg-white/88 text-slate-500 shadow-[0_1px_2px_rgba(15,23,42,0.05)] transition hover:border-[#ff5b1c]/50 hover:bg-white hover:text-[#ff5b1c]"
        >
          <svg
            viewBox="0 0 12 12"
            fill="currentColor"
            aria-hidden="true"
            className={`h-3 w-3 transition-transform duration-150 ${
              cardsExpanded ? 'rotate-180' : ''
            }`}
          >
            <path d="M2.2 4.2L6 8.4L9.8 4.2H2.2Z" />
          </svg>
        </button>
      </section>

      {/* 来源管理抽屉：明确拆分为「本地自动监测」与「外部自主上报」两类添加 */}
      {addingCustom && (
        <section className="mica-card flex flex-col gap-3.5 rounded-[14px] p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="text-[13px] font-semibold text-slate-900">管理 Agent 状态来源</div>
              <div className="text-[11px] text-slate-500">
                拖动上方卡片排序、点击右上角 × 删除；下方按「本地监测」与「外部上报」分别添加
                {registry?.manifest.version ? ` · 清单 v${registry.manifest.version}` : ''}
              </div>
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={registrySyncing}
                onClick={() => void handleSyncRegistry()}
                className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 disabled:opacity-50"
              >
                <CloudDownload className={`h-3.5 w-3.5 ${registrySyncing ? 'animate-pulse' : ''}`} />
                {registrySyncing ? '同步中…' : '同步云端清单'}
              </button>
              <button
                type="button"
                onClick={() => setAddingCustom(false)}
                className="mica-btn cursor-pointer rounded-[8px] px-2.5 py-1 text-[11.5px] text-slate-600"
              >
                完成
              </button>
            </div>
          </div>

          {registrySyncHint && (
            <div className="rounded-[8px] bg-black/[0.04] px-2.5 py-1.5 text-[11px] text-slate-600">
              {registrySyncHint}
            </div>
          )}

          {/* 区块 1：本地自动监测来源（始终完整展示 Runtime 支持列表，已添加项灰态标记） */}
          <div className="flex flex-col gap-2 rounded-[11px] border border-black/[0.06] bg-white/65 p-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="rounded-full bg-[#ff5b1c]/12 px-2 py-0.5 text-[10.5px] font-semibold text-[#d94a12]">
                  本地监测
                </span>
                <span className="text-[12px] font-semibold text-slate-800">
                  本地支持列表（自动监听会话文件，受全局配置支持）
                </span>
              </div>
              <span className="font-mono-num text-[10.5px] text-slate-400">
                共 {allLocalSupportedItems.length} 项
              </span>
            </div>

            <div className="flex flex-wrap gap-2">
              {allLocalSupportedItems.map((item) =>
                item.added ? (
                  <span
                    key={item.id}
                    title={item.description ? `${item.description}（已添加）` : '已添加'}
                    className="inline-flex items-center gap-1.5 rounded-[8px] border border-black/[0.06] bg-slate-100/80 px-2.5 py-1 text-[11.5px] text-slate-400"
                  >
                    <span
                      className="h-2 w-2 rounded-full opacity-55"
                      style={{ backgroundColor: item.dotColor }}
                    />
                    <span className="font-medium text-slate-500">{item.label}</span>
                    <span className="font-mono-num text-[10.5px] text-slate-400">{item.id}</span>
                    <span className="rounded bg-emerald-500/12 px-1.5 py-0.2 text-[10px] font-medium text-emerald-700">
                      已添加
                    </span>
                  </span>
                ) : (
                  <button
                    key={item.id}
                    type="button"
                    title={item.description}
                    onClick={() => handleAddLocalItem(item)}
                    className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11.5px] text-slate-700 hover:border-[#ff5b1c]/50"
                  >
                    <span
                      className="h-2 w-2 rounded-full"
                      style={{ backgroundColor: item.dotColor }}
                    />
                    <span className="font-medium">{item.label}</span>
                    <span className="font-mono-num text-[10.5px] text-slate-400">{item.id}</span>
                    <Plus className="h-3 w-3 text-[#ff5b1c]" />
                  </button>
                ),
              )}
            </div>
          </div>

          {/* 区块 2：外部自主上报来源（127.0.0.1:17307 极简 HTTP API） */}
          <div className="flex flex-col gap-2.5 rounded-[11px] border border-sky-200/80 bg-sky-50/45 p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="rounded-full bg-sky-500/15 px-2 py-0.5 text-[10.5px] font-semibold text-sky-700">
                  外部上报
                </span>
                <span className="text-[12px] font-semibold text-slate-800">
                  自建外部传入对象（独立控制状态与样式，不依赖本地监控服务）
                </span>
              </div>
              <span className="font-mono-num text-[10.5px] text-slate-500">
                POST 127.0.0.1:{summary.bridgePort || 17307}/v1/agent/report
              </span>
            </div>

            {discoveredExternalItems.length > 0 && (
              <div className="flex flex-col gap-2 rounded-[9px] border border-sky-300/70 bg-white/80 p-2.5">
                <div className="text-[11px] font-semibold text-sky-800">
                  发现 {discoveredExternalItems.length} 个未建卡的外部插件/上报来源（点击一键收编）
                </div>
                <div className="flex flex-col gap-1.5">
                  {discoveredExternalItems.map((item) => {
                    const displayName =
                      item.suggestedLabel ||
                      item.id.slice(0, 1).toUpperCase() + item.id.slice(1);
                    const hasExtra = item.discoveredStates.length > 0;
                    const extraPreview = item.discoveredStates
                      .slice(0, 5)
                      .map((s) => s.label || s.key)
                      .join(' · ');
                    const buildExtraMap = () => {
                      const map: Record<string, AgentStateOverride> = {};
                      for (const st of item.discoveredStates) {
                        map[st.key] = buildStateOverrideFromSpec(st);
                      }
                      return map;
                    };
                    return (
                      <div
                        key={item.id}
                        className="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border border-sky-200/80 bg-sky-50/40 px-2.5 py-1.5"
                      >
                        <div className="flex min-w-0 flex-col gap-0.5">
                          <div className="flex items-center gap-1.5 text-[12px] font-semibold text-slate-800">
                            <span>{displayName}</span>
                            <span className="font-mono-num text-[10.5px] font-normal text-slate-400">
                              {item.id}
                            </span>
                          </div>
                          {hasExtra && (
                            <span className="text-[10.5px] text-sky-700">
                              插件声明 {item.discoveredStates.length} 个扩展态：{extraPreview}
                              {item.discoveredStates.length > 5 ? ' …' : ''}
                            </span>
                          )}
                        </div>
                        <div className="flex items-center gap-1.5">
                          {hasExtra ? (
                            <>
                              <button
                                type="button"
                                onClick={() => {
                                  const err = addAgentProfile({
                                    id: item.id,
                                    label: displayName,
                                    sourceType: 'external',
                                    extraStates: buildExtraMap(),
                                  });
                                  if (err) setNewAgentError(err);
                                }}
                                className="inline-flex cursor-pointer items-center gap-1 rounded-[7px] bg-sky-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-sky-700"
                              >
                                <Plus className="h-3 w-3" />
                                一键收编（含 {item.discoveredStates.length} 个扩展态）
                              </button>
                              <button
                                type="button"
                                onClick={() => {
                                  const err = addAgentProfile({
                                    id: item.id,
                                    label: displayName,
                                    sourceType: 'external',
                                  });
                                  if (err) setNewAgentError(err);
                                }}
                                className="cursor-pointer rounded-[7px] border border-slate-200 bg-white px-2 py-1 text-[11px] font-medium text-slate-600 hover:border-slate-300 hover:text-slate-900"
                              >
                                仅 5 基础态
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              onClick={() => {
                                const err = addAgentProfile({
                                  id: item.id,
                                  label: displayName,
                                  sourceType: 'external',
                                });
                                if (err) setNewAgentError(err);
                              }}
                              className="flex cursor-pointer items-center gap-1 rounded-[7px] border border-sky-400/60 bg-white px-2.5 py-1 text-[11.5px] font-medium text-sky-700 hover:border-sky-600 hover:bg-sky-50"
                            >
                              <Plus className="h-3.5 w-3.5 text-sky-600" />
                              一键收编
                            </button>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              <span className="text-[11.5px] font-medium text-slate-700">新建外部来源</span>
              <input
                type="text"
                value={newAgentId}
                onChange={(e) => {
                  setNewAgentId(e.target.value);
                  if (newAgentError) setNewAgentError(null);
                }}
                placeholder="来源 ID（如 dsh-plugin）"
                className="mica-btn w-40 rounded-[8px] px-2.5 py-1 font-mono-num text-[12px] outline-none"
              />
              <input
                type="text"
                value={newAgentLabel}
                onChange={(e) => {
                  const { value } = filterTextByFontCharset(
                    e.target.value,
                    fontCharset?.labelFont ?? null,
                    supportsUtf8Charset,
                    16,
                    supportsBottomCanvas,
                  );
                  setNewAgentLabel(value);
                }}
                placeholder={
                  supportsBottomCanvas
                    ? '副屏显示名（支持任意文字/Emoji）'
                    : supportsUtf8Charset
                      ? '副屏显示名（支持中英文）'
                      : '副屏显示名（ASCII）'
                }
                className="mica-btn w-48 rounded-[8px] px-2.5 py-1 font-mono-num text-[12px] outline-none"
              />
              <button
                type="button"
                onClick={handleAddCustomExternalAgent}
                className="cursor-pointer rounded-[8px] bg-sky-600 px-3 py-1 text-[12px] font-medium text-white hover:bg-sky-700"
              >
                新建外部对象
              </button>
            </div>
            {newAgentError && (
              <div className="text-[11px] font-medium text-rose-600">{newAgentError}</div>
            )}
          </div>
        </section>
      )}

      {/* 3. 下方常显详情配置面板（全局配置或当前选中 Agent 的全部配置） */}
      {selectedProfile && (
        <section className="mica-card flex flex-col gap-3.5 rounded-[14px] p-4">
          {/* 头部：全局配置开关 或 选中来源标题 + 来源类型标签 + 独立启停开关 */}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex flex-wrap items-center gap-2">
              {isGlobalSelected ? (
                <Sparkles className="h-4 w-4 text-[#ff5b1c]" />
              ) : (
                <span
                  className="h-3 w-3 rounded-full ring-2 ring-white"
                  style={{ backgroundColor: selectedProfile.dotColor }}
                />
              )}
              <h3 className="text-[15px] font-bold text-slate-900">
                {isGlobalSelected ? '全局配置（本地统一接管）' : selectedProfile.label}
              </h3>
              {!isGlobalSelected && (
                <>
                  <span className="font-mono-num text-[11.5px] text-slate-400">
                    {effectiveSelectedId}
                  </span>
                  <span
                    className={`rounded-full px-2 py-0.5 text-[10.5px] font-semibold ${
                      isExternalSelected
                        ? 'bg-sky-500/12 text-sky-700'
                        : 'bg-[#ff5b1c]/12 text-[#d94a12]'
                    }`}
                  >
                    {isExternalSelected ? '外部 HTTP 上报' : '本地监测'}
                  </span>
                  {isLocalOverriddenByGlobal && (
                    <button
                      type="button"
                      title="全局配置已接管此来源的样式、时长、提示音与播放列表（仅开关与来源显示名独立生效）；点击前往全局配置"
                      onClick={() => setSelectedId(GLOBAL_CARD_ID)}
                      className="inline-flex cursor-pointer items-center gap-1 rounded-full border border-[#ff5b1c]/25 bg-[#ff5b1c]/[0.08] px-2 py-0.5 text-[10.5px] font-semibold text-[#c2410c] transition hover:border-[#ff5b1c]/45 hover:bg-[#ff5b1c]/[0.14]"
                    >
                      <Sparkles className="h-2.5 w-2.5" />
                      全局配置生效中
                    </button>
                  )}
                </>
              )}
            </div>

            {isGlobalSelected ? (
              <div className="flex items-center gap-2.5">
                <span
                  className={`text-[12px] font-medium ${
                    globalOverride.enabled ? 'text-[#d94a12]' : 'text-slate-500'
                  }`}
                >
                  {globalOverride.enabled ? '生效中' : '未启动'}
                </span>
                <ToggleSwitch
                  checked={globalOverride.enabled}
                  ariaLabel="启用全局配置（本地统一接管）"
                  onChange={(val) =>
                    updateGlobalOverride((cur) => ({ ...cur, enabled: val }))
                  }
                />
              </div>
            ) : (
              <div className="flex items-center gap-2.5">
                <span className="text-[12px] font-medium text-slate-600">
                  {selectedProfileEnabled ? '已启用' : '已关闭'}
                </span>
                <ToggleSwitch
                  checked={selectedProfileEnabled}
                  ariaLabel={`启用 ${selectedProfile.label}`}
                  onChange={(val) =>
                    updateProfile(effectiveSelectedId, (p) => ({
                      ...p,
                      sourceType: selectedSourceType,
                      enabled: val,
                      mode: !val ? 'off' : selectedSourceType === 'external' ? 'plugin' : 'file',
                    }))
                  }
                />
              </div>
            )}
          </div>

          {isGlobalSelected && (
            <div className="rounded-[10px] border border-black/[0.06] bg-white/60 px-3.5 py-2 text-[11.5px] text-slate-600">
              开启后，所有「本地监测」来源将统一使用本页的样式、时长、提示音与播放列表（各来源显示名与开关仍独立生效）；「外部上报」来源完全独立，不受此覆盖影响。
            </div>
          )}

          {/* 当前来源基础标识（仅非全局配置时展示；状态名归位到下方状态 Tab，步数/并行归位到下方全局策略卡片） */}
          {!isGlobalSelected && (
            <div className="flex flex-wrap items-center justify-between gap-2.5 border-t border-black/[0.06] pt-3">
              <div className="flex min-w-0 items-center gap-2">
                <label className="text-[12.5px] font-medium text-slate-700">来源显示名</label>
                <span className="text-[10.5px] text-slate-400">
                  {supportsBottomCanvas
                    ? '像素画布模式（支持任意文字与 Emoji）'
                    : supportsUtf8Charset
                      ? '最多 16 字节（支持中英文）'
                      : '最多 16 个英文/数字字符'}
                </span>
              </div>
              <input
                type="text"
                value={sourceDraft}
                onCompositionStart={() => {
                  sourceComposingRef.current = true;
                }}
                onCompositionEnd={(e) => {
                  sourceComposingRef.current = false;
                  const { value, blocked } = filterTextByFontCharset(
                    e.currentTarget.value,
                    fontCharset?.labelFont ?? null,
                    supportsUtf8Charset,
                    16,
                    supportsBottomCanvas,
                  );
                  notifyBlockedChars('来源显示名', blocked);
                  setSourceDraft(value);
                  if (value.trim().length > 0) {
                    updateProfile(effectiveSelectedId, (p) => ({ ...p, label: value }));
                  }
                }}
                onChange={(e) => {
                  const raw = e.target.value;
                  if (sourceComposingRef.current) {
                    setSourceDraft(raw);
                    return;
                  }
                  const { value, blocked } = filterTextByFontCharset(
                    raw,
                    fontCharset?.labelFont ?? null,
                    supportsUtf8Charset,
                    16,
                    supportsBottomCanvas,
                  );
                  notifyBlockedChars('来源显示名', blocked);
                  setSourceDraft(value);
                  if (value.trim().length > 0) {
                    updateProfile(effectiveSelectedId, (p) => ({ ...p, label: value }));
                  }
                }}
                onBlur={() => {
                  if (sourceDraft.trim().length === 0) {
                    setSourceDraft(selectedProfile.label);
                  }
                }}
                placeholder="Codex"
                className="mica-btn select-text w-48 shrink-0 rounded-[8px] px-2.5 py-1 text-[12.5px] text-slate-900 outline-none"
              />
            </div>
          )}

          {blockedHint && (
            <div className="text-[11px] font-medium text-rose-600">{blockedHint}</div>
          )}

          {/* 一级视觉主轴：状态切换 Tab（本地固定 5 态；外部支持 5 基础态开关 + 自由扩展自定义状态） */}
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-black/[0.07]">
            <div
              role="tablist"
              aria-label="Agent 状态配置切换"
              className="flex flex-wrap items-center gap-1"
            >
              {orderedStateKeys.map((stKey) => {
                const rule = selectedProfile.states?.[stKey];
                const meta = resolveStateDefaultMeta(stKey, rule);
                const enabled = rule?.enabled ?? true;
                const selected = activeStateKey === stKey;
                return (
                  <button
                    key={stKey}
                    type="button"
                    role="tab"
                    aria-selected={selected}
                    onClick={() => setActiveStateKey(stKey)}
                    className={`relative inline-flex cursor-pointer items-center gap-1.5 px-3 py-2 text-[12.5px] font-medium transition ${
                      selected
                        ? 'font-semibold text-[#ff5b1c]'
                        : enabled
                          ? 'text-slate-500 hover:text-slate-900'
                          : 'text-slate-400 line-through opacity-75 hover:text-slate-600'
                    }`}
                  >
                    {!meta.isBuiltin && (
                      <span className="h-1.5 w-1.5 rounded-full bg-sky-500" />
                    )}
                    <span>{rule?.customTitle?.trim() || meta.label}</span>
                    {selected && (
                      <span className="absolute inset-x-2 bottom-0 h-[2px] rounded-full bg-[#ff5b1c]" />
                    )}
                  </button>
                );
              })}

              {isExternalSelected && (
                <button
                  type="button"
                  aria-expanded={addingCustomState}
                  title={addingCustomState ? '收起扩展状态面板' : '展开扩展状态管理'}
                  onClick={() => {
                    setAddingCustomState((v) => !v);
                    setNewStateError(null);
                  }}
                  className={`ml-1 inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11.5px] font-medium transition ${
                    addingCustomState
                      ? 'bg-sky-600 text-white'
                      : 'border border-dashed border-sky-400/70 bg-sky-50/60 text-sky-700 hover:border-sky-500 hover:bg-sky-50'
                  }`}
                >
                  <Plus className={`h-3 w-3 transition-transform ${addingCustomState ? 'rotate-45' : ''}`} />
                  扩展状态
                  {pendingDiscoveredStates.length > 0 && !addingCustomState && (
                    <span className="rounded-full bg-sky-600 px-1.5 py-0.2 text-[10px] font-semibold text-white">
                      +{pendingDiscoveredStates.length}
                    </span>
                  )}
                </button>
              )}
            </div>

            {isLocalOverriddenByGlobal ? (
              <span className="inline-flex items-center gap-1.5 pb-1 text-[11px] text-slate-500">
                <span>下方样式与规则当前由全局配置接管</span>
                <button
                  type="button"
                  onClick={() => setSelectedId(GLOBAL_CARD_ID)}
                  className="cursor-pointer font-medium text-[#d94a12] hover:underline"
                >
                  前往修改 →
                </button>
              </span>
            ) : (
              <span className="inline-flex items-center gap-1 pb-1 text-[11px] text-slate-400">
                <Palette className="h-3 w-3 text-slate-400" />
                点击下方画面元素可调色
              </span>
            )}
          </div>

          {/* 外部来源：扩展状态展开面板（仅点击「扩展状态」时展开/收起，含插件自动发现 + 常用预设 + 手动新增） */}
          {isExternalSelected && addingCustomState && (
            <div className="flex flex-col gap-2.5 rounded-[10px] border border-sky-200/80 bg-sky-50/60 px-3 py-2.5">
              {pendingDiscoveredStates.length > 0 && (
                <div className="flex flex-col gap-1.5 border-b border-sky-200/60 pb-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-1.5 text-[11.5px] font-semibold text-sky-900">
                      <Sparkles className="h-3.5 w-3.5 shrink-0 text-sky-600" />
                      <span>
                        插件提供 {pendingDiscoveredStates.length} 个可一键添加的扩展状态
                      </span>
                      <span className="text-[10.5px] font-normal text-sky-700/80">
                        （未添加前自动按基础状态显示，添加后可独立定制表情、配色与提示音）
                      </span>
                    </div>
                    <button
                      type="button"
                      onClick={() => handleQuickAddExternalStates(pendingDiscoveredStates, false)}
                      className="inline-flex cursor-pointer items-center gap-1 rounded-[7px] bg-sky-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-sky-700"
                    >
                      <Plus className="h-3 w-3" />
                      全部一键添加 ({pendingDiscoveredStates.length})
                    </button>
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {pendingDiscoveredStates.map((st) => {
                      const isAttention = st.behavior === 'attention';
                      return (
                        <button
                          key={st.key}
                          type="button"
                          title={`点击一键添加 ${st.key}（行为：${
                            STATE_BEHAVIOR_OPTIONS.find((b) => b.value === st.behavior)?.label ??
                            st.behavior
                          }）`}
                          onClick={() => handleQuickAddExternalStates([st], true)}
                          className="inline-flex cursor-pointer items-center gap-1.5 rounded-[7px] border border-sky-300/80 bg-white px-2 py-1 text-[11.5px] font-medium text-slate-800 transition hover:border-sky-500 hover:text-sky-700"
                        >
                          <span
                            className="h-2 w-2 rounded-full"
                            style={{ backgroundColor: st.barColor || (isAttention ? '#F5A524' : '#38BDF8') }}
                          />
                          <Plus className="h-3 w-3 text-sky-600" />
                          <span>{st.label || st.key}</span>
                          <span className="font-mono-num text-[10px] text-slate-400">{st.key}</span>
                          {isAttention && (
                            <span className="rounded bg-amber-500/15 px-1 text-[9.5px] font-semibold text-amber-700">
                              高优
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {availablePresetStates.length > 0 && (
                <div className="flex flex-col gap-1.5 border-b border-sky-200/60 pb-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[11px] font-semibold text-slate-700">
                      常用插件扩展状态（点击直接添加）
                    </span>
                    <button
                      type="button"
                      onClick={() => handleQuickAddExternalStates([...availablePresetStates], false)}
                      className="cursor-pointer text-[11px] font-medium text-sky-700 hover:underline"
                    >
                      全部添加 ({availablePresetStates.length})
                    </button>
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {availablePresetStates.map((preset) => (
                      <button
                        key={preset.key}
                        type="button"
                        title={`${preset.desc}（${preset.key}）`}
                        onClick={() => handleQuickAddExternalStates([preset], true)}
                        className="inline-flex cursor-pointer items-center gap-1 rounded-[7px] border border-slate-200/90 bg-white px-2 py-0.5 text-[11px] font-medium text-slate-700 transition hover:border-sky-400 hover:text-sky-700"
                      >
                        <span
                          className="h-2 w-2 rounded-full"
                          style={{ backgroundColor: preset.barColor }}
                        />
                        <Plus className="h-3 w-3 text-sky-600" />
                        <span>{preset.label}</span>
                        <span className="font-mono-num text-[10px] text-slate-400">
                          {preset.key}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              <div className="flex flex-wrap items-center gap-2">
                <input
                  type="text"
                  value={newStateKey}
                  onChange={(e) => {
                    setNewStateKey(e.target.value);
                    if (newStateError) setNewStateError(null);
                  }}
                  placeholder="自定义 state 标识（如 building）"
                  className="mica-btn w-52 rounded-[7px] px-2.5 py-1 font-mono-num text-[12px] outline-none"
                />
                <input
                  type="text"
                  value={newStateLabel}
                  onChange={(e) => setNewStateLabel(e.target.value)}
                  placeholder="屏幕显示名（如 编译中）"
                  className="mica-btn w-36 rounded-[7px] px-2.5 py-1 text-[12px] outline-none"
                />
                <select
                  value={newStateBehavior}
                  onChange={(e) => setNewStateBehavior(e.target.value as AgentStateBehavior)}
                  className="mica-btn rounded-[7px] px-2 py-1 text-[12px] text-slate-800 outline-none"
                >
                  {STATE_BEHAVIOR_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      行为：{opt.label}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={handleAddExternalState}
                  className="cursor-pointer rounded-[7px] bg-sky-600 px-3 py-1 text-[12px] font-medium text-white hover:bg-sky-700"
                >
                  添加状态
                </button>
              </div>
              <div className="text-[10.5px] text-slate-500">
                {STATE_BEHAVIOR_OPTIONS.find((b) => b.value === newStateBehavior)?.shortHint}
              </div>
              {newStateError && (
                <div className="text-[11px] font-medium text-rose-600">{newStateError}</div>
              )}
            </div>
          )}

          {/* 实机底部状态+来源+计时一栏仿真预览（点击组件弹出浮窗调色） */}
          <div ref={previewContainerRef} className="relative">
            <div className="flex items-center justify-between gap-4 rounded-[12px] border border-slate-800/80 bg-[#0b0f16] px-5 py-3 text-white shadow-inner">
              <div className="flex items-center gap-6">
                {/* 左侧：状态文字 + 底部水平状态条（还原实机左下布局） */}
                <div className="flex min-w-[84px] flex-col items-center gap-1">
                  <button
                    type="button"
                    title="点击调整状态文字渐变配色"
                    onClick={() =>
                      setActiveColorPopover((cur) =>
                        cur === 'status_text' ? null : 'status_text',
                      )
                    }
                    className={`cursor-pointer rounded-[6px] px-1.5 py-0.5 transition ${
                      activeColorPopover === 'status_text'
                        ? 'ring-2 ring-[#ff5b1c]/80'
                        : 'hover:ring-1 hover:ring-white/30'
                    }`}
                  >
                    <span
                      className="inline-block bg-clip-text text-[20px] leading-tight font-bold tracking-[0.04em] text-transparent"
                      style={{
                        backgroundImage: `linear-gradient(180deg, ${textTopColor}, ${textBottomColor})`,
                      }}
                    >
                      <MixedFontText
                        text={displayStateTitle}
                        cjkFont={agentTitleCjkFont}
                        asciiFont={agentTitleAsciiFont}
                      />
                    </span>
                  </button>

                  <button
                    type="button"
                    title="点击调整状态条颜色"
                    onClick={() =>
                      setActiveColorPopover((cur) =>
                        cur === 'status_bar' ? null : 'status_bar',
                      )
                    }
                    className={`cursor-pointer rounded-full px-2 py-1 transition ${
                      activeColorPopover === 'status_bar'
                        ? 'bg-white/10 ring-2 ring-[#ff5b1c]/80'
                        : 'hover:bg-white/10'
                    }`}
                  >
                    <span
                      className="block h-[4px] w-12 rounded-full"
                      style={{ backgroundColor: barColor }}
                    />
                  </button>
                </div>

                {/* 中右：来源(+步数)胶囊 + 计时胶囊 + 并行数量胶囊（每个胶囊均可独立点击调色） */}
                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    title="点击调整来源胶囊与圆点配色"
                    onClick={() =>
                      setActiveColorPopover((cur) =>
                        cur === 'source_chip' ? null : 'source_chip',
                      )
                    }
                    className={`inline-flex cursor-pointer items-center gap-2 rounded-full px-3 py-1.5 text-[12.5px] font-bold tracking-wide transition ${
                      activeColorPopover === 'source_chip'
                        ? 'ring-2 ring-[#ff5b1c]'
                        : 'hover:ring-2 hover:ring-white/35'
                    }`}
                    style={{
                      backgroundColor: sourceChipBg,
                      color: sourceChipFg,
                    }}
                  >
                    <span
                      className="h-2.5 w-2.5 shrink-0 rounded-full"
                      style={{
                        backgroundColor:
                          (selectedProfile.dotFollowBarColor ?? true)
                            ? barColor
                            : selectedProfile.dotColor,
                      }}
                    />
                    <span>
                      <MixedFontText
                        text={`${selectedProfile.label}${showActionSteps ? `${actionStepsPrefix}3${actionStepsSuffix}` : ''}`}
                        cjkFont={chipCjkFont}
                        asciiFont={chipAsciiFont}
                      />
                    </span>
                  </button>

                  <button
                    type="button"
                    title="点击独立调整计时胶囊配色"
                    onClick={() =>
                      setActiveColorPopover((cur) =>
                        cur === 'timer_chip' ? null : 'timer_chip',
                      )
                    }
                    className={`inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3 py-1.5 text-[12.5px] font-bold transition ${
                      activeColorPopover === 'timer_chip'
                        ? 'ring-2 ring-[#ff5b1c]'
                        : 'hover:ring-2 hover:ring-white/35'
                    }`}
                    style={{
                      backgroundColor: timerChipBg,
                      color: timerChipFg,
                    }}
                  >
                    <Clock className="h-3.5 w-3.5 opacity-80" />
                    <MixedFontText text="20 s" cjkFont={chipCjkFont} asciiFont={chipAsciiFont} />
                  </button>

                  {supportsUtf8Charset && showParallelCount && (
                    <button
                      type="button"
                      title="点击独立调整并行数量胶囊配色"
                      onClick={() =>
                        setActiveColorPopover((cur) =>
                          cur === 'parallel_chip' ? null : 'parallel_chip',
                        )
                      }
                      className={`inline-flex cursor-pointer items-center rounded-full px-2.5 py-1.5 text-[12.5px] font-bold transition ${
                        activeColorPopover === 'parallel_chip'
                          ? 'ring-2 ring-[#ff5b1c]'
                          : 'hover:ring-2 hover:ring-white/35'
                      }`}
                      style={{
                        backgroundColor: parallelChipBg,
                        color: parallelChipFg,
                      }}
                    >
                      <MixedFontText
                        text={`${parallelCountPrefix}3${parallelCountSuffix}`}
                        cjkFont={chipCjkFont}
                        asciiFont={chipAsciiFont}
                      />
                    </button>
                  )}
                </div>
              </div>

              <div className="flex items-center gap-2.5">
                {(() => {
                  const firstRaw = faceIds[0];
                  const firstSlotIdx =
                    firstRaw !== undefined ? customSlotIndexFromWireId(firstRaw) : null;
                  const firstThumb =
                    firstSlotIdx !== null ? mediaSlotMap.get(firstSlotIdx)?.thumbUrl : null;
                  const firstBuiltin =
                    firstRaw !== undefined ? builtinFaceMap.get(firstRaw >>> 0) : undefined;
                  if (firstThumb) {
                    return (
                      <img
                        src={firstThumb}
                        alt="首帧预览"
                        className="h-9 w-12 rounded-[6px] border border-white/15 bg-black object-contain"
                        style={{ imageRendering: 'pixelated' }}
                      />
                    );
                  }
                  if (firstBuiltin) {
                    return (
                      <BuiltinFaceCanvas
                        kind={firstBuiltin.kind === 'builtin-icon' ? 'builtin-icon' : 'builtin-face'}
                        faceKey={firstBuiltin.key}
                        width={48}
                        height={36}
                        className="rounded-[6px] border border-white/15"
                      />
                    );
                  }
                  return null;
                })()}
                <button
                  type="button"
                  disabled={!summary.deviceConnected || statusPreviewBusy}
                  title={
                    summary.deviceConnected
                      ? '在设备上预览当前状态（持续 10 秒）'
                      : '请先连接设备后再试播预览'
                  }
                  onClick={async () => {
                    if (!summary.deviceConnected || statusPreviewBusy) return;
                    setStatusPreviewBusy(true);
                    try {
                      const srcLabel = isGlobalSelected ? 'Global' : selectedProfile.label;
                      const srcChip = showActionSteps
                        ? `${srcLabel}${actionStepsPrefix}3${actionStepsSuffix}`
                        : srcLabel;
                      const parallelChip =
                        supportsUtf8Charset && showParallelCount
                          ? `${parallelCountPrefix}3${parallelCountSuffix}`
                          : null;
                      await previewAgentStatus({
                        stateKey: activeStateKey,
                        behavior: stateTabMeta.behavior,
                        title: displayStateTitle,
                        sourceLabel: srcLabel,
                        sourceChipText: srcChip,
                        parallelChipText: parallelChip,
                        dotColor:
                          (selectedProfile.dotFollowBarColor ?? true)
                            ? barColor
                            : selectedProfile.dotColor,
                        chipBgColor: selectedProfile.chipBgColor,
                        chipFgColor: selectedProfile.chipFgColor,
                        barColor,
                        textTopColor: currentStateRule.textTopColor,
                        textBottomColor: currentStateRule.textBottomColor,
                        faceIds,
                        leaseMs: 10000,
                      });
                      setStatusPreviewSent(true);
                      window.setTimeout(() => setStatusPreviewSent(false), 1800);
                    } catch {
                      // ignore preview failure
                    } finally {
                      setStatusPreviewBusy(false);
                    }
                  }}
                  className={`flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-full border transition disabled:cursor-not-allowed disabled:opacity-40 ${
                    statusPreviewSent
                      ? 'border-emerald-400/70 bg-emerald-500/25 text-emerald-300'
                      : 'border-white/15 bg-white/10 text-white hover:border-[#ff5b1c] hover:bg-[#ff5b1c] hover:text-white'
                  }`}
                >
                  <Play className="ml-0.5 h-3.5 w-3.5 fill-current" />
                </button>
              </div>
            </div>

            {/* 点击预览元素弹出的配色浮窗 */}
            {activeColorPopover === 'status_text' && (
              <div className="absolute left-2 top-full z-30 mt-2 w-72 rounded-[12px] border border-black/10 bg-white/96 p-3.5 shadow-xl backdrop-blur-md">
                <div className="mb-2.5 flex items-center justify-between">
                  <span className="text-[12px] font-semibold text-slate-900">
                    状态文字渐变色（{stateTabMeta.label}）
                  </span>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      title="恢复默认渐变色"
                      onClick={() =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          textTopColor: undefined,
                          textBottomColor: undefined,
                        }))
                      }
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={() => setActiveColorPopover(null)}
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-2.5">
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">顶部颜色</span>
                    <ColorHexInput
                      value={textTopColor}
                      onChange={(hex) =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          textTopColor: hex,
                          textBottomColor: r.textBottomColor ?? textBottomColor,
                        }))
                      }
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">底部颜色</span>
                    <ColorHexInput
                      value={textBottomColor}
                      pickerAlign="right"
                      onChange={(hex) =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          textTopColor: r.textTopColor ?? textTopColor,
                          textBottomColor: hex,
                        }))
                      }
                    />
                  </div>
                </div>
              </div>
            )}

            {activeColorPopover === 'status_bar' && (
              <div className="absolute left-2 top-full z-30 mt-2 w-72 rounded-[12px] border border-black/10 bg-white/96 p-3.5 shadow-xl backdrop-blur-md">
                <div className="mb-2.5 flex items-center justify-between">
                  <span className="text-[12px] font-semibold text-slate-900">
                    状态条颜色（{stateTabMeta.label}）
                  </span>
                  <div className="flex items-center gap-1">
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
                    <button
                      type="button"
                      onClick={() => setActiveColorPopover(null)}
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <div className="w-[104px] shrink-0">
                    <ColorHexInput
                      value={barColor}
                      onChange={(hex) =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          barColor: hex,
                        }))
                      }
                    />
                  </div>
                  <div className="flex items-center gap-1.5">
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
                        className="h-5 w-5 cursor-pointer rounded-full border border-black/15 transition-transform hover:scale-110"
                        style={{ backgroundColor: preset }}
                      />
                    ))}
                  </div>
                </div>
              </div>
            )}

            {activeColorPopover === 'source_chip' && (
              <div className="absolute left-32 top-full z-30 mt-2 w-[340px] rounded-[12px] border border-black/10 bg-white/96 p-3.5 shadow-xl backdrop-blur-md">
                <div className="mb-2.5 flex items-center justify-between">
                  <span className="text-[12px] font-semibold text-slate-900">
                    来源圆点与胶囊配色（{selectedProfile.label}）
                  </span>
                  <button
                    type="button"
                    onClick={() => setActiveColorPopover(null)}
                    className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                  >
                    <X className="h-3.5 w-3.5" />
                  </button>
                </div>
                <div className="mb-2.5 flex items-center justify-between gap-2 rounded-[8px] bg-slate-50 px-2.5 py-1.5">
                  <span className="text-[11px] font-medium text-slate-600">
                    圆点颜色对齐状态条
                  </span>
                  <ToggleSwitch
                    checked={selectedProfile.dotFollowBarColor ?? true}
                    onChange={(val) =>
                      updateProfile(effectiveSelectedId, (p) => ({
                        ...p,
                        dotFollowBarColor: val,
                      }))
                    }
                    ariaLabel="圆点颜色对齐状态条"
                  />
                </div>
                <div className="grid grid-cols-3 gap-2">
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">圆点色</span>
                    <ColorHexInput
                      compact
                      value={
                        (selectedProfile.dotFollowBarColor ?? true)
                          ? barColor
                          : selectedProfile.dotColor
                      }
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          dotFollowBarColor: false,
                          dotColor: hex,
                        }))
                      }
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊底色</span>
                    <ColorHexInput
                      compact
                      value={selectedProfile.chipBgColor ?? '#2A384C'}
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          chipBgColor: hex,
                        }))
                      }
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊字色</span>
                    <ColorHexInput
                      compact
                      pickerAlign="right"
                      value={selectedProfile.chipFgColor ?? '#F8FAFC'}
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          chipFgColor: hex,
                        }))
                      }
                    />
                  </div>
                </div>
              </div>
            )}

            {activeColorPopover === 'timer_chip' && (
              <div className="absolute left-56 top-full z-30 mt-2 w-72 rounded-[12px] border border-black/10 bg-white/96 p-3.5 shadow-xl backdrop-blur-md">
                <div className="mb-2.5 flex items-center justify-between">
                  <span className="text-[12px] font-semibold text-slate-900">
                    计时胶囊配色（独立）
                  </span>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      title="恢复跟随来源胶囊"
                      onClick={() =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          timerChipBgColor: undefined,
                          timerChipFgColor: undefined,
                        }))
                      }
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={() => setActiveColorPopover(null)}
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-2.5">
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊底色</span>
                    <ColorHexInput
                      value={timerChipBg}
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          timerChipBgColor: hex,
                        }))
                      }
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊字色</span>
                    <ColorHexInput
                      value={timerChipFg}
                      pickerAlign="right"
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          timerChipFgColor: hex,
                        }))
                      }
                    />
                  </div>
                </div>
              </div>
            )}

            {activeColorPopover === 'parallel_chip' && (
              <div className="absolute left-72 top-full z-30 mt-2 w-72 rounded-[12px] border border-black/10 bg-white/96 p-3.5 shadow-xl backdrop-blur-md">
                <div className="mb-2.5 flex items-center justify-between">
                  <span className="text-[12px] font-semibold text-slate-900">
                    并行数量胶囊配色（独立）
                  </span>
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      title="恢复跟随来源胶囊"
                      onClick={() =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          parallelChipBgColor: undefined,
                          parallelChipFgColor: undefined,
                        }))
                      }
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <RotateCcw className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={() => setActiveColorPopover(null)}
                      className="cursor-pointer rounded p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                    >
                      <X className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-2.5">
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊底色</span>
                    <ColorHexInput
                      value={parallelChipBg}
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          parallelChipBgColor: hex,
                        }))
                      }
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊字色</span>
                    <ColorHexInput
                      value={parallelChipFg}
                      pickerAlign="right"
                      onChange={(hex) =>
                        updateProfile(effectiveSelectedId, (p) => ({
                          ...p,
                          parallelChipFgColor: hex,
                        }))
                      }
                    />
                  </div>
                </div>
              </div>
            )}
          </div>

          {/* 按状态独立配置区（紧凑两行参数布局 + 播放列表；全局接管时轻降对比提示） */}
          <div
            className={`flex flex-col gap-3.5 rounded-[11px] bg-black/[0.025] p-3.5 transition-opacity ${
              isLocalOverriddenByGlobal ? 'opacity-80 hover:opacity-100' : ''
            }`}
          >
            {/* 外部来源专属：当前状态的启停开关、上报标识、行为角色与自定义状态删除 */}
            {isExternalSelected && (
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-black/[0.06] pb-2.5">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-[11.5px] text-slate-500">上报 state 标识</span>
                  <code className="rounded bg-white/90 px-2 py-0.5 font-mono-num text-[11.5px] font-semibold text-sky-800">
                    {activeStateKey}
                  </code>
                  <select
                    value={stateTabMeta.behavior}
                    onChange={(e) => {
                      const nextBeh = e.target.value as AgentStateBehavior;
                      const behMeta =
                        STATE_BEHAVIOR_OPTIONS.find((b) => b.value === nextBeh) ??
                        STATE_BEHAVIOR_OPTIONS[0];
                      updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                        ...r,
                        behavior: nextBeh,
                        maxDisplaySeconds: r.maxDisplaySeconds ?? behMeta.defaultMaxSec,
                        staleTimeoutSeconds: r.staleTimeoutSeconds ?? behMeta.defaultTimeoutSec,
                      }));
                    }}
                    title="决定该状态在多任务仲裁中的优先级、计时与退出策略"
                    className="mica-btn rounded-[7px] px-2 py-0.5 text-[11.5px] text-slate-700 outline-none"
                  >
                    {STATE_BEHAVIOR_OPTIONS.map((opt) => (
                      <option key={opt.value} value={opt.value}>
                        行为：{opt.label}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="flex items-center gap-2.5">
                  <div className="flex items-center gap-1.5">
                    <span className="text-[11.5px] text-slate-600">
                      {currentStateEnabled ? '接收此状态' : '已屏蔽此状态'}
                    </span>
                    <ToggleSwitch
                      checked={currentStateEnabled}
                      ariaLabel={`启用状态 ${activeStateKey}`}
                      onChange={(val) =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          enabled: val,
                        }))
                      }
                    />
                  </div>
                  {!stateTabMeta.isBuiltin && (
                    <button
                      type="button"
                      onClick={() => handleDeleteCustomState(activeStateKey)}
                      className="mica-btn-danger inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] font-medium"
                    >
                      <Trash2 className="h-3 w-3" />
                      删除状态
                    </button>
                  )}
                </div>
              </div>
            )}

            {/* 参数紧凑两行布局：首行「状态显示名 + 最长显示 + 超时时长」，次行「状态提示音 + 重复 + 试听」 */}
            {(() => {
              const customPresets = config.alerts.customPresets ?? [];
              const stRule = selectedProfile.states?.[activeStateKey];
              const currentSoundId = normalizeLegacySoundId(stRule?.soundId);
              const currentSoundRepeat = stRule?.soundRepeat ?? 1;
              const nowHour = new Date().getHours();
              const qStart = config.alerts.quietStartHour;
              const qEnd = config.alerts.quietEndHour;
              const inQuietNow =
                qStart !== qEnd &&
                (qStart < qEnd
                  ? nowHour >= qStart && nowHour < qEnd
                  : nowHour >= qStart || nowHour < qEnd);
              const pad2 = (n: number) => String(n).padStart(2, '0');

              return (
                <div className="flex flex-col gap-3">
                  {/* 首行：状态显示名（6 列）+ 最长显示（3 列）+ 超时时长（3 列） */}
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-12">
                    <div className="flex flex-col gap-1.5 sm:col-span-6">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[12px] font-medium text-slate-700">状态显示名</span>
                        <span className="text-[10.5px] text-slate-400">
                          {supportsUtf8Charset ? `留空默认「${stateTabMeta.label}」` : '需新版固件'}
                        </span>
                      </div>
                      <input
                        type="text"
                        disabled={!supportsUtf8Charset}
                        value={titleDraft}
                        onCompositionStart={() => {
                          titleComposingRef.current = true;
                        }}
                        onCompositionEnd={(e) => {
                          titleComposingRef.current = false;
                          const { value, blocked } = filterTextByFontCharset(
                            e.currentTarget.value,
                            fontCharset?.statusFont ?? null,
                            supportsUtf8Charset,
                            24,
                            supportsBottomCanvas,
                          );
                          notifyBlockedChars('状态显示名', blocked);
                          setTitleDraft(value);
                          updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                            ...r,
                            customTitle: value.trim().length > 0 ? value : undefined,
                          }));
                        }}
                        onChange={(e) => {
                          const raw = e.target.value;
                          if (titleComposingRef.current) {
                            setTitleDraft(raw);
                            return;
                          }
                          const { value, blocked } = filterTextByFontCharset(
                            raw,
                            fontCharset?.statusFont ?? null,
                            supportsUtf8Charset,
                            24,
                            supportsBottomCanvas,
                          );
                          notifyBlockedChars('状态显示名', blocked);
                          setTitleDraft(value);
                          updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                            ...r,
                            customTitle: value.trim().length > 0 ? value : undefined,
                          }));
                        }}
                        placeholder={stateTabMeta.label}
                        className="mica-btn select-text w-full rounded-[8px] px-2.5 py-1.5 text-[12.5px] text-slate-900 outline-none disabled:cursor-not-allowed disabled:opacity-55"
                      />
                    </div>

                    <div
                      className="flex flex-col gap-1.5 sm:col-span-3"
                      title="从进入该状态起算，最长显示 N 秒（0 不限）"
                    >
                      <div className="flex items-center justify-between gap-1">
                        <span className="text-[12px] font-medium text-slate-700">最长显示</span>
                        <span className="text-[10.5px] text-slate-400">0 不限</span>
                      </div>
                      <div className="relative flex items-center">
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
                          className="mica-btn w-full rounded-[8px] py-1.5 pl-2.5 pr-7 font-mono-num text-[12.5px] text-slate-900 outline-none"
                        />
                        <span className="pointer-events-none absolute right-2 text-[11px] text-slate-400">
                          秒
                        </span>
                      </div>
                    </div>

                    <div
                      className="flex flex-col gap-1.5 sm:col-span-3"
                      title="从最后一次收到事件起算，无新事件持续 M 秒后超时退出（0 不判断超时）"
                    >
                      <div className="flex items-center justify-between gap-1">
                        <span className="text-[12px] font-medium text-slate-700">超时时长</span>
                        <span className="text-[10.5px] text-slate-400">0 不限</span>
                      </div>
                      <div className="relative flex items-center">
                        <input
                          type="number"
                          min={0}
                          max={86400}
                          value={staleTimeoutSec}
                          onChange={(e) => {
                            const parsed = Math.max(
                              0,
                              Math.min(86400, Number(e.target.value) || 0),
                            );
                            updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                              ...r,
                              staleTimeoutSeconds: parsed,
                            }));
                          }}
                          className="mica-btn w-full rounded-[8px] py-1.5 pl-2.5 pr-7 font-mono-num text-[12.5px] text-slate-900 outline-none"
                        />
                        <span className="pointer-events-none absolute right-2 text-[11px] text-slate-400">
                          秒
                        </span>
                      </div>
                    </div>
                  </div>

                  {/* 次行：状态提示音轻量单选标签（默认单行完整展示；含自定义音效时支持行内横向滑动） */}
                  <div className="flex flex-col gap-1.5">
                    <div className="flex min-h-[28px] flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5">
                        <Volume2
                          className={`h-3.5 w-3.5 ${
                            currentSoundId ? 'text-[#ff5b1c]' : 'text-slate-400'
                          }`}
                        />
                        <span className="text-[12px] font-medium text-slate-700">状态提示音</span>
                        {!config.alerts.enabled && currentSoundId && (
                          <span className="rounded-full bg-amber-500/15 px-1.5 py-0.2 text-[10px] font-medium text-amber-800">
                            总开关已关
                          </span>
                        )}
                        {config.alerts.enabled && inQuietNow && currentSoundId && (
                          <span
                            title={`当前处于夜间静音时段 (${pad2(qStart)}:00–${pad2(qEnd)}:00)，可在「硬件设置 → 夜间控制」调整`}
                            className="rounded-full bg-amber-500/15 px-1.5 py-0.2 text-[10px] font-medium text-amber-800"
                          >
                            夜间静音中
                          </span>
                        )}
                      </div>

                      {currentSoundId && (
                        <div className="flex shrink-0 items-center gap-2">
                          <div className="flex items-center gap-1 text-[11px] text-slate-600">
                            <span>重复</span>
                            <input
                              type="number"
                              min={1}
                              max={5}
                              value={currentSoundRepeat}
                              onChange={(e) => {
                                const rep = Math.max(
                                  1,
                                  Math.min(5, Number(e.target.value) || 1),
                                );
                                updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                                  ...r,
                                  soundRepeat: rep,
                                }));
                              }}
                              className="mica-btn w-11 rounded-[6px] px-1.5 py-0.5 text-center font-mono-num text-[11px] outline-none"
                            />
                            <span>次</span>
                          </div>
                          <button
                            type="button"
                            title={summary.deviceConnected ? '实机试播' : '电脑试听'}
                            onClick={() => {
                              if (summary.deviceConnected && summary.capabilities.supportsBuzzer) {
                                void playBuzzerPreset(currentSoundId, currentSoundRepeat).catch(
                                  () => {
                                    const resolved = resolveSoundForBrowser(
                                      currentSoundId,
                                      customPresets,
                                      currentSoundRepeat,
                                    );
                                    if (resolved) {
                                      previewBuzzerInBrowser(resolved.repeat, resolved.steps);
                                    }
                                  },
                                );
                              } else {
                                const resolved = resolveSoundForBrowser(
                                  currentSoundId,
                                  customPresets,
                                  currentSoundRepeat,
                                );
                                if (resolved) {
                                  previewBuzzerInBrowser(resolved.repeat, resolved.steps);
                                }
                              }
                            }}
                            className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[6px] px-2 py-0.5 text-[11px] font-medium text-slate-700"
                          >
                            <Play className="h-3 w-3 fill-current" />
                            试听
                          </button>
                        </div>
                      )}
                    </div>

                    <div
                      ref={soundRowRef}
                      role="radiogroup"
                      aria-label="选择状态提示音"
                      className="flex flex-nowrap items-center gap-1.5 overflow-x-auto overscroll-contain py-0.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
                    >
                      <button
                        type="button"
                        role="radio"
                        aria-checked={!currentSoundId}
                        onClick={() =>
                          updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                            ...r,
                            soundId: undefined,
                          }))
                        }
                        className={`shrink-0 cursor-pointer rounded-[7px] border px-2.5 py-1 text-[11.5px] transition ${
                          !currentSoundId
                            ? 'border-slate-400/70 bg-slate-200/90 font-semibold text-slate-800 shadow-2xs'
                            : 'border-slate-900/[0.08] bg-white/85 text-slate-600 hover:border-slate-900/20 hover:bg-white hover:text-slate-900'
                        }`}
                      >
                        关闭
                      </button>

                      {BUILTIN_BUZZER_PRESETS.map((p) => {
                        const selected = currentSoundId === p.id;
                        return (
                          <button
                            key={p.id}
                            type="button"
                            role="radio"
                            aria-checked={selected}
                            onClick={() =>
                              updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                                ...r,
                                soundId: p.id,
                              }))
                            }
                            className={`shrink-0 cursor-pointer rounded-[7px] border px-2.5 py-1 text-[11.5px] transition ${
                              selected
                                ? 'border-[#ff5b1c] bg-[#ff5b1c]/12 font-semibold text-[#d94a12] shadow-2xs'
                                : 'border-slate-900/[0.08] bg-white/85 text-slate-600 hover:border-slate-900/20 hover:bg-white hover:text-slate-900'
                            }`}
                          >
                            {p.name}
                          </button>
                        );
                      })}

                      {customPresets.length > 0 && (
                        <>
                          <span
                            aria-hidden="true"
                            className="mx-0.5 h-4 w-px shrink-0 bg-slate-900/12"
                          />
                          {customPresets.map((p) => {
                            const selected = currentSoundId === p.id;
                            return (
                              <button
                                key={p.id}
                                type="button"
                                role="radio"
                                aria-checked={selected}
                                onClick={() =>
                                  updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                                    ...r,
                                    soundId: p.id,
                                  }))
                                }
                                className={`shrink-0 cursor-pointer rounded-[7px] border px-2.5 py-1 text-[11.5px] transition ${
                                  selected
                                    ? 'border-[#ff5b1c] bg-[#ff5b1c]/12 font-semibold text-[#d94a12] shadow-2xs'
                                    : 'border-slate-900/[0.08] bg-white/85 text-slate-600 hover:border-slate-900/20 hover:bg-white hover:text-slate-900'
                                }`}
                              >
                                ★ {p.name}
                              </button>
                            );
                          })}
                        </>
                      )}
                    </div>
                  </div>
                </div>
              );
            })()}

            {/* 表情/图片可视化拖拽播放列表（单行平衡顶栏） */}
            <div className="flex flex-col gap-2.5 border-t border-black/[0.06] pt-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5">
                  <ListVideo className="h-3.5 w-3.5 text-[#ff5b1c]" />
                  <span className="text-[12.5px] font-semibold text-slate-800">
                    表情 / 图片播放列表
                  </span>
                  <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[10.5px] text-slate-600">
                    {faceIds.length}/{AGENT_PLAYLIST_MAX}
                  </span>
                  <span
                    title="保存在电脑端，按顺序循环播放，支持拖拽排序（静图约 1 秒切换，GIF 播完一轮）。"
                    className="inline-flex cursor-help items-center text-slate-400 hover:text-slate-600"
                  >
                    <HelpCircle className="h-3.5 w-3.5" />
                  </span>
                </div>

                <div className="flex items-center gap-2">
                  <span className="font-mono-num text-[11px] text-slate-400">
                    {summary.deviceConnected
                      ? hwFacesLoading
                        ? '正在回读硬件…'
                        : hwFaces?.mediaAvailable
                          ? `设备 ${mediaSlotList.length}/${hwFaces.mediaMaxSlots} 槽 · ${hwFaces.mediaTotalFrames} 帧`
                          : '设备暂无自定义图'
                      : '未连接设备'}
                  </span>

                  {summary.deviceConnected && (
                    <button
                      type="button"
                      disabled={hwFacesLoading}
                      onClick={() => void handleRefreshHwFaces()}
                      title="重新回读设备中保存的图片/GIF 与内置表情目录"
                      className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] font-medium text-slate-700 disabled:opacity-50"
                    >
                      <RefreshCw
                        className={`h-3 w-3 ${hwFacesLoading ? 'animate-spin' : ''}`}
                      />
                      刷新
                    </button>
                  )}

                  {faceIds.length > 0 && (
                    <button
                      type="button"
                      onClick={clearPlaylist}
                      title="清空播放列表，恢复跟随默认动画"
                      className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] font-medium text-slate-600 hover:text-slate-900"
                    >
                      <RotateCcw className="h-3 w-3" />
                      重置
                    </button>
                  )}
                </div>
              </div>

                {/* 拖拽式播放列表磁贴网格 */}
                <div className="flex flex-wrap items-center gap-2">
                  {faceIds.map((rawId, idx) => {
                    const u = normalizeFaceWireId(rawId);
                    const isAuto = u === FACE_WIRE_AUTO;
                    const isRandom = u === FACE_WIRE_RANDOM;
                    const customSlotIdx = customSlotIndexFromWireId(u);
                    const slotEntry =
                      customSlotIdx !== null ? mediaSlotMap.get(customSlotIdx) : undefined;
                    const builtinItem = builtinFaceMap.get(u);
                    const isDragTarget =
                      plDragOver === idx && plDragFrom !== null && plDragFrom !== idx;

                    return (
                      <div
                        key={`${idx}-${u}`}
                        draggable
                        onDragStart={(e) => {
                          setPlDragFrom(idx);
                          e.dataTransfer.effectAllowed = 'move';
                        }}
                        onDragOver={(e) => {
                          e.preventDefault();
                          e.dataTransfer.dropEffect = 'move';
                          if (plDragOver !== idx) setPlDragOver(idx);
                        }}
                        onDragLeave={() => {
                          if (plDragOver === idx) setPlDragOver(null);
                        }}
                        onDrop={(e) => {
                          e.preventDefault();
                          if (plDragFrom !== null && plDragFrom !== idx) {
                            reorderPlaylistItem(plDragFrom, idx);
                          }
                          setPlDragFrom(null);
                          setPlDragOver(null);
                        }}
                        onDragEnd={() => {
                          setPlDragFrom(null);
                          setPlDragOver(null);
                        }}
                        title={
                          isAuto
                            ? 'AUTO（默认动画，可拖拽排序）'
                            : isRandom
                              ? '随机内置表情（可拖拽排序）'
                              : customSlotIdx !== null
                                ? `设备槽 #${String(customSlotIdx + 1).padStart(2, '0')}${slotEntry ? (slotEntry.slot.isGif ? ` · GIF ${slotEntry.slot.frameCount}帧` : ' · 静图') : '（当前设备未检测到该槽位）'}（可拖拽排序）`
                                : `内置：${builtinItem ? formatBuiltinFaceLabel(builtinItem.key) : formatWireIdShort(u)}（可拖拽排序）`
                        }
                        className={`group relative flex h-[72px] w-[72px] cursor-grab flex-col items-center justify-center overflow-hidden rounded-[10px] border transition active:cursor-grabbing ${
                          isDragTarget
                            ? 'scale-105 border-[#ff5b1c] ring-2 ring-[#ff5b1c]/40'
                            : customSlotIdx !== null && slotEntry?.thumbUrl
                              ? 'border-slate-800/80 bg-[#0b0c0f]'
                              : customSlotIdx !== null
                                ? 'border-amber-400/70 bg-amber-50/80'
                                : 'border-black/10 bg-white/90 hover:border-black/20'
                        } ${plDragFrom === idx ? 'opacity-45' : 'opacity-100'}`}
                      >
                        {/* 左上序号 */}
                        <span
                          className={`pointer-events-none absolute left-1 top-1 z-10 rounded px-1 py-0.2 font-mono-num text-[9.5px] font-bold ${
                            customSlotIdx !== null && slotEntry?.thumbUrl
                              ? 'bg-black/65 text-white/90'
                              : 'bg-black/[0.06] text-slate-500'
                          }`}
                        >
                          {String(idx + 1).padStart(2, '0')}
                        </span>

                        {/* 右上角删除按钮 */}
                        <button
                          type="button"
                          title="移除此项"
                          onClick={(e) => {
                            e.stopPropagation();
                            removePlaylistItem(idx);
                          }}
                          className="absolute right-1 top-1 z-10 flex h-4 w-4 cursor-pointer items-center justify-center rounded-full bg-black/60 text-white opacity-80 transition hover:bg-red-500 hover:opacity-100"
                        >
                          <X className="h-2.5 w-2.5" />
                        </button>

                        {/* 主体内容 */}
                        {isAuto ? (
                          <>
                            <Sparkles className="h-4 w-4 text-[#ff5b1c]" />
                            <span className="mt-1 text-[11px] font-bold text-slate-800">
                              AUTO
                            </span>
                            <span className="text-[9.5px] text-slate-400">默认</span>
                          </>
                        ) : isRandom ? (
                          <>
                            <Shuffle className="h-4 w-4 text-sky-500" />
                            <span className="mt-1 text-[11px] font-bold text-slate-800">
                              随机
                            </span>
                            <span className="text-[9.5px] text-slate-400">内置</span>
                          </>
                        ) : customSlotIdx !== null ? (
                          slotEntry?.thumbUrl ? (
                            <>
                              <img
                                src={slotEntry.thumbUrl}
                                alt={`槽位 #${customSlotIdx + 1}`}
                                draggable={false}
                                className="h-full w-full object-contain p-1"
                                style={{ imageRendering: 'pixelated' }}
                              />
                              <span className="pointer-events-none absolute inset-x-1 bottom-1 flex items-center justify-between rounded bg-black/70 px-1 py-0.2 font-mono-num text-[9.5px] font-bold text-white">
                                <span>#{String(customSlotIdx + 1).padStart(2, '0')}</span>
                                {slotEntry.slot.isGif && (
                                  <span className="rounded bg-[#ff5b1c] px-1 text-[8px] leading-tight text-white">
                                    GIF
                                  </span>
                                )}
                              </span>
                            </>
                          ) : (
                            <>
                              <ImageIcon className="h-4 w-4 text-amber-600" />
                              <span className="mt-1 font-mono-num text-[11px] font-bold text-amber-900">
                                #{String(customSlotIdx + 1).padStart(2, '0')}
                              </span>
                              <span className="text-[9px] text-amber-700">
                                {summary.deviceConnected ? '未安装' : '需连机'}
                              </span>
                            </>
                          )
                        ) : (
                          <div className="relative flex h-full w-full flex-col items-center justify-center overflow-hidden rounded-[9px] bg-[#090b10]">
                            <BuiltinFaceCanvas
                              kind={
                                builtinItem?.kind === 'builtin-icon' || ((u >>> 24) & 0xff) === 0x02
                                  ? 'builtin-icon'
                                  : 'builtin-face'
                              }
                              faceKey={builtinItem?.key ?? 'idle'}
                              width={68}
                              height={50}
                              className="rounded-none"
                            />
                            <span className="absolute inset-x-0 bottom-0 truncate bg-black/75 px-1 py-0.5 text-center text-[9.5px] font-semibold text-white">
                              {builtinItem
                                ? formatBuiltinFaceLabel(builtinItem.key)
                                : formatWireIdShort(u)}
                            </span>
                          </div>
                        )}
                      </div>
                    );
                  })}

                  {/* + 添加按钮磁贴 */}
                  {faceIds.length < AGENT_PLAYLIST_MAX && (
                    <button
                      type="button"
                      onClick={() => setPickerOpen(true)}
                      className="flex h-[72px] w-[72px] cursor-pointer flex-col items-center justify-center gap-1 rounded-[10px] border border-dashed border-black/20 bg-white/50 text-slate-500 transition hover:border-[#ff5b1c] hover:bg-[#ff5b1c]/[0.04] hover:text-[#ff5b1c]"
                    >
                      <Plus className="h-4 w-4" />
                      <span className="text-[11px] font-medium">添加</span>
                    </button>
                  )}
                </div>

              {faceIds.length === 0 && (
                <span className="text-[11px] text-slate-400">
                  当前跟随设备默认动画，点击「+ 添加」可自定义播放序列。
                </span>
              )}
            </div>
          </div>
        </section>
      )}

      {/* 4. 全局显示与多任务策略（统一收纳跨 Agent 全局设置，默认折叠保持页面清爽） */}
      <section className="mica-card flex flex-col rounded-[14px] transition-opacity">
        <button
          type="button"
          aria-expanded={globalDisplayOpen}
          onClick={() => setGlobalDisplayOpen((v) => !v)}
          className="flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-left transition hover:bg-black/[0.015]"
        >
          <div className="flex min-w-0 items-center gap-2">
            <SlidersHorizontal className="h-4 w-4 shrink-0 text-[#ff5b1c]" />
            <span className="shrink-0 text-[13px] font-semibold text-slate-800">
              全局显示与多任务策略
            </span>
            {!globalDisplayOpen && (
              <span className="ml-1 truncate text-[11.5px] text-slate-400">
                {(config.agentRuntime.parallelSwitchMode ?? 'latest_active') === 'latest_active'
                  ? '最新活跃优先'
                  : '固定时间切换'}{' '}
                · {config.agentRuntime.parallelSwitchSeconds ?? 10}秒 ·{' '}
                {showActionSteps ? '显示步数' : '隐藏步数'} ·{' '}
                {showParallelCount ? '并行胶囊开' : '并行胶囊关'}
              </span>
            )}
          </div>
          <span className="inline-flex shrink-0 items-center gap-1 text-[11.5px] font-medium text-slate-500">
            {globalDisplayOpen ? '收起' : '展开'}
            <ChevronDown
              className={`h-4 w-4 transition-transform ${globalDisplayOpen ? 'rotate-180' : ''}`}
            />
          </span>
        </button>

        {globalDisplayOpen && (
          <div className="flex flex-col gap-3 border-t border-black/[0.06] px-4 pb-4 pt-3">
            {/* 多 Agent 并行切换策略 */}
            <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-[10px] border border-black/[0.06] bg-white/60 px-3 py-2.5">
              <div className="flex flex-wrap items-center gap-2.5">
                <span className="text-[12px] font-semibold text-slate-800">多 Agent 并行切换</span>
                <div
                  role="radiogroup"
                  aria-label="多 Agent 并行切换模式"
                  className="inline-flex rounded-[8px] bg-black/[0.06] p-0.5 text-[11.5px]"
                >
                  {(
                    [
                      {
                        id: 'latest_active',
                        label: '最新活跃优先',
                        hint: '当前活跃 Agent 持续动作时刷新保护期保持显示；超过保护时间无动作再切换到最新有动作的 Agent',
                      },
                      {
                        id: 'carousel',
                        label: '固定时间切换',
                        hint: '同优先级多 Agent 按固定间隔依次轮播显示',
                      },
                    ] as const
                  ).map((opt) => {
                    const active =
                      (config.agentRuntime.parallelSwitchMode ?? 'latest_active') === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        title={opt.hint}
                        onClick={() =>
                          onUpdateConfig((c) => ({
                            ...c,
                            agentRuntime: {
                              ...c.agentRuntime,
                              parallelSwitchMode: opt.id,
                            },
                          }))
                        }
                        className={`cursor-pointer rounded-[6px] px-2.5 py-1 font-medium transition ${
                          active
                            ? 'bg-white text-[#ff5b1c] shadow-xs'
                            : 'text-slate-600 hover:text-slate-900'
                        }`}
                      >
                        {opt.label}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex items-center gap-1.5">
                <span className="text-[12px] font-medium text-slate-600">
                  {(config.agentRuntime.parallelSwitchMode ?? 'latest_active') === 'latest_active'
                    ? '保护时间'
                    : '切换间隔'}
                </span>
                <input
                  type="number"
                  min={1}
                  max={300}
                  value={config.agentRuntime.parallelSwitchSeconds ?? 10}
                  onChange={(e) => {
                    const parsed = Math.max(1, Math.min(300, Number(e.target.value) || 10));
                    onUpdateConfig((c) => ({
                      ...c,
                      agentRuntime: {
                        ...c.agentRuntime,
                        parallelSwitchSeconds: parsed,
                      },
                    }));
                  }}
                  className="mica-btn w-14 rounded-[7px] px-2 py-1 text-center font-mono-num text-[12px] outline-none"
                />
                <span className="text-[11.5px] text-slate-500">秒</span>
              </div>
            </div>

            {/* 胶囊附加格式：来源追加步数 & 并行数量胶囊 */}
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5 rounded-[10px] border border-black/[0.06] bg-white/60 px-3 py-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[12px] font-medium text-slate-700">显示任务步数</span>
                  <ToggleSwitch
                    checked={showActionSteps}
                    onChange={(checked) =>
                      onUpdateConfig((prev) => ({
                        ...prev,
                        agentRuntime: {
                          ...prev.agentRuntime,
                          showActionSteps: checked,
                        },
                      }))
                    }
                    ariaLabel="开关来源追加执行步数"
                  />
                </div>
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <span className="inline-flex max-w-full items-center truncate rounded-full bg-[#ff5b1c] px-2.5 py-0.5 font-mono-num text-[11.5px] font-semibold text-white shadow-xs">
                      Agent
                      {showActionSteps ? `${stepsPrefixDraft}3${stepsSuffixDraft}` : ''}
                    </span>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <input
                      type="text"
                      disabled={!showActionSteps}
                      value={stepsPrefixDraft}
                      onCompositionStart={() => {
                        stepsPrefixComposingRef.current = true;
                      }}
                      onCompositionEnd={(e) => {
                        stepsPrefixComposingRef.current = false;
                        const { value, blocked } = filterTextByFontCharset(
                          e.currentTarget.value,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('步数前缀', blocked);
                        setStepsPrefixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, actionStepsPrefix: value },
                        }));
                      }}
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (stepsPrefixComposingRef.current) {
                          setStepsPrefixDraft(raw);
                          return;
                        }
                        const { value, blocked } = filterTextByFontCharset(
                          raw,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('步数前缀', blocked);
                        setStepsPrefixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, actionStepsPrefix: value },
                        }));
                      }}
                      placeholder="前缀"
                      className="mica-btn select-text w-14 rounded-[7px] px-2 py-1 text-center text-[12px] text-slate-900 outline-none disabled:cursor-not-allowed disabled:opacity-50"
                    />
                    <input
                      type="text"
                      disabled={!showActionSteps}
                      value={stepsSuffixDraft}
                      onCompositionStart={() => {
                        stepsSuffixComposingRef.current = true;
                      }}
                      onCompositionEnd={(e) => {
                        stepsSuffixComposingRef.current = false;
                        const { value, blocked } = filterTextByFontCharset(
                          e.currentTarget.value,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('步数后缀', blocked);
                        setStepsSuffixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, actionStepsSuffix: value },
                        }));
                      }}
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (stepsSuffixComposingRef.current) {
                          setStepsSuffixDraft(raw);
                          return;
                        }
                        const { value, blocked } = filterTextByFontCharset(
                          raw,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('步数后缀', blocked);
                        setStepsSuffixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, actionStepsSuffix: value },
                        }));
                      }}
                      placeholder="后缀"
                      className="mica-btn select-text w-14 rounded-[7px] px-2 py-1 text-center text-[12px] text-slate-900 outline-none disabled:cursor-not-allowed disabled:opacity-50"
                    />
                  </div>
                </div>
              </div>

              <div className="flex flex-col gap-1.5 rounded-[10px] border border-black/[0.06] bg-white/60 px-3 py-2.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="text-[12px] font-medium text-slate-700">显示任务并行数量</span>
                    {showParallelCount && (
                      <button
                        type="button"
                        disabled={!supportsUtf8Charset}
                        onClick={() =>
                          onUpdateConfig((prev) => ({
                            ...prev,
                            agentRuntime: {
                              ...prev.agentRuntime,
                              showParallelWhenSingle: !showParallelWhenSingle,
                            },
                          }))
                        }
                        className={`cursor-pointer rounded-full px-2 py-0.5 text-[10.5px] font-medium transition disabled:cursor-not-allowed disabled:opacity-50 ${
                          showParallelWhenSingle
                            ? 'bg-[#ff5b1c]/12 text-[#d94a12]'
                            : 'bg-slate-200/80 text-slate-600 hover:bg-slate-200'
                        }`}
                      >
                        {showParallelWhenSingle ? '单任务显示：开' : '仅≥2并行显示'}
                      </button>
                    )}
                  </div>
                  <ToggleSwitch
                    checked={showParallelCount}
                    disabled={!supportsUtf8Charset}
                    onChange={(checked) =>
                      onUpdateConfig((prev) => ({
                        ...prev,
                        agentRuntime: {
                          ...prev.agentRuntime,
                          showParallelCount: checked,
                        },
                      }))
                    }
                    ariaLabel="开关并行活跃数量胶囊"
                  />
                </div>
                <div className="flex items-center justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    {showParallelCount && (
                      <span className="inline-flex max-w-full items-center truncate rounded-full bg-[#ff5b1c] px-2.5 py-0.5 font-mono-num text-[11.5px] font-semibold text-white shadow-xs">
                        {`${parallelPrefixDraft}3${parallelSuffixDraft}`}
                      </span>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <input
                      type="text"
                      disabled={!supportsUtf8Charset || !showParallelCount}
                      value={parallelPrefixDraft}
                      onCompositionStart={() => {
                        parallelPrefixComposingRef.current = true;
                      }}
                      onCompositionEnd={(e) => {
                        parallelPrefixComposingRef.current = false;
                        const { value, blocked } = filterTextByFontCharset(
                          e.currentTarget.value,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('并行前缀', blocked);
                        setParallelPrefixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, parallelCountPrefix: value },
                        }));
                      }}
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (parallelPrefixComposingRef.current) {
                          setParallelPrefixDraft(raw);
                          return;
                        }
                        const { value, blocked } = filterTextByFontCharset(
                          raw,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('并行前缀', blocked);
                        setParallelPrefixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, parallelCountPrefix: value },
                        }));
                      }}
                      placeholder="前缀"
                      className="mica-btn select-text w-14 rounded-[7px] px-2 py-1 text-center text-[12px] text-slate-900 outline-none disabled:cursor-not-allowed disabled:opacity-50"
                    />
                    <input
                      type="text"
                      disabled={!supportsUtf8Charset || !showParallelCount}
                      value={parallelSuffixDraft}
                      onCompositionStart={() => {
                        parallelSuffixComposingRef.current = true;
                      }}
                      onCompositionEnd={(e) => {
                        parallelSuffixComposingRef.current = false;
                        const { value, blocked } = filterTextByFontCharset(
                          e.currentTarget.value,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('并行后缀', blocked);
                        setParallelSuffixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, parallelCountSuffix: value },
                        }));
                      }}
                      onChange={(e) => {
                        const raw = e.target.value;
                        if (parallelSuffixComposingRef.current) {
                          setParallelSuffixDraft(raw);
                          return;
                        }
                        const { value, blocked } = filterTextByFontCharset(
                          raw,
                          fontCharset?.labelFont ?? null,
                          supportsUtf8Charset,
                          12,
                          supportsBottomCanvas,
                        );
                        notifyBlockedChars('并行后缀', blocked);
                        setParallelSuffixDraft(value);
                        onUpdateConfig((prev) => ({
                          ...prev,
                          agentRuntime: { ...prev.agentRuntime, parallelCountSuffix: value },
                        }));
                      }}
                      placeholder="后缀"
                      className="mica-btn select-text w-14 rounded-[7px] px-2 py-1 text-center text-[12px] text-slate-900 outline-none disabled:cursor-not-allowed disabled:opacity-50"
                    />
                  </div>
                </div>
              </div>
            </div>
          </div>
        )}
      </section>

      {/* 5. 外部插件接入指引和测试（与全局显示策略同级，默认收起） */}
      <section className="mica-card flex flex-col rounded-[14px]">
        <button
          type="button"
          aria-expanded={externalGuideOpen}
          onClick={() => setExternalGuideOpen((v) => !v)}
          className="flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-left transition hover:bg-black/[0.015]"
        >
          <div className="flex min-w-0 items-center gap-2">
            <Plug className="h-4 w-4 shrink-0 text-sky-600" />
            <span className="shrink-0 text-[13px] font-semibold text-slate-800">
              外部插件接入指引和测试
            </span>
            {!externalGuideOpen && (
              <span className="ml-1 truncate font-mono-num text-[11.5px] text-slate-400">
                http://127.0.0.1:{summary.bridgePort || 17307}/v1/agent/report
                {targetExternalProfile ? ` · ${targetExternalProfile.label}` : ''}
              </span>
            )}
          </div>
          <span className="inline-flex shrink-0 items-center gap-1 text-[11.5px] font-medium text-slate-500">
            {externalGuideOpen ? '收起' : '展开'}
            <ChevronDown
              className={`h-4 w-4 transition-transform ${externalGuideOpen ? 'rotate-180' : ''}`}
            />
          </span>
        </button>

        {externalGuideOpen && (
          <div className="flex flex-col gap-3 border-t border-black/[0.06] px-4 pb-4 pt-3 text-[11.5px] text-slate-600">
            {/* 3 步极简接入流程说明（无需先建外部来源，插件就位即可自动发现） */}
            <div className="flex flex-col gap-1.5 rounded-[10px] border border-sky-200/75 bg-sky-50/45 px-3 py-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-[12px] font-semibold text-slate-800">
                  3 步接入任意 AI 工具 / 插件（支持自动发现）
                </span>
                <span className="font-mono-num text-[10.5px] text-slate-500">
                  POST http://127.0.0.1:{summary.bridgePort || 17307}/v1/agent/report
                </span>
              </div>
              <ol className="list-decimal space-y-1 pl-4 text-[11.5px] leading-relaxed text-slate-600">
                <li>
                  点击下方「复制 AI 接入提示词」发送给目标平台（如 DeepSeek Harness、Cursor、OpenCode、自研脚本等）的 AI，或参考示例仓库安装/编写插件。
                </li>
                <li>
                  插件启动时调用{' '}
                  <code className="rounded bg-white/85 px-1 py-0.2 font-mono-num text-[10.5px] text-slate-800">
                    /v1/agent/register
                  </code>{' '}
                  声明能力，运行中向{' '}
                  <code className="rounded bg-white/85 px-1 py-0.2 font-mono-num text-[10.5px] text-slate-800">
                    /v1/agent/report
                  </code>{' '}
                  发送状态 JSON（最少仅需{' '}
                  <code className="rounded bg-white/85 px-1 py-0.2 font-mono-num text-[10.5px] text-slate-800">
                    {`{"agent":"${targetExternalId || 'my-agent-plugin'}","state":"${targetExternalStateKey}"}`}
                  </code>
                  ）。
                </li>
                <li>
                  插件上报到位后，上方「管理来源」会自动发现新来源并亮起角标，点击「一键收编」即可独立定制表情、配色与提示音。
                </li>
              </ol>
            </div>

            {/* 提示词导出、示例仓库与测试命令操作栏（始终可用） */}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => {
                    if (targetExternalProfile) {
                      const prompt = buildExternalAiIntegrationPrompt(
                        targetExternalId,
                        targetExternalProfile,
                        summary.bridgePort || 17307,
                      );
                      void copyTextSafe(
                        prompt,
                        `已复制针对「${targetExternalProfile.label}」的 AI 接入提示词（含参考仓库与已启用状态）`,
                      );
                    } else {
                      const prompt = buildGenericExternalAiIntegrationPrompt(
                        summary.bridgePort || 17307,
                      );
                      void copyTextSafe(
                        prompt,
                        '已复制通用 AI 接入提示词（含自动注册协议与示例仓库），直接粘贴给目标平台 AI 即可',
                      );
                    }
                  }}
                  className="flex cursor-pointer items-center gap-1 rounded-[7px] bg-[#ff5b1c] px-2.5 py-1 text-[11.5px] font-semibold text-white shadow-xs hover:bg-[#e84f14]"
                >
                  <Copy className="h-3 w-3" />
                  {targetExternalProfile
                    ? `复制接入提示词（${targetExternalProfile.label}）`
                    : '复制 AI 接入提示词'}
                </button>
                <button
                  type="button"
                  title={PEEKBIT_CONNECT_REPO_URL}
                  onClick={() => void openConnectRepoUrl()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-sky-700"
                >
                  <ExternalLink className="h-3 w-3" />
                  示例仓库 peekbit-connect
                </button>
                <button
                  type="button"
                  onClick={() => {
                    const cmd = buildExternalPowerShellExample(
                      targetExternalId || 'my-agent-plugin',
                      targetExternalStateKey,
                      summary.bridgePort || 17307,
                    );
                    void copyTextSafe(cmd, '已复制 PowerShell 测试命令');
                  }}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700"
                >
                  <Terminal className="h-3 w-3" />
                  复制测试命令
                </button>
              </div>

              {externalSourceIds.length > 0 && !isExternalSelected && (
                <select
                  value={targetExternalId}
                  onChange={(e) => setGuideExternalId(e.target.value)}
                  aria-label="选择提示词与测试目标"
                  className="mica-btn rounded-[7px] px-2 py-1 text-[11.5px] text-slate-700 outline-none"
                >
                  <option value="">模式：通用新插件（自动发现）</option>
                  {externalSourceIds.map((id) => (
                    <option key={id} value={id}>
                      已有来源：{profiles[id].label} ({id})
                    </option>
                  ))}
                </select>
              )}
            </div>

            {externalGuideHint && (
              <div className="rounded-[8px] bg-emerald-50/90 px-2.5 py-1.5 text-[11.5px] text-emerald-700">
                {externalGuideHint}
              </div>
            )}

            {/* 快速联调测试区 */}
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-black/[0.06] pt-2.5">
              {targetExternalProfile ? (
                <>
                  <span className="text-[11px] text-slate-500">
                    快速验证（{targetExternalProfile.label}）：直接走完整上报 → 裁决 → 副屏/蜂鸣链路
                  </span>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={
                        externalSimBusy || !targetExternalEnabled || !targetExternalStateEnabled
                      }
                      onClick={async () => {
                        setExternalSimBusy(true);
                        try {
                          const res = await simulateExternalAgentReport({
                            agentId: targetExternalId,
                            stateKey: targetExternalStateKey,
                          });
                          if (res.accepted) {
                            flashExternalHint(
                              `模拟上报成功：${res.stateLabel ?? res.state}（已送入裁决与副屏队列）`,
                            );
                          } else {
                            flashExternalHint(
                              `未生效：${res.hint ?? res.reason ?? '请检查配置'}`,
                            );
                          }
                          const snap = await getAgentIngressStatus().catch(() => null);
                          if (snap) setIngress(snap);
                        } finally {
                          setExternalSimBusy(false);
                        }
                      }}
                      className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-sky-700 disabled:cursor-not-allowed disabled:opacity-45"
                    >
                      <Play className="h-3 w-3 fill-current" />
                      模拟上报「{targetExternalStateTitle}」
                    </button>
                    <button
                      type="button"
                      disabled={externalSimBusy}
                      onClick={async () => {
                        setExternalSimBusy(true);
                        try {
                          await clearExternalAgentSession(targetExternalId);
                          flashExternalHint('已清空该来源测试会话并退回时钟');
                          const snap = await getAgentIngressStatus().catch(() => null);
                          if (snap) setIngress(snap);
                        } finally {
                          setExternalSimBusy(false);
                        }
                      }}
                      className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2.5 py-1 text-[11.5px] text-slate-600 disabled:opacity-45"
                    >
                      <Square className="h-2.5 w-2.5 fill-current" />
                      退回时钟
                    </button>
                  </div>
                </>
              ) : (
                <>
                  <span className="text-[11px] text-slate-500">
                    {externalSourceIds.length > 0
                      ? '如需在界面内一键模拟上报，可在上方下拉框选择已有外部来源，或直接点击该来源卡片。'
                      : '插件完成上报后会自动出现在上方「管理来源」中，支持一键收编与联调测试。'}
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      setAddingCustom(true);
                      setCardsExpanded(true);
                    }}
                    className="mica-btn shrink-0 cursor-pointer rounded-[7px] px-2.5 py-1 text-[11.5px] font-medium text-sky-700"
                  >
                    打开管理来源
                  </button>
                </>
              )}
            </div>
          </div>
        )}
      </section>

      {/* 6. 底部状态日志（默认折叠，减少主配置页视觉干扰） */}
      <section className="mica-card flex flex-col rounded-[14px]">
        <button
          type="button"
          aria-expanded={logsExpanded}
          onClick={() => setLogsExpanded((v) => !v)}
          className="flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-left transition hover:bg-black/[0.015]"
        >
          <div className="flex min-w-0 items-center gap-2">
            <ScrollText className="h-4 w-4 shrink-0 text-slate-500" />
            <span className="shrink-0 text-[13px] font-semibold text-slate-800">状态日志</span>
            <span className="shrink-0 rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[10.5px] text-slate-600">
              {allLogs.length}
            </span>
            {!logsExpanded && allLogs.length > 0 && (
              <span className="ml-1 truncate font-mono-num text-[11px] text-slate-400">
                最新：{formatLogTime(allLogs[allLogs.length - 1].timestampMs)}{' '}
                {allLogs[allLogs.length - 1].summary}
              </span>
            )}
          </div>

          <span className="inline-flex shrink-0 items-center gap-1 text-[11.5px] font-medium text-slate-500">
            {logsExpanded ? '收起' : '展开'}
            <ChevronDown
              className={`h-4 w-4 transition-transform ${logsExpanded ? 'rotate-180' : ''}`}
            />
          </span>
        </button>

        {logsExpanded && (
          <div className="flex flex-col gap-2.5 border-t border-black/[0.06] px-4 pb-4 pt-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="inline-flex rounded-[8px] bg-black/[0.05] p-0.5 text-[11px]">
                {(
                  [
                    { id: 'all', label: '全部' },
                    { id: 'ingress', label: '服务传入' },
                    { id: 'push', label: '设备推送' },
                    { id: 'system', label: '系统' },
                  ] as const
                ).map((tab) => (
                  <button
                    key={tab.id}
                    type="button"
                    onClick={() => setLogFilter(tab.id)}
                    className={`cursor-pointer rounded-[6px] px-2.5 py-0.5 font-medium transition ${
                      logFilter === tab.id
                        ? 'bg-white text-slate-900 shadow-xs'
                        : 'text-slate-600 hover:text-slate-900'
                    }`}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {logActionHint && (
                  <span className="text-[11px] font-medium text-emerald-700">{logActionHint}</span>
                )}
                <button
                  type="button"
                  disabled={visibleLogs.length === 0}
                  onClick={() => void handleCopyLogs()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] text-slate-600 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  <Copy className="h-3 w-3" />
                  复制
                </button>

                <button
                  type="button"
                  disabled={visibleLogs.length === 0}
                  onClick={() => void handleExportLogs()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] text-slate-600 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  <Download className="h-3 w-3" />
                  导出
                </button>

                <button
                  type="button"
                  disabled={allLogs.length === 0}
                  onClick={() => void handleClearLogs()}
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-1 text-[11px] text-slate-600 disabled:cursor-not-allowed disabled:opacity-45"
                >
                  <Trash2 className="h-3 w-3" />
                  清空
                </button>
              </div>
            </div>

            <div className="max-h-56 overflow-y-auto rounded-[10px] border border-black/[0.06] bg-white/60 p-2">
              {visibleLogs.length === 0 ? (
                <div className="py-6 text-center text-[11.5px] text-slate-400">
                  暂无状态日志，收到监控事件或向设备推送状态后将实时显示在此
                </div>
              ) : (
                <div className="flex flex-col divide-y divide-black/[0.04]">
                  {visibleLogs.map((entry) => {
                    const channelMeta =
                      entry.channel === 'push'
                        ? { label: '推送', cls: 'bg-[#ff5b1c]/12 text-[#d94a12]' }
                        : entry.channel === 'ingress'
                          ? { label: '传入', cls: 'bg-sky-500/12 text-sky-700' }
                          : { label: '系统', cls: 'bg-slate-200/80 text-slate-600' };

                    const summaryColor =
                      entry.level === 'error'
                        ? 'text-red-600'
                        : entry.level === 'warn'
                          ? 'text-amber-700'
                          : 'text-slate-800';

                    return (
                      <div
                        key={entry.id}
                        className="flex flex-col gap-0.5 px-1.5 py-1.5 text-[11.5px]"
                      >
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="font-mono-num text-[10.5px] text-slate-400">
                            {formatLogTime(entry.timestampMs)}
                          </span>
                          <span
                            className={`rounded px-1.5 py-0.2 text-[10px] font-medium ${channelMeta.cls}`}
                          >
                            {channelMeta.label}
                          </span>
                          {entry.agentId && (
                            <span className="rounded bg-slate-900/[0.06] px-1.5 py-0.2 font-mono-num text-[10px] font-medium text-slate-700">
                              {entry.agentId}
                            </span>
                          )}
                          <span className="font-mono-num text-[10.5px] text-slate-500">
                            {entry.eventType}
                          </span>
                          <span className={`font-medium ${summaryColor}`}>{entry.summary}</span>
                        </div>
                        {entry.dataPreview && (
                          <div
                            className="truncate pl-[74px] font-mono-num text-[10.5px] text-slate-500"
                            title={entry.dataPreview}
                          >
                            {entry.dataPreview}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        )}
      </section>

      {/* 播放列表资源选择弹窗（展示设备实机回读的图片/GIF 与内置表情目录） */}
      {pickerOpen &&
        selectedProfile &&
        createPortal(
          <div
            role="dialog"
            aria-modal="true"
            onClick={() => setPickerOpen(false)}
            className="fixed inset-0 z-50 flex items-center justify-center bg-black/35 p-4 backdrop-blur-[2px]"
          >
            <div
              onClick={(e) => e.stopPropagation()}
              className="flex max-h-[82vh] w-full max-w-[660px] flex-col overflow-hidden rounded-[16px] border border-black/10 bg-[#faf9f6] shadow-2xl"
            >
              {/* 弹窗顶栏 */}
              <div className="flex items-center justify-between gap-3 border-b border-black/[0.07] bg-white/80 px-5 py-3.5">
                <div className="flex items-center gap-2.5">
                  <ListVideo className="h-4.5 w-4.5 text-[#ff5b1c]" />
                  <div>
                    <div className="text-[14px] font-semibold text-slate-900">
                      选择要添加的播放内容
                    </div>
                    <div className="text-[11px] text-slate-500">
                      {selectedProfile.label} · {stateTabMeta.label}
                    </div>
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  <span className="rounded-full bg-black/[0.06] px-2.5 py-0.5 font-mono-num text-[11px] font-medium text-slate-700">
                    已选 {faceIds.length} / {AGENT_PLAYLIST_MAX}
                  </span>
                  <button
                    type="button"
                    onClick={() => setPickerOpen(false)}
                    className="cursor-pointer rounded-lg p-1.5 text-slate-500 hover:bg-black/[0.06] hover:text-slate-800"
                  >
                    <X className="h-4 w-4" />
                  </button>
                </div>
              </div>

              {/* 分类筛选栏 */}
              <div className="flex items-center justify-between gap-2 border-b border-black/[0.06] bg-white/60 px-5 py-2">
                <div className="inline-flex items-center gap-1 rounded-[9px] bg-black/[0.05] p-0.5 text-[11.5px]">
                  {(
                    [
                      ['all', `全部`],
                      ['media', `图片/GIF (${mediaSlotList.length})`],
                      ['face', `动态表情 (${builtinFaceItems.length})`],
                      ['icon', `动态图标 (${builtinIconItems.length})`],
                    ] as const
                  ).map(([tabId, label]) => (
                    <button
                      key={tabId}
                      type="button"
                      onClick={() => setPickerTab(tabId)}
                      className={`cursor-pointer rounded-[7px] px-2.5 py-1 font-medium transition ${
                        pickerTab === tabId
                          ? 'bg-white text-[#ff5b1c] shadow-xs'
                          : 'text-slate-600 hover:text-slate-900'
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                <span className="text-[11px] text-slate-400">
                  {summary.deviceConnected ? '点击卡片添加 · 右上角 ▶ 设备预览' : '点击卡片添加'}
                </span>
              </div>

              {/* 弹窗内容区 */}
              <div className="flex flex-col gap-5 overflow-y-auto p-5">
                {/* 1. 设备已保存的自定义图片 / GIF */}
                {(pickerTab === 'all' || pickerTab === 'media') && (
                <div className="flex flex-col gap-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                      <ImageIcon className="h-3.5 w-3.5 text-[#ff5b1c]" />
                      <span>设备已保存的图片 / GIF</span>
                      <span className="font-mono-num text-[11px] font-normal text-slate-500">
                        {summary.deviceConnected
                          ? `已存 ${mediaSlotList.length}/${hwFaces?.mediaMaxSlots ?? 32}`
                          : '未连接'}
                      </span>
                    </div>
                    {summary.deviceConnected && (
                      <button
                        type="button"
                        disabled={hwFacesLoading}
                        onClick={() => void handleRefreshHwFaces()}
                        className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] text-slate-600"
                      >
                        <RefreshCw
                          className={`h-3 w-3 ${hwFacesLoading ? 'animate-spin' : ''}`}
                        />
                        重新读取
                      </button>
                    )}
                  </div>

                  {!summary.deviceConnected ? (
                    <div className="rounded-[10px] border border-dashed border-black/10 bg-white/60 px-4 py-4 text-center text-[12px] text-slate-500">
                      连接设备后将自动读取已保存的图片与 GIF。
                    </div>
                  ) : hwFacesLoading && mediaSlotList.length === 0 ? (
                    <div className="rounded-[10px] border border-dashed border-black/10 bg-white/60 px-4 py-4 text-center text-[12px] text-slate-500">
                      正在读取设备图片与 GIF…
                    </div>
                  ) : mediaSlotList.length === 0 ? (
                    <div className="rounded-[10px] border border-dashed border-black/10 bg-white/60 px-4 py-4 text-center text-[12px] text-slate-500">
                      设备暂未上传自定义图片 / GIF（可前往 PeekBit Studio 上传后点击「重新读取」）。
                    </div>
                  ) : (
                    <div className="grid grid-cols-5 gap-2.5">
                      {mediaSlotList.map((slot) => {
                        const entry = mediaSlotMap.get(slot.slotIndex);
                        const disabled = faceIds.length >= AGENT_PLAYLIST_MAX;
                        return (
                          <div
                            key={slot.slotIndex}
                            role="button"
                            tabIndex={0}
                            onClick={() => {
                              if (!disabled) appendPlaylistItem(slot.wireId);
                            }}
                            onKeyDown={(e) => {
                              if (!disabled && (e.key === 'Enter' || e.key === ' ')) {
                                e.preventDefault();
                                appendPlaylistItem(slot.wireId);
                              }
                            }}
                            className={`group relative flex flex-col overflow-hidden rounded-[10px] border border-slate-800/80 bg-[#0b0c0f] transition ${
                              disabled
                                ? 'cursor-not-allowed opacity-50'
                                : 'cursor-pointer hover:border-[#ff5b1c] hover:ring-2 hover:ring-[#ff5b1c]/30'
                            }`}
                          >
                            <span className="absolute left-1.5 top-1.5 z-10 rounded bg-black/70 px-1 py-0.2 font-mono-num text-[9.5px] font-bold text-white/90">
                              #{String(slot.slotIndex + 1).padStart(2, '0')}
                            </span>

                            <button
                              type="button"
                              title="在实机上预览 8 秒"
                              onClick={(e) => {
                                e.stopPropagation();
                                void handlePreviewFace(slot.wireId);
                              }}
                              className={`absolute right-1.5 top-1.5 z-10 flex h-5 w-5 cursor-pointer items-center justify-center rounded-full bg-black/70 text-white transition hover:bg-[#ff5b1c] ${
                                previewPlayingId === (slot.wireId >>> 0)
                                  ? 'bg-[#ff5b1c]'
                                  : 'opacity-80 group-hover:opacity-100'
                              }`}
                            >
                              <Play className="h-2.5 w-2.5 fill-current" />
                            </button>

                            <div className="flex h-[74px] w-full items-center justify-center p-1.5">
                              {entry?.thumbUrl ? (
                                <img
                                  src={entry.thumbUrl}
                                  alt={`槽位 #${slot.slotIndex + 1}`}
                                  className="h-full w-full object-contain"
                                  style={{ imageRendering: 'pixelated' }}
                                />
                              ) : (
                                <ImageIcon className="h-5 w-5 text-slate-500" />
                              )}
                            </div>

                            <div className="flex items-center justify-between bg-black/60 px-2 py-1 text-[10px] text-slate-300">
                              <span className="font-mono-num">
                                {slot.isGif ? `${slot.frameCount}帧` : '静图'}
                              </span>
                              {slot.isGif && (
                                <span className="rounded bg-[#ff5b1c] px-1 text-[8.5px] font-bold text-white">
                                  GIF
                                </span>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
                )}

                {/* 2. 内置动态表情（0x01xxxxxx） */}
                {(pickerTab === 'all' || pickerTab === 'face') && (
                <div className="flex flex-col gap-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                      <Smile className="h-3.5 w-3.5 text-amber-500" />
                      <span>内置动态表情</span>
                      <span className="font-mono-num text-[11px] font-normal text-slate-500">
                        ×{builtinFaceItems.length}
                      </span>
                    </div>
                  </div>

                  <div className="grid grid-cols-5 gap-2.5">
                    {builtinFaceItems.map((face) => {
                      const zh = formatBuiltinFaceLabel(face.key);
                      const disabled = faceIds.length >= AGENT_PLAYLIST_MAX;
                      return (
                        <div
                          key={face.wireId}
                          role="button"
                          tabIndex={0}
                          onClick={() => {
                            if (!disabled) appendPlaylistItem(face.wireId);
                          }}
                          onKeyDown={(e) => {
                            if (!disabled && (e.key === 'Enter' || e.key === ' ')) {
                              e.preventDefault();
                              appendPlaylistItem(face.wireId);
                            }
                          }}
                          className={`group relative flex flex-col overflow-hidden rounded-[10px] border border-slate-800/80 bg-[#090b10] transition ${
                            disabled
                              ? 'cursor-not-allowed opacity-50'
                              : 'cursor-pointer hover:border-[#ff5b1c] hover:ring-2 hover:ring-[#ff5b1c]/30'
                          }`}
                        >
                          {summary.deviceConnected && (
                            <button
                              type="button"
                              title={`在实机上预览「${zh}」`}
                              onClick={(e) => {
                                e.stopPropagation();
                                void handlePreviewFace(face.wireId);
                              }}
                              className={`absolute right-1.5 top-1.5 z-10 flex h-5 w-5 cursor-pointer items-center justify-center rounded-full bg-black/70 text-white transition hover:bg-[#ff5b1c] ${
                                previewPlayingId === (face.wireId >>> 0)
                                  ? 'bg-[#ff5b1c]'
                                  : 'opacity-75 group-hover:opacity-100'
                              }`}
                            >
                              <Play className="h-2.5 w-2.5 fill-current" />
                            </button>
                          )}
                          <div className="flex h-[68px] w-full items-center justify-center">
                            <BuiltinFaceCanvas
                              kind="builtin-face"
                              faceKey={face.key}
                              width={104}
                              height={68}
                              className="rounded-none"
                            />
                          </div>
                          <div className="flex items-center justify-between bg-black/65 px-2 py-1 text-[10.5px] text-slate-200">
                            <span className="truncate font-semibold">{zh}</span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
                )}

                {/* 3. 内置动态图标（0x02xxxxxx） */}
                {(pickerTab === 'all' || pickerTab === 'icon') && builtinIconItems.length > 0 && (
                <div className="flex flex-col gap-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                      <Shapes className="h-3.5 w-3.5 text-sky-500" />
                      <span>内置动态图标</span>
                      <span className="font-mono-num text-[11px] font-normal text-slate-500">
                        ×{builtinIconItems.length}
                      </span>
                    </div>
                  </div>

                  <div className="grid grid-cols-5 gap-2.5">
                    {builtinIconItems.map((icon) => {
                      const zh = formatBuiltinFaceLabel(icon.key);
                      const disabled = faceIds.length >= AGENT_PLAYLIST_MAX;
                      return (
                        <div
                          key={icon.wireId}
                          role="button"
                          tabIndex={0}
                          onClick={() => {
                            if (!disabled) appendPlaylistItem(icon.wireId);
                          }}
                          onKeyDown={(e) => {
                            if (!disabled && (e.key === 'Enter' || e.key === ' ')) {
                              e.preventDefault();
                              appendPlaylistItem(icon.wireId);
                            }
                          }}
                          className={`group relative flex flex-col overflow-hidden rounded-[10px] border border-slate-800/80 bg-[#090b10] transition ${
                            disabled
                              ? 'cursor-not-allowed opacity-50'
                              : 'cursor-pointer hover:border-[#ff5b1c] hover:ring-2 hover:ring-[#ff5b1c]/30'
                          }`}
                        >
                          {summary.deviceConnected && (
                            <button
                              type="button"
                              title={`在实机上预览「${zh}」`}
                              onClick={(e) => {
                                e.stopPropagation();
                                void handlePreviewFace(icon.wireId);
                              }}
                              className={`absolute right-1.5 top-1.5 z-10 flex h-5 w-5 cursor-pointer items-center justify-center rounded-full bg-black/70 text-white transition hover:bg-[#ff5b1c] ${
                                previewPlayingId === (icon.wireId >>> 0)
                                  ? 'bg-[#ff5b1c]'
                                  : 'opacity-75 group-hover:opacity-100'
                              }`}
                            >
                              <Play className="h-2.5 w-2.5 fill-current" />
                            </button>
                          )}
                          <div className="flex h-[68px] w-full items-center justify-center">
                            <BuiltinFaceCanvas
                              kind="builtin-icon"
                              faceKey={icon.key}
                              width={104}
                              height={68}
                              className="rounded-none"
                            />
                          </div>
                          <div className="flex items-center justify-between bg-black/65 px-2 py-1 text-[10.5px] text-slate-200">
                            <span className="truncate font-semibold">{zh}</span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </div>
                )}

                {/* 3. 特殊模式：AUTO 与 随机 */}
                <div className="flex flex-col gap-2">
                  <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                    <Sparkles className="h-3.5 w-3.5 text-[#ff5b1c]" />
                    <span>特殊模式</span>
                  </div>
                  <div className="grid grid-cols-2 gap-2.5">
                    <button
                      type="button"
                      disabled={faceIds.length >= AGENT_PLAYLIST_MAX}
                      onClick={() => appendPlaylistItem(FACE_WIRE_AUTO)}
                      className="flex cursor-pointer items-center gap-3 rounded-[10px] border border-black/[0.08] bg-white px-3.5 py-2.5 text-left transition hover:border-[#ff5b1c] disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      <Sparkles className="h-4.5 w-4.5 shrink-0 text-[#ff5b1c]" />
                      <div>
                        <div className="text-[12.5px] font-semibold text-slate-800">AUTO</div>
                        <div className="text-[11px] text-slate-500">
                          由设备按当前状态自动匹配默认动画
                        </div>
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={faceIds.length >= AGENT_PLAYLIST_MAX}
                      onClick={() => appendPlaylistItem(FACE_WIRE_RANDOM)}
                      className="flex cursor-pointer items-center gap-3 rounded-[10px] border border-black/[0.08] bg-white px-3.5 py-2.5 text-left transition hover:border-[#ff5b1c] disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      <Shuffle className="h-4.5 w-4.5 shrink-0 text-sky-500" />
                      <div>
                        <div className="text-[12.5px] font-semibold text-slate-800">随机内置</div>
                        <div className="text-[11px] text-slate-500">
                          从设备内置表情池中随机挑选 1 个
                        </div>
                      </div>
                    </button>
                  </div>
                </div>
              </div>
            </div>
          </div>,
          document.body,
        )}
    </div>
  );
}
