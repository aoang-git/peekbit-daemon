export type FirmwareProfileSelection = 'auto' | 'clock-agent' | 'hw-monitor';

export interface FirmwareCapabilities {
  profileId: 'clock-agent' | 'hw-monitor' | string;
  profileLabel: string;
  supportsClockDisplay: boolean;
  supportsAgentStatus: boolean;
  supportsOnlineTags: boolean;
  supportsHwMonitorStream: boolean;
  supportsBuzzer: boolean;
}

export type OnlineTagKind =
  | 'date'
  | 'week'
  | 'lunar'
  | 'ip'
  | 'net'
  | 'sys_load'
  | 'weather'
  | 'bilibili'
  | 'github'
  | 'custom';

export interface OnlineTagFormat {
  mode?:
    | 'both'
    | 'cpu'
    | 'ram'
    | 'rotate'
    | 'down'
    | 'up'
    | 'auto'
    | 'full'
    | 'compact'
    | 'temp_cond'
    | 'temp_only'
    | 'k'
    | 'w'
    | 'raw'
    | 'static'
    | 'script';
  rotateSec?: number;
  showPercent?: boolean;
  showPrefix?: boolean;
  primaryPrefix?: string;
  secondaryPrefix?: string;
  suffix?: string;
  netBasis?: 'byte' | 'bit';
  netScale?: 'auto' | 'k' | 'm' | 'g';
  unitK?: string;
  unitM?: string;
  unitG?: string;
}

export interface TagPreviewResult {
  text: string;
  statusText?: string;
  statusTone?: 'ok' | 'warn' | 'error';
}

export interface OnlineTagItem {
  id: string;
  kind: OnlineTagKind;
  name?: string;
  enabled: boolean;
  bgColor: string;
  fgColor: string;
  param?: string;
  format?: OnlineTagFormat;
  scriptCode?: string;
  scriptIntervalSec?: number;
}

export interface OfflineLocalTagView {
  tagId: number; // 1=日期, 2=星期, 3=农历
  enabled: boolean;
  customColor: boolean;
  bgColor: string;
  fgColor: string;
}

export interface OfflinePersistSlotView {
  slotIndex: number; // 0 -> 14, 1 -> 15
  tagId: number;
  enabled: boolean;
  bgColor: string;
  fgColor: string;
  text: string;
}

export interface OfflineTagsSettings {
  syncedFromDevice: boolean;
  localTags: OfflineLocalTagView[];
  persistSlots: OfflinePersistSlotView[];
}

export type AgentSourceMode = 'off' | 'file' | 'plugin' | 'hybrid';

export type AgentSourceType = 'local' | 'external';

export type AgentStateBehavior = 'active' | 'attention' | 'terminal' | 'terminal_error';

export type AgentVisualStateKey =
  | 'working'
  | 'waiting_confirmation'
  | 'completed'
  | 'failed'
  | 'interrupted';

export interface AgentStateOverride {
  enabled?: boolean;
  behavior?: AgentStateBehavior;
  faceIds?: number[];
  barColor?: string;
  textTopColor?: string;
  textBottomColor?: string;
  maxDisplaySeconds?: number;
  staleTimeoutSeconds?: number;
  customTitle?: string;
  soundId?: string | null;
  soundRepeat?: number;
}

export interface AgentProfileConfig {
  mode: AgentSourceMode;
  sourceType?: AgentSourceType;
  enabled?: boolean;
  label: string;
  dotColor: string;
  dotFollowBarColor?: boolean;
  chipBgColor?: string;
  chipFgColor?: string;
  timerChipBgColor?: string;
  timerChipFgColor?: string;
  parallelChipBgColor?: string;
  parallelChipFgColor?: string;
  states?: Record<string, AgentStateOverride>;
}

export interface AgentGlobalOverrideConfig {
  enabled: boolean;
  dotColor: string;
  dotFollowBarColor?: boolean;
  chipBgColor?: string;
  chipFgColor?: string;
  timerChipBgColor?: string;
  timerChipFgColor?: string;
  parallelChipBgColor?: string;
  parallelChipFgColor?: string;
  states?: Partial<Record<AgentVisualStateKey, AgentStateOverride>>;
}

/** 严格对齐 peekbit-spec/schemas/daemon-config.schema.json */
export interface BuzzerStepConfig {
  startHz: number;
  endHz: number;
  dutyPermille: number;
  durationMs: number;
}

export interface CustomBuzzerPreset {
  id: string;
  name: string;
  repeat: number;
  steps: BuzzerStepConfig[];
}

export type ReminderKind =
  | 'timer_once'
  | 'timer_interval'
  | 'schedule_daily'
  | 'schedule_once'
  | 'hourly';

export interface ReminderRuleConfig {
  id: string;
  name: string;
  enabled: boolean;
  kind: ReminderKind;
  intervalMinutes: number;
  hour: number;
  minute: number;
  onceDate?: string | null;
  hourlyStartHour: number;
  hourlyEndHour: number;
  soundId?: string | null;
  soundRepeat: number;
  faceIds: number[];
  displaySeconds: number;
  tagText?: string | null;
  tagBgColor?: string | null;
  tagFgColor?: string | null;
}

export interface ReminderRuntimeStatus {
  remainingSeconds: number | null;
  nextFireMs: number | null;
}

export interface RegistryConfig {
  primaryUrl: string;
  fallbackUrls: string[];
  autoCheck: boolean;
}

export interface RegistryAgentItem {
  id: string;
  label: string;
  dotColor: string;
  chipBgColor?: string;
  chipFgColor?: string;
  supportsFileMonitor: boolean;
  description: string;
  docsUrl?: string;
}

export interface RegistryTagScriptItem {
  id: string;
  name: string;
  description: string;
  version: string;
  intervalSec: number;
  bgColor: string;
  fgColor: string;
  scriptCode: string;
  minDaemonVersion?: string;
}

export interface RegistryUpdatesInfo {
  daemonVersion?: string;
  daemonUrl?: string;
  runtimeVersion?: string;
  runtimeUrl?: string;
  notes?: string;
}

export interface RegistryManifest {
  schemaVersion: number;
  version: string;
  updatedAt: string;
  agents: RegistryAgentItem[];
  tagScripts: RegistryTagScriptItem[];
  updates?: RegistryUpdatesInfo | null;
}

export interface RegistryState {
  manifest: RegistryManifest;
  status: 'builtin' | 'cached' | 'synced' | 'error' | string;
  sourceUrl?: string;
  syncedAtMs?: number;
  etag?: string;
  lastError?: string;
}

export interface RuntimeCapabilityItem {
  agent: string;
  source: string;
  surfaces: string[];
  facts: string[];
  limitations: string[];
}

export interface BottomCanvasFontsConfig {
  cjkFontFamily: string;
  asciiFontFamily: string;
  agentTitleCjkFontFamily?: string;
  agentTitleAsciiFontFamily?: string;
}

export interface SystemFontItem {
  family: string;
  label: string;
  builtin: boolean;
}

export interface DaemonConfig {
  schemaVersion: 1;
  device: {
    autoConnect: boolean;
    autoStart: boolean;
    autoTimeSync: boolean;
    playConnectBeep: boolean;
    firmwareProfile: FirmwareProfileSelection;
    preferredUid: string | null;
  };
  agentRuntime: {
    enabled: boolean;
    runtimeDir: string | null;
    parallelSwitchMode: 'carousel' | 'latest_active';
    parallelSwitchSeconds: number;
    showActionSteps?: boolean;
    actionStepsPrefix?: string;
    actionStepsSuffix?: string;
    showParallelCount?: boolean;
    showParallelWhenSingle?: boolean;
    parallelCountPrefix?: string;
    parallelCountSuffix?: string;
    globalOverride?: AgentGlobalOverrideConfig;
    agentOrder?: string[];
    agentProfiles: Record<string, AgentProfileConfig>;
    standbyFaceIds?: number[];
    stateRules?: Record<
      string,
      {
        faceIds?: number[];
        maxDisplaySeconds?: number;
      }
    >;
  };
  hardwareMetrics: {
    provider: 'none' | 'librehardwaremonitor-http' | 'aida64-shm' | 'custom-json-http';
    endpointUrl: string | null;
    pollIntervalMs: number;
    fieldMapping?: Record<string, string>;
  };
  collectors: {
    onlineTagsEnabled: boolean;
    fastRefreshMs: number;
    onlineTags: OnlineTagItem[];
    selectedTags?: number[];
    customAsciiTags?: string[];
    weatherCity?: string | null;
    fansSource?: string | null;
  };
  alerts: {
    enabled: boolean;
    quietStartHour: number;
    quietEndHour: number;
    eventPresets?: Record<string, string | null>;
    eventRepeats?: Record<string, number>;
    reminders: ReminderRuleConfig[];
    customPresets: CustomBuzzerPreset[];
  };
  bridge: {
    port: 17307;
    allowedOrigins: string[];
  };
  registry?: RegistryConfig;
  bottomCanvasFonts?: BottomCanvasFontsConfig;
  developerOptions?: boolean;
}

export interface HardwareDisplaySettings {
  syncedFromDevice: boolean;
  defaultBrightness: number;
  nightBrightness: number;
  nightStartHour: number;
  nightEndHour: number;
  nightDimEnabled: boolean;
  offlineDimSupported: boolean;
  offlineDimEnabled: boolean;
  offlineDimBrightness: number;
  offlineDimDelaySec: number;
  skin: number;
  animation: number;
  orientation: number; // 0 = 0°, 1 = 180°
  minuteFaceEnabled: boolean;
  startupBeep: boolean;
}

export interface HardwareFontSlotView {
  slot: number;
  available: boolean;
  incompatible: boolean;
  crc32c: number;
  sfntBytes: number[] | null;
}

export interface HardwareFontResources {
  connected: boolean;
  syncedFromDevice: boolean;
  slots: HardwareFontSlotView[];
}

export interface HardwareMediaSlotView {
  slotIndex: number;
  wireId: number;
  frameCount: number;
  fps: number;
  isGif: boolean;
  encodedBytes: number;
  paletteRgb565: number[];
  frames4bppB64: string[];
}

export interface HardwareFaceCatalogItemView {
  wireId: number;
  slotHandle: number;
  caps: number;
  key: string;
  kind: 'builtin-face' | 'builtin-icon' | string;
}

export interface HardwareFaceResources {
  connected: boolean;
  syncedFromDevice: boolean;
  mediaAvailable: boolean;
  mediaCrc32c: number | null;
  mediaSlotCount: number;
  mediaMaxSlots: number;
  mediaTotalFrames: number;
  mediaBodyLength: number;
  mediaBodyMax: number;
  mediaSlots: HardwareMediaSlotView[];
  builtinFaces: HardwareFaceCatalogItemView[];
  lastError: string | null;
}

export interface SerialPortInfo {
  portName: string;
  vid: number | null;
  pid: number | null;
  product: string | null;
  serialNumber: string | null;
  isPeekbit: boolean;
  modeHint: 'app' | 'boot' | 'other' | string;
}

export interface DiscoveredAgentState {
  key: string;
  label?: string;
  behavior: AgentStateBehavior | string;
  barColor?: string;
  maxDisplaySeconds?: number;
  staleTimeoutSeconds?: number;
  origin: 'register' | 'report' | string;
  lastSeenAtMs: number;
}

export interface AgentLiveStatus {
  agentId: string;
  liveState:
    | 'working'
    | 'waiting_confirmation'
    | 'completed'
    | 'failed'
    | 'interrupted'
    | 'idle'
    | 'unknown'
    | string;
  health: 'healthy' | 'degraded' | 'unavailable' | 'unknown' | string;
  healthDetail?: string;
  activeSessions: number;
  lastFactKind?: string;
  lastUpdatedAtMs?: number;
  sourceOrigin?: 'local' | 'external' | string;
  suggestedLabel?: string;
  discoveredStates?: Record<string, DiscoveredAgentState>;
}

export interface ExternalReportOutcome {
  accepted: boolean;
  agent: string;
  sessionId: string;
  state: string;
  requestedState?: string;
  fallbackUsed?: boolean;
  stateLabel?: string;
  behavior?: string;
  activeSessions: number;
  reason?: string;
  allowedStates?: string[];
  hint?: string;
}

export type AgentIngressStatusCode =
  | 'disabled'
  | 'not_installed'
  | 'service_offline'
  | 'connecting'
  | 'connected'
  | 'auth_error'
  | 'schema_mismatch'
  | 'config_error'
  | 'error'
  | string;

export interface AgentStatusLogEntry {
  id: number;
  timestampMs: number;
  channel: 'ingress' | 'push' | 'system' | string;
  level: 'info' | 'warn' | 'error' | string;
  agentId?: string;
  eventType: string;
  summary: string;
  dataPreview?: string;
}

export interface AgentIngressSnapshot {
  status: AgentIngressStatusCode;
  statusLabel: string;
  detail?: string;
  connectionFilePath: string;
  connectionFileExists: boolean;
  endpointUrl?: string;
  runtimePid?: number;
  runtimeExePath?: string;
  runtimeVersion?: string;
  epoch?: string;
  lastEventAtMs?: number;
  factCount: number;
  agents: Record<string, AgentLiveStatus>;
  capabilities?: RuntimeCapabilityItem[];
  recentLogs: AgentStatusLogEntry[];
}

export interface WorkspaceSessionItem {
  turnId: number;
  agentId: string;
  label: string;
  state: string;
  stateLabel: string;
  active: boolean;
  actionSteps: number;
  elapsedSec: number;
  paletteSeed: number;
}

export interface DeviceFontCharsetEntry {
  fontId: number;
  fontHeight: number;
  hasFullAscii: boolean;
  extraChars: string;
  totalGlyphs: number;
}

export interface DeviceFontCharsetInfo {
  syncedFromDevice: boolean;
  supportsUtf8AndCustomAgent: boolean;
  labelFont: DeviceFontCharsetEntry | null;
  statusFont: DeviceFontCharsetEntry | null;
}

export interface MissingFeatureItem {
  code: string;
  label: string;
}

export interface FirmwareCompatibilityReport {
  status: 'disconnected' | 'bootloader' | 'ok' | 'partial' | 'incompatible' | string;
  boardId: string;
  detectedAppId: string | null;
  installedVersion: string | null;
  supportsOfflineDim: boolean;
  supportsBottomCanvas: boolean;
  supportsOfflineCanvasPersist: boolean;
  bottomCanvasMaxBytes: number;
  missingRequired: MissingFeatureItem[];
  missingRecommended: MissingFeatureItem[];
  studioUpgradeUrl: string;
}

export interface DaemonRuntimeSummary {
  daemonVersion: string;
  deviceConnected: boolean;
  manualDisconnectLatched: boolean;
  yieldedToStudio?: boolean;
  deviceMode: string | null;
  detectedProfile: string | null;
  effectiveProfile: string;
  capabilities: FirmwareCapabilities;
  boardName: string;
  boardResolution: string;
  portName: string | null;
  uid: string | null;
  firmwareLabel: string | null;
  firmwareCompatibility?: FirmwareCompatibilityReport;
  agentRuntimeConnected: boolean;
  agentRuntimeEpoch: string | null;
  activeAgentLabel: string | null;
  activeAgentState: string | null;
  activeAgentElapsedSec: number;
  workspaceSessions?: WorkspaceSessionItem[];
  bridgeListening: boolean;
  bridgePort: number;
  pairedClientCount: number;
}

export interface DaemonUpdateInfo {
  currentVersion: string;
  latestVersion?: string | null;
  hasUpdate: boolean;
  notes?: string | null;
  pubDate?: string | null;
  checkedAtMs: number;
}

export interface DaemonUpdateProgressEvent {
  stage: 'checking' | 'downloading' | 'installing' | 'restarting' | 'done' | 'error' | string;
  downloadedBytes: number;
  totalBytes?: number | null;
  percent?: number | null;
  message: string;
}

export interface RuntimeUpdateInfo {
  installed: boolean;
  installedExePath?: string | null;
  currentVersion?: string | null;
  latestVersion?: string | null;
  hasUpdate: boolean;
  canInstallFromCloud: boolean;
  downloadUrl?: string | null;
  sha256?: string | null;
  notes?: string | null;
  pubDate?: string | null;
  checkedAtMs: number;
}

export interface RuntimeManageProgressEvent {
  action: 'install' | 'update' | 'uninstall' | string;
  stage:
    | 'checking'
    | 'downloading'
    | 'verifying'
    | 'installing'
    | 'uninstalling'
    | 'reconnecting'
    | 'done'
    | 'error'
    | string;
  downloadedBytes: number;
  totalBytes?: number | null;
  percent?: number | null;
  message: string;
}
