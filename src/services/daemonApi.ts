import { invoke } from '@tauri-apps/api/core';
import type { DaemonConfig, DaemonRuntimeSummary } from '../types/daemon';

const isTauri = (): boolean =>
  typeof window !== 'undefined' &&
  Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);

let mockConfig: DaemonConfig = {
  schemaVersion: 1,
  device: {
    autoConnect: true,
    autoStart: true,
    autoTimeSync: true,
    preferredUid: null,
  },
  agentRuntime: {
    enabled: true,
    runtimeDir: null,
    enabledAgents: ['codex', 'claude', 'cursor', 'opencode', 'deepseek'],
    standbyFaceIds: [1],
    stateRules: {
      completed: { maxDisplaySeconds: 10 },
      failed: { maxDisplaySeconds: 15 },
      interrupted: { maxDisplaySeconds: 10 },
    },
  },
  hardwareMetrics: {
    provider: 'librehardwaremonitor-http',
    endpointUrl: 'http://127.0.0.1:8085/data.json',
    pollIntervalMs: 2000,
  },
  collectors: {
    selectedTags: [1, 2, 3, 4],
    customAsciiTags: ['KEEP SHIPPING'],
    weatherCity: '上海',
    fansSource: null,
  },
  alerts: {
    enabled: true,
    quietStartHour: 22,
    quietEndHour: 8,
    eventPresets: {
      waiting_confirmation: 'double_beep',
      completed: 'triad_up',
      failed: 'low_warn',
    },
  },
  bridge: {
    port: 17307,
    allowedOrigins: ['https://peekbit.aoangen.top', 'http://localhost:5173'],
  },
};

const mockSummary: DaemonRuntimeSummary = {
  daemonVersion: '0.1.0',
  deviceConnected: false,
  boardName: 'PeekBit Bar 2.79"',
  boardResolution: '2.79 英寸 428x142',
  portName: null,
  uid: null,
  firmwareLabel: '等待设备连接',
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

export async function openStudioUrl(): Promise<void> {
  if (!isTauri()) {
    window.open('https://peekbit.aoangen.top', '_blank', 'noopener,noreferrer');
    return;
  }
  await invoke('open_studio_url');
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
