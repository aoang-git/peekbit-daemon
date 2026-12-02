import type { BuzzerStepConfig, CustomBuzzerPreset } from '../types/daemon';

export interface BuiltinBuzzerPreset {
  id: string;
  name: string;
  repeat: number;
  steps: BuzzerStepConfig[];
}

/** 与 peekbit-studio BUZZER_PRESETS 完全一致的 6 组内置预置音效 */
export const BUILTIN_BUZZER_PRESETS: readonly BuiltinBuzzerPreset[] = [
  {
    id: 'boot',
    name: '开机提示音',
    repeat: 1,
    steps: [
      { startHz: 880, endHz: 880, dutyPermille: 300, durationMs: 70 },
      { startHz: 0, endHz: 0, dutyPermille: 0, durationMs: 25 },
      { startHz: 1320, endHz: 1320, dutyPermille: 320, durationMs: 95 },
    ],
  },
  {
    id: 'done',
    name: '任务完成',
    repeat: 1,
    steps: [
      { startHz: 1046, endHz: 1046, dutyPermille: 280, durationMs: 75 },
      { startHz: 1318, endHz: 1318, dutyPermille: 300, durationMs: 75 },
      { startHz: 1568, endHz: 1568, dutyPermille: 320, durationMs: 140 },
    ],
  },
  {
    id: 'alert',
    name: '告警双响',
    repeat: 2,
    steps: [
      { startHz: 2200, endHz: 1600, dutyPermille: 420, durationMs: 110 },
      { startHz: 0, endHz: 0, dutyPermille: 0, durationMs: 70 },
    ],
  },
  {
    id: 'bubble',
    name: '气泡上升',
    repeat: 1,
    steps: [{ startHz: 420, endHz: 1280, dutyPermille: 320, durationMs: 120 }],
  },
  {
    id: 'coin',
    name: '像素金币',
    repeat: 1,
    steps: [
      { startHz: 988, endHz: 988, dutyPermille: 300, durationMs: 75 },
      { startHz: 1319, endHz: 1319, dutyPermille: 320, durationMs: 220 },
    ],
  },
  {
    id: 'error',
    name: '错误低音',
    repeat: 1,
    steps: [
      { startHz: 440, endHz: 260, dutyPermille: 360, durationMs: 180 },
      { startHz: 0, endHz: 0, dutyPermille: 0, durationMs: 40 },
      { startHz: 260, endHz: 180, dutyPermille: 360, durationMs: 220 },
    ],
  },
];

export function normalizeLegacySoundId(id?: string | null): string {
  if (!id) return '';
  switch (id) {
    case 'double_beep':
      return 'alert';
    case 'triad_up':
      return 'done';
    case 'low_warn':
      return 'error';
    case 'none':
      return '';
    default:
      return id;
  }
}

export function resolveSoundForBrowser(
  soundId: string | null | undefined,
  customPresets: CustomBuzzerPreset[],
  repeatOverride?: number,
): { repeat: number; steps: BuzzerStepConfig[] } | null {
  const norm = normalizeLegacySoundId(soundId);
  if (!norm) return null;
  const custom = customPresets.find((p) => p.id === norm);
  if (custom) {
    return {
      repeat: Math.max(1, Math.min(5, repeatOverride ?? custom.repeat)),
      steps: custom.steps,
    };
  }
  const builtin = BUILTIN_BUZZER_PRESETS.find((p) => p.id === norm);
  if (builtin) {
    return {
      repeat: Math.max(1, Math.min(5, repeatOverride ?? builtin.repeat)),
      steps: builtin.steps,
    };
  }
  return null;
}

let sharedAudioCtx: AudioContext | null = null;

export function stopBrowserBuzzer() {
  if (sharedAudioCtx) {
    void sharedAudioCtx.close().catch(() => {});
    sharedAudioCtx = null;
  }
}

export function previewBuzzerInBrowser(repeat: number, steps: BuzzerStepConfig[]): boolean {
  stopBrowserBuzzer();
  if (steps.length === 0) return false;
  const AudioCtx =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtx) return false;
  const ctx = new AudioCtx();
  sharedAudioCtx = ctx;

  let cursor = ctx.currentTime + 0.02;
  const reps = Math.max(1, Math.min(5, Math.round(repeat)));
  for (let r = 0; r < reps; r++) {
    for (const step of steps) {
      const durSec = Math.max(0.005, step.durationMs / 1000);
      if (step.startHz >= 20 && step.dutyPermille > 0) {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = 'square';
        const startFreq = Math.max(20, Math.min(20000, step.startHz));
        const endFreq = Math.max(20, Math.min(20000, step.endHz || step.startHz));
        osc.frequency.setValueAtTime(startFreq, cursor);
        if (endFreq !== startFreq) {
          osc.frequency.linearRampToValueAtTime(endFreq, cursor + durSec);
        }
        const vol = Math.min(0.16, (step.dutyPermille / 500) * 0.12);
        gain.gain.setValueAtTime(vol, cursor);
        gain.gain.setValueAtTime(0.0001, cursor + durSec);
        osc.connect(gain);
        gain.connect(ctx.destination);
        osc.start(cursor);
        osc.stop(cursor + durSec + 0.005);
      }
      cursor += durSec;
    }
  }
  return true;
}
