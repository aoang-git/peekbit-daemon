import { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Clock,
  Copy,
  Download,
  FolderOpen,
  Plus,
  Power,
  RefreshCw,
  RotateCcw,
  ScrollText,
  Square,
  Trash2,
  X,
} from 'lucide-react';
import { ToggleSwitch } from '../components/ToggleSwitch';
import {
  clearAgentStatusLogs,
  exportAgentStatusLogs,
  getAgentIngressStatus,
  openAgentRuntimeDir,
  reconnectAgentRuntime,
  restartAgentRuntime,
  stopAgentRuntime,
} from '../services/daemonApi';
import type {
  AgentIngressSnapshot,
  AgentLiveStatus,
  AgentProfileConfig,
  AgentSourceMode,
  AgentStateOverride,
  AgentStatusLogEntry,
  AgentVisualStateKey,
  DaemonConfig,
  DaemonRuntimeSummary,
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
  defaultTimeoutSec: number;
}> = [
  {
    key: 'working',
    label: '工作中',
    screenText: 'WORKING',
    defaultBar: '#38BDF8',
    defaultSec: 0,
    defaultTimeoutSec: 300,
  },
  {
    key: 'waiting_confirmation',
    label: '等待确认',
    screenText: 'WAIT CONFIRM',
    defaultBar: '#F5A524',
    defaultSec: 0,
    defaultTimeoutSec: 1800,
  },
  {
    key: 'completed',
    label: '已完成',
    screenText: 'COMPLETED',
    defaultBar: '#2FBF71',
    defaultSec: 10,
    defaultTimeoutSec: 0,
  },
  {
    key: 'failed',
    label: '失败',
    screenText: 'FAILED',
    defaultBar: '#EF4444',
    defaultSec: 15,
    defaultTimeoutSec: 0,
  },
  {
    key: 'interrupted',
    label: '中断',
    screenText: 'INTERRUPTED',
    defaultBar: '#A855F7',
    defaultSec: 10,
    defaultTimeoutSec: 0,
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
  const [activeColorPopover, setActiveColorPopover] = useState<
    'status_text' | 'status_bar' | 'source_chip' | null
  >(null);
  const previewContainerRef = useRef<HTMLDivElement | null>(null);
  const [addingCustom, setAddingCustom] = useState(false);
  const [newAgentId, setNewAgentId] = useState('');
  const [newAgentLabel, setNewAgentLabel] = useState('');
  const [slotDraft, setSlotDraft] = useState<number>(1);

  // Agent_Status_Runtime 实时连接与配置入口状态
  const [ingress, setIngress] = useState<AgentIngressSnapshot | null>(null);
  const [serviceConfigOpen, setServiceConfigOpen] = useState(false);
  const [runtimeDirDraft, setRuntimeDirDraft] = useState<string>(
    () => config.agentRuntime.runtimeDir ?? '',
  );
  const [reconnecting, setReconnecting] = useState(false);
  const [serviceBusy, setServiceBusy] = useState<'stop' | 'restart' | null>(null);
  const [logFilter, setLogFilter] = useState<'all' | 'ingress' | 'push' | 'system'>('all');
  const [logActionHint, setLogActionHint] = useState<string | null>(null);
  const [serviceActionMsg, setServiceActionMsg] = useState<{
    text: string;
    isError?: boolean;
  } | null>(null);

  useEffect(() => {
    setRuntimeDirDraft(config.agentRuntime.runtimeDir ?? '');
  }, [config.agentRuntime.runtimeDir]);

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
        flashServiceMsg('已连接到 Agent_Status_Runtime');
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
      flashServiceMsg('已停止 Agent_Status_Runtime 后台服务');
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
          ? '已重启并重新连接到 Agent_Status_Runtime'
          : '已触发服务重启，正在等待重新握手…',
      );
    } catch (e) {
      flashServiceMsg(`重启服务失败: ${String(e)}`, true);
    } finally {
      setServiceBusy(null);
    }
  };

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
              working: {
                faceIds: [1],
                barColor: '#38BDF8',
                maxDisplaySeconds: 0,
                staleTimeoutSeconds: 300,
              },
              waiting_confirmation: {
                faceIds: [2],
                barColor: '#F5A524',
                maxDisplaySeconds: 0,
                staleTimeoutSeconds: 1800,
              },
              completed: {
                faceIds: [3],
                barColor: '#2FBF71',
                maxDisplaySeconds: 10,
                staleTimeoutSeconds: 0,
              },
              failed: {
                faceIds: [4],
                barColor: '#EF4444',
                maxDisplaySeconds: 15,
                staleTimeoutSeconds: 0,
              },
              interrupted: {
                faceIds: [4],
                barColor: '#A855F7',
                maxDisplaySeconds: 10,
                staleTimeoutSeconds: 0,
              },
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
          title: '未检测到 Agent_Status_Runtime 服务',
          steps: [
            '确认本机已安装并启动 Agent_Status_Runtime v0.3（服务启动后会自动生成 connection.json）。',
            '检查默认发现路径 %APPDATA%\\AgentStatusRuntime\\private\\connection.json 是否存在。',
            '若你将 Runtime 安装在自定义目录，请在下方填写自定义路径并点击「保存路径」，然后点击「重新检测」。',
          ],
        };
      case 'service_offline':
        return {
          title: '发现连接文件但服务未运行',
          steps: [
            'connection.json 存在，但本地端口无响应（可能是旧进程已退出留下的残留文件）。',
            '请重新启动 Agent_Status_Runtime 后台服务，确保进程正常运行。',
            '服务启动完成后，点击上方「重新检测 / 重连」即可恢复连接。',
          ],
        };
      case 'auth_error':
        return {
          title: '服务鉴权失败（Token 已失效）',
          steps: [
            'Agent_Status_Runtime 重启后会轮换访问令牌并覆写 connection.json。',
            '请先点击「重新检测 / 重连」重新加载最新令牌；如仍失败，请重启 Agent_Status_Runtime。',
          ],
        };
      case 'schema_mismatch':
        return {
          title: '协议版本不兼容',
          steps: [
            'PeekBit Daemon 仅支持 Agent_Status_Runtime v0.3（schema == 3）。',
            '请将 Agent_Status_Runtime 升级或切换至 v0.3 版本后重新连接。',
          ],
        };
      case 'config_error':
      case 'error':
        return {
          title: '服务连接异常',
          steps: [
            '请检查 connection.json 是否为有效 JSON 且仅指向本机回环地址（127.0.0.1 或 [::1]）。',
            '可点击「打开配置目录」核对文件内容，或重启 Agent_Status_Runtime 重新生成发现文件。',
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
    if (!config.agentRuntime.enabled) {
      return { text: '联动已关闭', dot: 'bg-slate-300' };
    }
    if (profile.mode === 'off') {
      return { text: '已关闭', dot: 'bg-slate-300' };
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

    const live: AgentLiveStatus | undefined = ingress?.agents?.[agentId.toLowerCase()];
    if (!live) {
      if (profile.mode === 'plugin') {
        return { text: '已连接 · 等待插件上报', dot: 'bg-slate-400' };
      }
      return { text: '已连接 · 等待活动', dot: 'bg-[#2fbf71]' };
    }

    const sessionSuffix = live.activeSessions > 0 ? ` · ${live.activeSessions} 会话` : '';
    const tooltip = [
      live.healthDetail ? `健康说明: ${live.healthDetail}` : null,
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

  const stateTabMeta = STATE_TABS.find((t) => t.key === activeStateKey) ?? STATE_TABS[0];
  const currentStateRule: AgentStateOverride = selectedProfile?.states?.[activeStateKey] ?? {};
  const barColor = currentStateRule.barColor ?? stateTabMeta.defaultBar;
  const textTopColor = currentStateRule.textTopColor ?? '#FFFFFF';
  const textBottomColor = currentStateRule.textBottomColor ?? '#86D2FF';
  const faceIds = currentStateRule.faceIds ?? [];
  const maxSec = currentStateRule.maxDisplaySeconds ?? stateTabMeta.defaultSec;
  const staleTimeoutSec =
    currentStateRule.staleTimeoutSeconds ?? stateTabMeta.defaultTimeoutSec;
  const supportsLocal = effectiveSelectedId
    ? LOCAL_FILE_MONITOR_SUPPORTED.has(effectiveSelectedId)
    : false;
  const isCustomSelected = effectiveSelectedId
    ? !BUILTIN_ORDER.includes(effectiveSelectedId)
    : false;

  return (
    <div className="flex flex-col gap-3.5">
      {/* 1. 全局设置卡片：Agent_Status_Runtime 连接状态 + 配置诊断抽屉 + 多 Agent 并行切换 */}
      <section className="mica-card flex flex-col rounded-[14px]">
        {/* 顶部 Runtime 连接状态行 */}
        <div className="flex items-center justify-between gap-3 px-4 py-3">
          <div className="min-w-0">
            <div className="flex items-center gap-2 text-[13.5px] font-semibold text-slate-900">
              <span className={`h-2.5 w-2.5 shrink-0 rounded-full ${headerDotClass}`} />
              <span className="truncate">
                Agent_Status_Runtime {effectiveStatusLabel}
              </span>
            </div>
            <p className="mt-0.5 truncate font-mono-num text-[11px] text-slate-500">
              {isConnected && ingress?.endpointUrl
                ? `${ingress.endpointUrl}${ingress.epoch ? ` · Epoch ${ingress.epoch}` : ''}${ingress.runtimeVersion ? ` · v${ingress.runtimeVersion}` : ''} · 已收 ${ingress.factCount} 条事件`
                : ingress?.connectionFilePath ?? '%APPDATA%\\AgentStatusRuntime\\private\\connection.json'}
            </p>
          </div>

          <div className="flex shrink-0 items-center gap-2.5">
            <button
              type="button"
              title="Agent_Status_Runtime 服务配置与修复指引"
              aria-label="打开 Agent_Status_Runtime 配置与修复指引"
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
          <div className="flex flex-col gap-3 border-t border-black/[0.06] px-4 py-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <VerticalSlidersIcon className="h-4 w-4 text-[#ff5b1c]" />
                <span className="text-[13px] font-semibold text-slate-900">
                  Agent_Status_Runtime 服务配置与诊断
                </span>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  disabled={reconnecting || serviceBusy !== null}
                  onClick={() => void handleReconnect()}
                  className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700 disabled:opacity-50"
                >
                  <RefreshCw className={`h-3.5 w-3.5 ${reconnecting ? 'animate-spin' : ''}`} />
                  {reconnecting ? '检测中…' : '重新检测'}
                </button>
                <button
                  type="button"
                  disabled={serviceBusy !== null}
                  onClick={() => void handleRestartRuntime()}
                  className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-[#d94a12] disabled:opacity-50"
                >
                  <Power className={`h-3.5 w-3.5 ${serviceBusy === 'restart' ? 'animate-pulse' : ''}`} />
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
                    className="mica-btn-danger flex cursor-pointer items-center gap-1 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium disabled:opacity-50"
                  >
                    <Square className="h-3 w-3 fill-current" />
                    {serviceBusy === 'stop' ? '停止中…' : '停止服务'}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => void handleOpenRuntimeDir()}
                  className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2.5 py-1 text-[11.5px] font-medium text-slate-700"
                >
                  <FolderOpen className="h-3.5 w-3.5" />
                  打开目录
                </button>
                <button
                  type="button"
                  aria-label="关闭配置面板"
                  onClick={() => setServiceConfigOpen(false)}
                  className="cursor-pointer rounded-[7px] p-1 text-slate-400 hover:bg-black/5 hover:text-slate-700"
                >
                  <X className="h-4 w-4" />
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

            {/* 诊断摘要 */}
            <div className="grid grid-cols-2 gap-2 rounded-[10px] border border-black/[0.05] bg-white/55 p-3 text-[11.5px]">
              <div className="flex items-center justify-between gap-2">
                <span className="text-slate-500">当前状态</span>
                <span className="font-medium text-slate-800">{effectiveStatusLabel}</span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-slate-500">发现文件</span>
                <span className="font-medium text-slate-800">
                  {ingress?.connectionFileExists ? '已找到' : '未找到'}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-slate-500">本地端点</span>
                <span className="truncate font-mono-num text-slate-700">
                  {ingress?.endpointUrl ?? '—'}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-slate-500">运行元数据</span>
                <span className="truncate font-mono-num text-slate-700">
                  {ingress?.runtimePid ? `PID ${ingress.runtimePid}` : 'PID —'}
                  {ingress?.epoch ? ` · Epoch ${ingress.epoch}` : ''}
                </span>
              </div>
              {ingress?.runtimeExePath && (
                <div className="col-span-2 flex items-center justify-between gap-3 border-t border-black/[0.04] pt-1.5">
                  <span className="shrink-0 text-slate-500">服务程序路径</span>
                  <span
                    className="truncate font-mono-num text-[11px] text-slate-600"
                    title={ingress.runtimeExePath}
                  >
                    {ingress.runtimeExePath}
                  </span>
                </div>
              )}
            </div>

            {/* 连接正常提示 或 异常修复指引 */}
            {isConnected ? (
              <div className="flex items-center gap-2.5 rounded-[10px] border border-emerald-200/80 bg-emerald-50/75 px-3.5 py-2.5 text-[12px] text-emerald-800">
                <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-600" />
                <span>
                  服务连接正常，已接入 <span className="font-mono-num">/v3/events</span> 实时事件流，下方各 Agent 卡片将同步显示真实监测状态。
                </span>
              </div>
            ) : repairGuide ? (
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
            ) : null}

            {/* 自定义发现目录覆盖 */}
            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-black/[0.05] pt-2.5">
              <div className="flex min-w-0 flex-1 flex-col gap-1">
                <label className="text-[11.5px] font-medium text-slate-600">
                  自定义 Runtime 发现目录（留空则使用默认 %APPDATA%\AgentStatusRuntime）
                </label>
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
                    className="cursor-pointer rounded-[8px] bg-[#ff5b1c] px-3 py-1.5 text-[11.5px] font-medium text-white hover:bg-[#e54f15]"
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
                      className="mica-btn cursor-pointer rounded-[8px] px-2.5 py-1.5 text-[11.5px] text-slate-600"
                    >
                      恢复默认
                    </button>
                  )}
                </div>
              </div>
            </div>
          </div>
        )}

        {/* 多 Agent 并行全局切换策略行（合并在同一全局卡片内） */}
        <div
          className={`flex flex-wrap items-center justify-between gap-2.5 border-t border-black/[0.05] px-4 py-2.5 transition-opacity ${
            !config.agentRuntime.enabled ? 'opacity-60' : ''
          }`}
        >
          <div className="flex flex-wrap items-center gap-2.5">
            <span className="text-[12.5px] font-semibold text-slate-800">多 Agent 并行切换</span>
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

          <div
            className="flex items-center gap-1.5"
            title={
              (config.agentRuntime.parallelSwitchMode ?? 'latest_active') === 'latest_active'
                ? '当前显示 Agent 有新动作即刷新保护期，保护期内不会被其他同级 Agent 抢屏'
                : '多个同级活跃 Agent 的固定轮播切换间隔'
            }
          >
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
          const status = getStatusInfo(agentId, profile);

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
                <span
                  className="flex items-center gap-1.5 truncate"
                  title={status.title}
                >
                  <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${status.dot}`} />
                  <span className="truncate">{status.text}</span>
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

          {/* 实机底部状态+来源+计时一栏仿真预览（点击组件弹出浮窗调色） */}
          <div ref={previewContainerRef} className="relative">
            <div className="flex items-center justify-between gap-4 rounded-[12px] border border-slate-800/90 bg-[#080c12] px-5 py-3 text-white shadow-inner">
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
                      className="block bg-clip-text text-[18px] leading-tight font-bold tracking-[0.06em] text-transparent"
                      style={{
                        backgroundImage: `linear-gradient(180deg, ${textTopColor}, ${textBottomColor})`,
                      }}
                    >
                      {stateTabMeta.label}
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

                {/* 中右：来源胶囊 + 计时胶囊（还原实机底部双胶囊） */}
                <div className="flex items-center gap-2.5">
                  <button
                    type="button"
                    title="点击调整圆点与来源胶囊配色"
                    onClick={() =>
                      setActiveColorPopover((cur) =>
                        cur === 'source_chip' ? null : 'source_chip',
                      )
                    }
                    className={`inline-flex cursor-pointer items-center gap-2 rounded-full px-3.5 py-1.5 font-mono-num text-[13px] font-bold tracking-wide transition ${
                      activeColorPopover === 'source_chip'
                        ? 'ring-2 ring-[#ff5b1c]'
                        : 'hover:ring-2 hover:ring-white/35'
                    }`}
                    style={{
                      backgroundColor: selectedProfile.chipBgColor ?? '#2a384c',
                      color: selectedProfile.chipFgColor ?? '#F8FAFC',
                    }}
                  >
                    <span
                      className="h-2.5 w-2.5 shrink-0 rounded-full"
                      style={{ backgroundColor: selectedProfile.dotColor }}
                    />
                    <span>{selectedProfile.label}</span>
                  </button>

                  <span className="inline-flex items-center gap-1.5 rounded-full bg-[#2a384c] px-3 py-1.5 font-mono-num text-[12.5px] font-bold text-[#e2ecf8]">
                    <Clock className="h-3.5 w-3.5 text-[#c8dcf2]" />
                    20 s
                  </span>
                </div>
              </div>

              <div className="flex flex-col items-end gap-0.5 text-right">
                <span className="text-[10.5px] text-slate-400">点击左侧元素调色</span>
                <span className="font-mono-num text-[11px] text-slate-500">
                  表情：{faceIds.length > 0 ? faceIds.map((n) => `#${n}`).join(' → ') : '默认'}
                </span>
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
                    <label className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2 py-1">
                      <input
                        type="color"
                        value={textTopColor}
                        onChange={(e) =>
                          updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                            ...r,
                            textTopColor: e.target.value.toUpperCase(),
                            textBottomColor: r.textBottomColor ?? textBottomColor,
                          }))
                        }
                        className="h-5 w-5 cursor-pointer border-0 bg-transparent p-0"
                      />
                      <span className="font-mono-num text-[11px] text-slate-700">
                        {textTopColor}
                      </span>
                    </label>
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">底部颜色</span>
                    <label className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2 py-1">
                      <input
                        type="color"
                        value={textBottomColor}
                        onChange={(e) =>
                          updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                            ...r,
                            textTopColor: r.textTopColor ?? textTopColor,
                            textBottomColor: e.target.value.toUpperCase(),
                          }))
                        }
                        className="h-5 w-5 cursor-pointer border-0 bg-transparent p-0"
                      />
                      <span className="font-mono-num text-[11px] text-slate-700">
                        {textBottomColor}
                      </span>
                    </label>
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
                  <label className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[8px] px-2 py-1">
                    <input
                      type="color"
                      value={barColor}
                      onChange={(e) =>
                        updateStateRule(effectiveSelectedId, activeStateKey, (r) => ({
                          ...r,
                          barColor: e.target.value.toUpperCase(),
                        }))
                      }
                      className="h-5 w-5 cursor-pointer border-0 bg-transparent p-0"
                    />
                    <span className="font-mono-num text-[11px] text-slate-700">{barColor}</span>
                  </label>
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
              <div className="absolute left-32 top-full z-30 mt-2 w-80 rounded-[12px] border border-black/10 bg-white/96 p-3.5 shadow-xl backdrop-blur-md">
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
                <div className="grid grid-cols-3 gap-2">
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">圆点色</span>
                    <label className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-1.5 py-1">
                      <input
                        type="color"
                        value={selectedProfile.dotColor}
                        onChange={(e) =>
                          updateProfile(effectiveSelectedId, (p) => ({
                            ...p,
                            dotColor: e.target.value.toUpperCase(),
                          }))
                        }
                        className="h-4 w-4 cursor-pointer border-0 bg-transparent p-0"
                      />
                      <span className="truncate font-mono-num text-[10.5px] text-slate-700">
                        {selectedProfile.dotColor}
                      </span>
                    </label>
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊底色</span>
                    <label className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-1.5 py-1">
                      <input
                        type="color"
                        value={selectedProfile.chipBgColor ?? '#2A384C'}
                        onChange={(e) =>
                          updateProfile(effectiveSelectedId, (p) => ({
                            ...p,
                            chipBgColor: e.target.value.toUpperCase(),
                          }))
                        }
                        className="h-4 w-4 cursor-pointer border-0 bg-transparent p-0"
                      />
                      <span className="truncate font-mono-num text-[10.5px] text-slate-700">
                        {selectedProfile.chipBgColor ?? '#2A384C'}
                      </span>
                    </label>
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-[11px] text-slate-500">胶囊字色</span>
                    <label className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-1.5 py-1">
                      <input
                        type="color"
                        value={selectedProfile.chipFgColor ?? '#F8FAFC'}
                        onChange={(e) =>
                          updateProfile(effectiveSelectedId, (p) => ({
                            ...p,
                            chipFgColor: e.target.value.toUpperCase(),
                          }))
                        }
                        className="h-4 w-4 cursor-pointer border-0 bg-transparent p-0"
                      />
                      <span className="truncate font-mono-num text-[10.5px] text-slate-700">
                        {selectedProfile.chipFgColor ?? '#F8FAFC'}
                      </span>
                    </label>
                  </div>
                </div>
              </div>
            )}
          </div>

          {/* 来源显示名（配色已整合至上方预览区点击弹出） */}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <label className="text-[12px] font-medium text-slate-600">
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
                className="mica-btn w-48 rounded-[8px] px-2.5 py-1 font-mono-num text-[12.5px] text-slate-900 outline-none"
              />
            </div>
            <span className="text-[11px] text-slate-400">
              点击上方黑色预览中的状态文字、状态条或来源胶囊即可弹出调色
            </span>
          </div>

          {/* 按状态独立配置子卡 */}
          <div className="rounded-[10px] border border-black/[0.06] bg-white/60 p-3">
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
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

              <div className="flex flex-wrap items-center gap-3">
                <div className="flex items-center gap-1.5" title="从进入该状态起算，最长显示 N 秒（0 不限）">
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
                  <span className="text-[11px] text-slate-500">秒</span>
                </div>

                <div className="flex items-center gap-1.5" title="从最后一次收到事件起算，无新事件持续 M 秒后超时退出（0 不判断超时）">
                  <span className="text-[12px] font-medium text-slate-700">超时时长</span>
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
                    className="mica-btn w-16 rounded-[7px] px-2 py-1 text-center font-mono-num text-[12px] outline-none"
                  />
                  <span className="text-[11px] text-slate-500">秒（0 不限）</span>
                </div>
              </div>
            </div>

            <div className="flex flex-col gap-3">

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

      {/* 4. 底部状态日志（记录监控服务传入数据与后续实际设备推送） */}
      <section className="mica-card flex flex-col gap-2.5 rounded-[14px] p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <ScrollText className="h-4 w-4 text-slate-600" />
            <span className="text-[13px] font-semibold text-slate-900">状态日志</span>
            <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[10.5px] text-slate-600">
              {visibleLogs.length}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {logActionHint && (
              <span className="text-[11px] font-medium text-emerald-700">{logActionHint}</span>
            )}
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
                  className={`cursor-pointer rounded-[6px] px-2 py-0.5 font-medium transition ${
                    logFilter === tab.id
                      ? 'bg-white text-slate-900 shadow-xs'
                      : 'text-slate-600 hover:text-slate-900'
                  }`}
                >
                  {tab.label}
                </button>
              ))}
            </div>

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
              暂无状态日志 · 监控服务传入事件与后续实际设备推送记录将实时显示在此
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
                      <div className="truncate pl-[74px] font-mono-num text-[10.5px] text-slate-500" title={entry.dataPreview}>
                        {entry.dataPreview}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
