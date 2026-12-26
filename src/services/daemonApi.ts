import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  AgentIngressSnapshot,
  AgentProfileConfig,
  AgentSourceMode,
  BuzzerStepConfig,
  DaemonConfig,
  DaemonRuntimeSummary,
  DaemonUpdateInfo,
  DaemonUpdateProgressEvent,
  DeviceFontCharsetInfo,
  ExternalReportOutcome,
  HardwareDisplaySettings,
  HardwareFaceResources,
  HardwareFontResources,
  OfflineTagsSettings,
  OnlineTagFormat,
  RegistryState,
  ReminderRuleConfig,
  ReminderRuntimeStatus,
  RuntimeManageProgressEvent,
  RuntimeUpdateInfo,
  SerialPortInfo,
  SystemFontItem,
  TagPreviewResult,
} from '../types/daemon';

const isTauri = (): boolean =>
  typeof window !== 'undefined' &&
  Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);

function makeDefaultProfile(
  mode: AgentSourceMode,
  label: string,
  dotColor: string,
  chipBgColor: string,
  chipFgColor: string,
): AgentProfileConfig {
  return {
    mode,
    sourceType: mode === 'plugin' ? 'external' : 'local',
    enabled: mode !== 'off',
    label,
    dotColor,
    dotFollowBarColor: true,
    chipBgColor,
    chipFgColor,
    states: {
      working: {
        enabled: true,
        behavior: 'active',
        faceIds: [0],
        barColor: '#38BDF8',
        maxDisplaySeconds: 0,
        staleTimeoutSeconds: 300,
      },
      waiting_confirmation: {
        enabled: true,
        behavior: 'attention',
        faceIds: [0],
        barColor: '#F5A524',
        maxDisplaySeconds: 0,
        staleTimeoutSeconds: 1800,
      },
      completed: {
        enabled: true,
        behavior: 'terminal',
        faceIds: [0],
        barColor: '#2FBF71',
        maxDisplaySeconds: 10,
        staleTimeoutSeconds: 0,
      },
      failed: {
        enabled: true,
        behavior: 'terminal_error',
        faceIds: [0],
        barColor: '#EF4444',
        maxDisplaySeconds: 15,
        staleTimeoutSeconds: 0,
      },
      interrupted: {
        enabled: true,
        behavior: 'terminal',
        faceIds: [0],
        barColor: '#A855F7',
        maxDisplaySeconds: 10,
        staleTimeoutSeconds: 0,
      },
    },
  };
}

let mockConfig: DaemonConfig = {
  schemaVersion: 1,
  device: {
    autoConnect: true,
    autoStart: false,
    autoTimeSync: true,
    playConnectBeep: true,
    firmwareProfile: 'auto',
    preferredUid: null,
  },
  agentRuntime: {
    enabled: true,
    runtimeDir: null,
    parallelSwitchMode: 'latest_active',
    parallelSwitchSeconds: 10,
    globalOverride: {
      enabled: false,
      dotColor: '#FF5B1C',
      chipBgColor: '#2A384C',
      chipFgColor: '#F8FAFC',
      states: {
        working: { faceIds: [1], barColor: '#38BDF8', maxDisplaySeconds: 0, staleTimeoutSeconds: 300 },
        waiting_confirmation: { faceIds: [2], barColor: '#F5A524', maxDisplaySeconds: 0, staleTimeoutSeconds: 1800 },
        completed: { faceIds: [3], barColor: '#2FBF71', maxDisplaySeconds: 10, staleTimeoutSeconds: 0 },
        failed: { faceIds: [4], barColor: '#EF4444', maxDisplaySeconds: 15, staleTimeoutSeconds: 0 },
        interrupted: { faceIds: [4], barColor: '#A855F7', maxDisplaySeconds: 10, staleTimeoutSeconds: 0 },
      },
    },
    agentOrder: ['codex', 'claude', 'cursor', 'opencode', 'deepseek', 'pi', 'antigravity'],
    agentProfiles: {
      codex: makeDefaultProfile('file', 'Codex', '#FF5B1C', '#2A1B14', '#FFD7C7'),
      claude: makeDefaultProfile('file', 'Claude', '#D97706', '#2B2114', '#FDE68A'),
      cursor: makeDefaultProfile('plugin', 'Cursor', '#3B82F6', '#162133', '#BFDBFE'),
      opencode: makeDefaultProfile('plugin', 'OpenCode', '#10B981', '#132923', '#A7F3D0'),
      deepseek: makeDefaultProfile('file', 'DeepSeek', '#6366F1', '#1B1D36', '#C7D2FE'),
      pi: makeDefaultProfile('off', 'Pi', '#EC4899', '#2E1726', '#FBCFE8'),
      antigravity: makeDefaultProfile('file', 'Antigravity', '#8B5CF6', '#22183A', '#EDE9FE'),
    },
    standbyFaceIds: [1],
  },
  hardwareMetrics: {
    provider: 'librehardwaremonitor-http',
    endpointUrl: 'http://127.0.0.1:8085/data.json',
    pollIntervalMs: 2000,
  },
  collectors: {
    onlineTagsEnabled: true,
    fastRefreshMs: 1000,
    onlineTags: [
      {
        id: 'tag-ip',
        kind: 'ip',
        enabled: true,
        bgColor: '#2B4C59',
        fgColor: '#E0F2FE',
        format: { mode: 'compact' },
      },
      {
        id: 'tag-net',
        kind: 'net',
        enabled: true,
        bgColor: '#FF6B2B',
        fgColor: '#FFFFFF',
        format: { mode: 'auto', primaryPrefix: '↓ ', secondaryPrefix: '↑ ', suffix: '' },
      },
      {
        id: 'tag-sys',
        kind: 'sys_load',
        enabled: true,
        bgColor: '#1890FF',
        fgColor: '#FFFFFF',
        format: { mode: 'rotate', rotateSec: 5 },
      },
    ],
    selectedTags: [1, 2, 3, 4],
    customAsciiTags: [],
    weatherCity: null,
    fansSource: null,
  },
  alerts: {
    enabled: true,
    quietStartHour: 22,
    quietEndHour: 8,
    eventPresets: {
      working: null,
      waiting_confirmation: 'alert',
      completed: 'done',
      failed: 'error',
      interrupted: null,
    },
    eventRepeats: {},
    reminders: [],
    customPresets: [],
  },
  bridge: {
    port: 17307,
    allowedOrigins: ['https://peekbit.aoangen.top', 'http://localhost:5173'],
  },
  registry: {
    primaryUrl: 'https://peekbit.aoangen.top/registry/v1',
    fallbackUrls: [],
    autoCheck: true,
  },
};

const mockSummary: DaemonRuntimeSummary = {
  daemonVersion: '0.1.0',
  deviceConnected: false,
  manualDisconnectLatched: false,
  deviceMode: null,
  detectedProfile: null,
  effectiveProfile: 'clock-agent',
  capabilities: {
    profileId: 'clock-agent',
    profileLabel: 'Clock + Agent 固件',
    supportsClockDisplay: true,
    supportsAgentStatus: true,
    supportsOnlineTags: true,
    supportsHwMonitorStream: false,
    supportsBuzzer: true,
  },
  boardName: 'PeekBit Bar 2.79"',
  boardResolution: '2.79 英寸 428x142',
  portName: null,
  uid: null,
  firmwareLabel: '等待设备连接',
  firmwareCompatibility: {
    status: 'disconnected',
    boardId: 'bar-279',
    detectedAppId: null,
    installedVersion: null,
    supportsOfflineDim: true,
    supportsBottomCanvas: false,
    supportsOfflineCanvasPersist: false,
    bottomCanvasMaxBytes: 0,
    missingRequired: [],
    missingRecommended: [],
    studioUpgradeUrl: 'https://peekbit.aoangen.top/?board=bar-279&intent=upgrade',
  },
  agentRuntimeConnected: false,
  agentRuntimeEpoch: null,
  activeAgentLabel: null,
  activeAgentState: null,
  activeAgentElapsedSec: 0,
  bridgeListening: true,
  bridgePort: 17307,
  pairedClientCount: 0,
};

export async function getDaemonConfig(): Promise<DaemonConfig> {
  if (!isTauri()) return structuredClone(mockConfig);
  return invoke<DaemonConfig>('get_daemon_config');
}

export async function saveDaemonConfig(config: DaemonConfig): Promise<DaemonConfig> {
  if (!isTauri()) {
    mockConfig = structuredClone(config);
    return structuredClone(mockConfig);
  }
  return invoke<DaemonConfig>('save_daemon_config', { config });
}

export async function getRuntimeSummary(): Promise<DaemonRuntimeSummary> {
  if (!isTauri()) return { ...mockSummary };
  return invoke<DaemonRuntimeSummary>('get_runtime_summary');
}

export async function listSerialPorts(): Promise<SerialPortInfo[]> {
  if (!isTauri()) return [];
  return invoke<SerialPortInfo[]>('list_serial_ports');
}

export async function connectSerialPort(portName: string): Promise<DaemonRuntimeSummary> {
  if (!isTauri()) return { ...mockSummary, deviceConnected: true, portName };
  return invoke<DaemonRuntimeSummary>('connect_serial_port', { portName });
}

export async function disconnectDevice(): Promise<DaemonRuntimeSummary> {
  if (!isTauri()) return { ...mockSummary, manualDisconnectLatched: true };
  return invoke<DaemonRuntimeSummary>('disconnect_device');
}

export async function syncDeviceTime(): Promise<void> {
  if (!isTauri()) return;
  await invoke('sync_device_time');
}

const defaultHwDisplay: HardwareDisplaySettings = {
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

export async function getHardwareDisplaySettings(
  refresh = false,
): Promise<HardwareDisplaySettings> {
  if (!isTauri()) return { ...defaultHwDisplay };
  return invoke<HardwareDisplaySettings>('get_hardware_display_settings', { refresh });
}

const defaultHwFaceResources: HardwareFaceResources = {
  connected: false,
  syncedFromDevice: false,
  mediaAvailable: false,
  mediaCrc32c: null,
  mediaSlotCount: 0,
  mediaMaxSlots: 32,
  mediaTotalFrames: 0,
  mediaBodyLength: 0,
  mediaBodyMax: 98048,
  mediaSlots: [],
  builtinFaces: [],
  lastError: null,
};

export async function getHardwareFaceResources(
  refresh = false,
): Promise<HardwareFaceResources> {
  if (!isTauri()) return { ...defaultHwFaceResources };
  return invoke<HardwareFaceResources>('get_hardware_face_resources', { refresh });
}

const defaultHwFontResources: HardwareFontResources = {
  connected: false,
  syncedFromDevice: false,
  slots: [
    { slot: 0, available: false, incompatible: false, crc32c: 0, sfntBytes: null },
    { slot: 1, available: false, incompatible: false, crc32c: 0, sfntBytes: null },
  ],
};

export async function getHardwareFontResources(
  refresh = false,
): Promise<HardwareFontResources> {
  if (!isTauri()) return { ...defaultHwFontResources };
  return invoke<HardwareFontResources>('get_hardware_font_resources', { refresh });
}

export async function previewHardwareFace(wireId: number, leaseMs = 8000): Promise<void> {
  if (!isTauri()) return;
  await invoke('preview_hardware_face', { wireId, leaseMs });
}

export async function playBuzzerSteps(
  repeat: number,
  steps: BuzzerStepConfig[],
): Promise<void> {
  if (!isTauri()) return;
  await invoke('play_buzzer_steps', { repeat, steps });
}

export async function stopBuzzerNow(): Promise<void> {
  if (!isTauri()) return;
  await invoke('stop_buzzer_now');
}

export async function playBuzzerPreset(
  soundId: string,
  repeat?: number,
): Promise<void> {
  if (!isTauri()) return;
  await invoke('play_buzzer_preset', { soundId, repeat: repeat ?? null });
}

export async function testReminderRule(rule: ReminderRuleConfig): Promise<void> {
  if (!isTauri()) return;
  await invoke('test_reminder_rule', { rule });
}

export async function resetReminderTimer(
  ruleId: string,
  intervalMinutes: number,
): Promise<void> {
  if (!isTauri()) return;
  await invoke('reset_reminder_timer', { ruleId, intervalMinutes });
}

export async function getReminderRuntimeStatuses(): Promise<
  Record<string, ReminderRuntimeStatus>
> {
  if (!isTauri()) return {};
  return invoke<Record<string, ReminderRuntimeStatus>>('get_reminder_runtime_statuses');
}

export async function previewHardwareBrightness(
  percent: number,
  enabled = true,
): Promise<void> {
  if (!isTauri()) return;
  await invoke('preview_hardware_brightness', { percent, enabled });
}

export async function applyHardwareDisplaySettings(
  patch: Omit<HardwareDisplaySettings, 'syncedFromDevice' | 'offlineDimSupported'>,
): Promise<HardwareDisplaySettings> {
  if (!isTauri()) return { ...patch, syncedFromDevice: true, offlineDimSupported: true };
  return invoke<HardwareDisplaySettings>('apply_hardware_display_settings', { patch });
}

export async function getOnlineTagPreviews(): Promise<Record<string, TagPreviewResult>> {
  if (!isTauri()) {
    return {
      'tag-date': { text: '12/02' },
      'tag-ip': { text: 'IP 192.168.1.24' },
      'tag-net': { text: 'D1.20MB/s U240KB/s' },
      'tag-sys': { text: 'CPU 24% RAM 61%' },
    };
  }
  return invoke<Record<string, TagPreviewResult>>('get_online_tag_previews');
}

export async function pushOnlineTagsNow(): Promise<Record<string, TagPreviewResult>> {
  if (!isTauri()) return getOnlineTagPreviews();
  return invoke<Record<string, TagPreviewResult>>('push_online_tags_now');
}

export async function testCustomTagScript(params: {
  tagId?: string;
  scriptCode: string;
  format?: OnlineTagFormat;
  intervalSec?: number;
}): Promise<TagPreviewResult> {
  if (!isTauri()) {
    const prefix = params.format?.primaryPrefix ?? '';
    const suffix = params.format?.suffix ?? '';
    return {
      text: `${prefix}12.34${suffix}`,
      statusText: '浏览器预览模式（请在桌面客户端中运行脚本）',
      statusTone: 'warn',
    };
  }
  return invoke<TagPreviewResult>('test_custom_tag_script', {
    tagId: params.tagId ?? null,
    scriptCode: params.scriptCode,
    format: params.format ?? null,
    intervalSec: params.intervalSec ?? 300,
  });
}

const defaultOfflineTags: OfflineTagsSettings = {
  syncedFromDevice: false,
  localTags: [
    { tagId: 1, enabled: true, customColor: false, bgColor: '#E73831', fgColor: '#FFFFFF' },
    { tagId: 2, enabled: true, customColor: false, bgColor: '#18AA5A', fgColor: '#FFFFFF' },
    { tagId: 3, enabled: true, customColor: false, bgColor: '#219AFF', fgColor: '#FFFFFF' },
  ],
  persistSlots: [
    { slotIndex: 0, tagId: 14, enabled: false, bgColor: '#425963', fgColor: '#FFFFFF', text: '' },
    { slotIndex: 1, tagId: 15, enabled: false, bgColor: '#425963', fgColor: '#FFFFFF', text: '' },
  ],
};

export async function getOfflineTagsSettings(refresh = false): Promise<OfflineTagsSettings> {
  if (!isTauri()) return structuredClone(defaultOfflineTags);
  return invoke<OfflineTagsSettings>('get_offline_tags_settings', { refresh });
}

export async function previewOfflineTagsNow(): Promise<void> {
  if (!isTauri()) return;
  await invoke('preview_offline_tags_now');
}

export async function saveOfflineTagsSettings(
  settings: OfflineTagsSettings,
): Promise<OfflineTagsSettings> {
  if (!isTauri()) return { ...settings, syncedFromDevice: true };
  return invoke<OfflineTagsSettings>('save_offline_tags_settings', { settings });
}

const mockIngressSnapshot: AgentIngressSnapshot = {
  status: 'not_installed',
  statusLabel: '未检测到服务',
  detail: '未检测到 Agent 监控服务，请确认服务已安装并启动',
  connectionFilePath: '%APPDATA%\\AgentStatusRuntime\\private\\connection.json',
  connectionFileExists: false,
  factCount: 0,
  agents: {},
  recentLogs: [],
};

export async function getAgentIngressStatus(): Promise<AgentIngressSnapshot> {
  if (!isTauri()) return structuredClone(mockIngressSnapshot);
  return invoke<AgentIngressSnapshot>('get_agent_ingress_status');
}

export async function simulateExternalAgentReport(params: {
  agentId: string;
  stateKey: string;
  sessionId?: string;
  title?: string;
}): Promise<ExternalReportOutcome> {
  if (!isTauri()) {
    return {
      accepted: true,
      agent: params.agentId,
      sessionId: params.sessionId ?? 'ui-test',
      state: params.stateKey,
      stateLabel: params.title ?? params.stateKey,
      behavior: 'active',
      activeSessions: 1,
    };
  }
  return invoke<ExternalReportOutcome>('simulate_external_agent_report', {
    agentId: params.agentId,
    stateKey: params.stateKey,
    sessionId: params.sessionId ?? null,
    title: params.title ?? null,
  });
}

export async function clearExternalAgentSession(
  agentId: string,
  sessionId?: string,
): Promise<number> {
  if (!isTauri()) return 1;
  return invoke<number>('clear_external_agent_session', {
    agentId,
    sessionId: sessionId ?? null,
  });
}

export async function reconnectAgentRuntime(): Promise<AgentIngressSnapshot> {
  if (!isTauri()) return structuredClone(mockIngressSnapshot);
  return invoke<AgentIngressSnapshot>('reconnect_agent_runtime');
}

export async function clearAgentStatusLogs(): Promise<void> {
  if (!isTauri()) {
    mockIngressSnapshot.recentLogs = [];
    return;
  }
  await invoke('clear_agent_status_logs');
}

export async function exportAgentStatusLogs(content: string): Promise<string> {
  if (!isTauri()) {
    const blob = new Blob([content], { type: 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `peekbit-agent-logs-${Date.now()}.log`;
    a.click();
    URL.revokeObjectURL(url);
    return a.download;
  }
  return invoke<string>('export_agent_status_logs', { content });
}

export async function stopAgentRuntime(): Promise<AgentIngressSnapshot> {
  if (!isTauri()) return structuredClone(mockIngressSnapshot);
  return invoke<AgentIngressSnapshot>('stop_agent_runtime');
}

export async function restartAgentRuntime(): Promise<AgentIngressSnapshot> {
  if (!isTauri()) return structuredClone(mockIngressSnapshot);
  return invoke<AgentIngressSnapshot>('restart_agent_runtime');
}

export async function openAgentRuntimeDir(): Promise<void> {
  if (!isTauri()) return;
  await invoke('open_agent_runtime_dir');
}

const MOCK_REGISTRY_STATE: RegistryState = {
  manifest: {
    schemaVersion: 1,
    version: '2026.12.04-mock',
    updatedAt: '2026-12-04T00:00:00Z',
    agents: [
      {
        id: 'codex',
        label: 'Codex',
        dotColor: '#FF5B1C',
        chipBgColor: '#2A1B14',
        chipFgColor: '#FFD7C7',
        supportsFileMonitor: true,
        description: 'OpenAI Codex CLI / Desktop 本地会话监听',
      },
      {
        id: 'claude',
        label: 'Claude',
        dotColor: '#D97706',
        chipBgColor: '#2B2114',
        chipFgColor: '#FDE68A',
        supportsFileMonitor: true,
        description: 'Anthropic Claude Code 本地会话监听',
      },
      {
        id: 'cline',
        label: 'Cline',
        dotColor: '#0EA5E9',
        chipBgColor: '#132533',
        chipFgColor: '#BAE6FD',
        supportsFileMonitor: false,
        description: 'VS Code Cline 插件上报来源',
      },
      {
        id: 'windsurf',
        label: 'Windsurf',
        dotColor: '#14B8A6',
        chipBgColor: '#112928',
        chipFgColor: '#99F6E4',
        supportsFileMonitor: false,
        description: 'Windsurf Cascade 插件上报来源',
      },
    ],
    tagScripts: [
      {
        id: 'usd-cny-rate',
        name: '美元兑人民币汇率',
        description: '通过公开免密汇率接口获取实时 USD/CNY 汇率',
        version: '1.0.0',
        intervalSec: 1800,
        bgColor: '#0F766E',
        fgColor: '#FFFFFF',
        scriptCode: 'function main() { return "USD 7.25"; }',
      },
    ],
    updates: null,
  },
  status: 'builtin',
};

export async function getRegistryState(): Promise<RegistryState> {
  if (!isTauri()) return structuredClone(MOCK_REGISTRY_STATE);
  return invoke<RegistryState>('get_registry_state');
}

export async function syncRegistry(force = false): Promise<RegistryState> {
  if (!isTauri()) {
    return {
      ...structuredClone(MOCK_REGISTRY_STATE),
      status: 'synced',
      sourceUrl: 'https://peekbit.aoangen.top/registry/v1/manifest.json',
      syncedAtMs: Date.now(),
    };
  }
  return invoke<RegistryState>('sync_registry', { force });
}

export async function openStudioUrl(): Promise<void> {
  if (!isTauri()) {
    window.open('https://peekbit.aoangen.top', '_blank', 'noopener,noreferrer');
    return;
  }
  await invoke('open_studio_url');
}

export async function openConnectRepoUrl(): Promise<void> {
  if (!isTauri()) {
    window.open('https://github.com/aoang-git/peekbit-connect', '_blank', 'noopener,noreferrer');
    return;
  }
  await invoke('open_connect_repo_url');
}

export async function openStudioUpgradeUrl(): Promise<void> {
  if (!isTauri()) {
    window.open(
      'https://peekbit.aoangen.top/?board=bar-279&intent=upgrade',
      '_blank',
      'noopener,noreferrer',
    );
    return;
  }
  await invoke('open_studio_upgrade_url');
}

const MOCK_FONT_CHARSET: DeviceFontCharsetInfo = {
  syncedFromDevice: true,
  supportsUtf8AndCustomAgent: true,
  labelFont: {
    fontId: 0,
    fontHeight: 20,
    hasFullAscii: true,
    extraChars:
      '°℃℉↑↓←→·±×÷—…¥€★一二三四五六七八九十廿卅初正冬腊闰年月日周农历晴阴多云雨雪雾雷风霾霜温湿大小中微阵负载内存显功耗频网速上传下载离线在粉丝关注赞藏星万亿步轮次任务待命确认完成失败中断空闲东西南北高低今明时分秒度',
    totalGlyphs: 205,
  },
  statusFont: {
    fontId: 1,
    fontHeight: 32,
    hasFullAscii: true,
    extraChars:
      '工作中需要确认已完成任务中断执行失败工具关闭网络异常未知状态等待指令激活通信思考分析编写调试测构建生运行暂停取消超时就绪空闲命审批警告休息',
    totalGlyphs: 154,
  },
};

export interface PreviewAgentStatusRequest {
  stateKey: string;
  behavior?: string;
  title: string;
  sourceLabel: string;
  sourceChipText: string;
  parallelChipText: string | null;
  dotColor: string;
  chipBgColor?: string;
  chipFgColor?: string;
  barColor: string;
  textTopColor?: string;
  textBottomColor?: string;
  faceIds: number[];
  leaseMs?: number;
}

export async function previewAgentStatus(payload: PreviewAgentStatusRequest): Promise<void> {
  if (!isTauri()) return;
  await invoke('preview_agent_status', { payload });
}

export async function getDeviceFontCharset(refresh = false): Promise<DeviceFontCharsetInfo> {
  if (!isTauri()) return structuredClone(MOCK_FONT_CHARSET);
  return invoke<DeviceFontCharsetInfo>('get_device_font_charset', { refresh });
}

export async function windowMinimize(): Promise<void> {
  if (!isTauri()) return;
  await invoke('window_minimize');
}

export async function windowToggleMaximize(): Promise<void> {
  if (!isTauri()) return;
  await invoke('window_toggle_maximize');
}

export async function windowCloseDestroy(): Promise<void> {
  if (!isTauri()) return;
  await invoke('window_close_destroy');
}

export async function checkDaemonUpdate(): Promise<DaemonUpdateInfo> {
  if (!isTauri()) {
    return {
      currentVersion: '0.1.0',
      latestVersion: '0.1.0',
      hasUpdate: false,
      notes: null,
      pubDate: null,
      checkedAtMs: Date.now(),
    };
  }
  return invoke<DaemonUpdateInfo>('check_daemon_update');
}

export async function installDaemonUpdate(): Promise<void> {
  if (!isTauri()) return;
  await invoke('install_daemon_update');
}

export async function downloadDaemonUpdate(): Promise<string> {
  if (!isTauri()) return '0.1.0';
  return invoke<string>('download_daemon_update');
}

export async function applyDownloadedDaemonUpdate(): Promise<void> {
  if (!isTauri()) return;
  await invoke('apply_downloaded_daemon_update');
}

export async function onDaemonUpdateProgress(
  cb: (ev: DaemonUpdateProgressEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<DaemonUpdateProgressEvent>('daemon-update-progress', (event) => cb(event.payload));
}

export async function onTrayCheckUpdate(cb: () => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen('tray-check-update', () => cb());
}

export async function checkRuntimeUpdate(): Promise<RuntimeUpdateInfo> {
  if (!isTauri()) {
    return {
      installed: false,
      installedExePath: null,
      currentVersion: null,
      latestVersion: '0.3.0',
      hasUpdate: false,
      canInstallFromCloud: true,
      downloadUrl: 'https://peekbit.aoangen.top/updates/runtime/releases/v0.3.0/agent-status-setup.exe',
      sha256: null,
      notes: 'Agent_Status_Runtime v0.3.0',
      pubDate: null,
      checkedAtMs: Date.now(),
    };
  }
  return invoke<RuntimeUpdateInfo>('check_runtime_update');
}

export async function installOrUpdateRuntime(): Promise<string> {
  if (!isTauri()) return '模拟环境：已完成安装';
  return invoke<string>('install_or_update_runtime');
}

export async function uninstallRuntime(): Promise<string> {
  if (!isTauri()) return '模拟环境：已卸载服务';
  return invoke<string>('uninstall_runtime');
}

export async function onRuntimeManageProgress(
  cb: (ev: RuntimeManageProgressEvent) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<RuntimeManageProgressEvent>('runtime-manage-progress', (event) => cb(event.payload));
}

export async function exportDaemonConfigJson(): Promise<string> {
  if (!isTauri()) {
    return JSON.stringify(mockConfig, null, 2);
  }
  return invoke<string>('export_daemon_config_json');
}

export async function exportDaemonConfigToFile(): Promise<string | null> {
  if (!isTauri()) {
    const json = JSON.stringify(mockConfig, null, 2);
    const blob = new Blob([json], { type: 'application/json;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'peekbit-daemon-config.json';
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    return 'peekbit-daemon-config.json';
  }
  return invoke<string | null>('export_daemon_config_to_file');
}

export async function importDaemonConfigJson(jsonText: string): Promise<DaemonConfig> {
  if (!isTauri()) {
    const parsed = JSON.parse(jsonText) as DaemonConfig;
    mockConfig = structuredClone(parsed);
    return structuredClone(mockConfig);
  }
  return invoke<DaemonConfig>('import_daemon_config_json', { jsonText });
}

export async function resetDaemonConfig(): Promise<DaemonConfig> {
  if (!isTauri()) {
    return structuredClone(mockConfig);
  }
  return invoke<DaemonConfig>('reset_daemon_config');
}

export async function listSystemFonts(): Promise<SystemFontItem[]> {
  if (!isTauri()) {
    return [
      { family: 'ZCOOL KuaiLe', label: 'ZCOOL KuaiLe（内置趣味中文）', builtin: true },
      { family: 'Quantico', label: 'Quantico（内置硬核英文/数字）', builtin: true },
      { family: '', label: '系统默认字体（自动回退）', builtin: true },
    ];
  }
  return invoke<SystemFontItem[]>('list_system_fonts');
}

export async function previewHomeCanvasImage(
  chips: Array<{ text: string; bgColor: string; fgColor: string }>,
): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string>('preview_home_canvas_image', { chips });
}

export async function previewAgentCanvasImage(input: {
  title: string;
  titleTopColor: string;
  titleBottomColor: string;
  barColor: string;
  cardModeEnabled?: boolean;
  chips: Array<{
    iconKind: number;
    bgColor: string;
    fgColor: string;
    accentColor: string;
    text: string;
  }>;
}): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string>('preview_agent_canvas_image', { input });
}
