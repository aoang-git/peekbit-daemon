/**
 * 1:1 复刻 PY32F403 固件（nv3007_face_verify）内置动态表情与动态图标渲染引擎
 *
 * 算法来源：
 * - app_face_directory.c / app_face_catalog.h：60 个内置状态（37 表情 + 23 图标）的动作配方与表情参数
 * - app_face_motion.c：缓动曲线、关键帧轨道、SWAY/NOD/JUMP/SHAKE/SLUMP/SPIN 表演器与状态修饰
 * - app_face_raster.c：125×91 视口、42px 球体、18 顶点 3D 球面眼睛投影与球缘地平线裁剪
 * - app_face_effects.c：12 个核心动态图标 + 11 个 SpinKit 动态图标（点与四边形笔划）
 *
 * 性能设计：
 * - 全局唯一共享 24 FPS 时钟（Shared Ticker），页面隐藏或无订阅者时自动停帧；
 * - 配合组件侧 IntersectionObserver，仅驱动当前可视区内的卡片。
 */

type TickListener = (timeSec: number) => void;

const TARGET_FPS = 24;
const FRAME_INTERVAL_MS = 1000 / TARGET_FPS;

const listeners = new Set<TickListener>();
let rafId: number | null = null;
let lastFrameMs = 0;
let startMs = 0;
let visibilityBound = false;

function handleVisibilityChange() {
  if (typeof document === 'undefined') return;
  if (document.hidden) {
    stopLoop();
  } else if (listeners.size > 0 && rafId === null) {
    lastFrameMs = 0;
    rafId = requestAnimationFrame(loop);
  }
}

function stopLoop() {
  if (rafId !== null) {
    cancelAnimationFrame(rafId);
    rafId = null;
  }
}

function loop(nowMs: number) {
  if (listeners.size === 0 || (typeof document !== 'undefined' && document.hidden)) {
    stopLoop();
    return;
  }
  if (startMs === 0) startMs = nowMs;
  if (nowMs - lastFrameMs >= FRAME_INTERVAL_MS) {
    lastFrameMs = nowMs;
    const t = (nowMs - startMs) / 1000;
    listeners.forEach((fn) => fn(t));
  }
  rafId = requestAnimationFrame(loop);
}

export function subscribeFaceTicker(fn: TickListener): () => void {
  if (!visibilityBound && typeof document !== 'undefined') {
    document.addEventListener('visibilitychange', handleVisibilityChange);
    visibilityBound = true;
  }
  listeners.add(fn);
  if (rafId === null && (typeof document === 'undefined' || !document.hidden)) {
    lastFrameMs = 0;
    rafId = requestAnimationFrame(loop);
  }
  return () => {
    listeners.delete(fn);
    if (listeners.size === 0) {
      stopLoop();
    }
  };
}

// ============================================================================
// 1. 固件常量、通道与缓动表（对齐 app_face_motion.h / app_face_motion.c）
// ============================================================================

const APP_FACE_W = 125;
const APP_FACE_H = 91;
const PRV_BODY_RADIUS = 42.0;
const PRV_DEGREES = 0.01745329252;
const PRV_PI = 3.14159265359;
const PRV_TAU = 2.0 * PRV_PI;
const PRV_SK_SIZE = 36.0;

const CH_X_OFFSET = 0;
const CH_Y_OFFSET = 1;
const CH_SCALE_X = 2;
const CH_SCALE_Y = 3;
const CH_YAW = 4;
const CH_PITCH = 5;
const CH_ROLL = 6;
const CH_LID_LEFT = 7;
const CH_LID_RIGHT = 8;
const CH_EYE_MORPH = 9;
const CH_EYE_TILT = 10;
const CH_EYE_BEND = 11;

const EASE_SMOOTH = 0;
const EASE_QUICK = 1;
const EASE_BOUNCE = 2;

const S_EASE: readonly (readonly number[])[] = [
  [0, 31, 127, 293, 529, 834, 1199, 1611, 2048, 2485, 2897, 3262, 3567, 3803, 3969, 4065, 4096],
  [0, 856, 1599, 2202, 2673, 3033, 3308, 3518, 3680, 3803, 3897, 3968, 4019, 4056, 4079, 4092, 4096],
  [0, 1302, 2332, 3095, 3621, 3958, 4158, 4263, 4304, 4305, 4283, 4249, 4211, 4173, 4140, 4114, 4096],
];

const S_SK_EASE = S_EASE[0];
const S_SK_ROUND = [
  0, 42, 139, 298, 529, 834, 1212, 1646, 2109, 2561, 2972, 3319, 3598, 3808, 3957, 4050, 4096,
];

const S_NEUTRAL = [0, 0, 100, 100, 0, 0, 0, 100, 100, 0, 0, 0];

// Left lid, right lid, length/width morph, tilt, bend
const EYE_NEUTRAL = 0;
const EYE_HAPPY = 1;
const EYE_SURPRISED = 2;
const EYE_SAD = 3;
const EYE_SLEEPY = 4;
const EYE_SQUINTED = 5;
const EYE_CALM = 6;
const EYE_INSPECTING = 7;
const EYE_CONFUSED = 8;

const S_EXPRESSIONS: readonly (readonly number[])[] = [
  [100, 100, 0, 0, 0], // NEUTRAL
  [67, 71, -35, -9, 65], // HAPPY
  [111, 112, 100, 2, 0], // SURPRISED
  [76, 71, -8, 6, -52], // SAD
  [18, 24, -30, -4, 21], // SLEEPY
  [41, 44, -9, -10, -19], // SQUINTED
  [84, 81, -18, 4, 12], // CALM
  [89, 94, 18, -5, 10], // INSPECTING
  [80, 88, 36, 5, -28], // CONFUSED
];

type MovementKind = 'SWAY' | 'NOD' | 'JUMP' | 'SHAKE' | 'SLUMP' | 'SPIN';

interface PerformanceDef {
  ms: number;
  x: number;
  y: number;
  pitch: number;
  pitchRange: number;
  yaw: number;
  yawRange: number;
  roll: number;
  squash: number;
  beats: number;
  movement: MovementKind;
}

const CLIP_BLOCKED_A = 0;
const CLIP_BLOCKED_B = 1;
const CLIP_BLOCKED_C = 2;
const CLIP_BODYMOVES_A = 3;
const CLIP_DONE_A = 4;
const CLIP_DONE_B = 5;
const CLIP_DONE_C = 6;
const CLIP_IDLE_A = 7;
const CLIP_IDLE_B = 8;
const CLIP_IDLE_D = 9;
const CLIP_LOGO_A = 10;
// CLIP_LOGO_B = 11（固件 LOGO 池第二项，上位机图鉴未单独引用）
const CLIP_MARKETING_A = 12;
const CLIP_MARKETING_B = 13;
const CLIP_MARKETING_C = 14;
const CLIP_MARKETING_D = 15;
const CLIP_ROTATION_A = 16;
const CLIP_ROTATION_B = 17;
const CLIP_ROTATION_C = 18;
const CLIP_STREAMING_A = 19;
const CLIP_STREAMING_B = 20;
const CLIP_STREAMING_C = 21;
const CLIP_WORKING_A = 22;
const CLIP_WORKING_B = 23;
const CLIP_WORKING_C = 24;
const CLIP_WORKING_D = 25;
const CLIP_WORKING_E = 26;
const CLIP_WORKING_F = 27;

const S_PERFORMANCES: readonly PerformanceDef[] = [
  { movement: 'SHAKE', ms: 2120, x: 5, y: 3, pitch: 6, pitchRange: 10, yaw: 6, yawRange: 27, roll: 9, squash: 3, beats: 2 }, // BLOCKED_A
  { movement: 'SLUMP', ms: 3000, x: 0, y: 10, pitch: 21, pitchRange: 3, yaw: 0, yawRange: 2, roll: 3, squash: 8, beats: 1 }, // BLOCKED_B
  { movement: 'SLUMP', ms: 1400, x: 4, y: 7, pitch: 19, pitchRange: 4, yaw: -2, yawRange: 15, roll: 4, squash: 5, beats: 1 }, // BLOCKED_C
  { movement: 'SPIN', ms: 5000, x: 6, y: 7, pitch: 0, pitchRange: 21, yaw: -20, yawRange: 360, roll: 10, squash: 6, beats: 2 }, // BODYMOVES_A
  { movement: 'JUMP', ms: 3700, x: 0, y: 11, pitch: -10, pitchRange: 16, yaw: 4, yawRange: 9, roll: 20, squash: 10, beats: 2 }, // DONE_A
  { movement: 'JUMP', ms: 1800, x: 0, y: 4, pitch: 0, pitchRange: 5, yaw: 0, yawRange: 8, roll: 5, squash: 12, beats: 3 }, // DONE_B
  { movement: 'JUMP', ms: 2000, x: 6, y: 8, pitch: -6, pitchRange: 23, yaw: 3, yawRange: 18, roll: 13, squash: 6, beats: 2 }, // DONE_C
  { movement: 'SPIN', ms: 6000, x: 5, y: 7, pitch: 0, pitchRange: 22, yaw: -20, yawRange: 360, roll: 12, squash: 5, beats: 1 }, // IDLE_A
  { movement: 'SWAY', ms: 4000, x: 0, y: 2, pitch: 0, pitchRange: 2, yaw: -1, yawRange: 8, roll: 3, squash: 3, beats: 1 }, // IDLE_B
  { movement: 'SWAY', ms: 6000, x: 0, y: 3, pitch: -10, pitchRange: 20, yaw: 19, yawRange: 23, roll: 12, squash: 4, beats: 2 }, // IDLE_D
  { movement: 'SPIN', ms: 4000, x: 0, y: 0, pitch: -16, pitchRange: 0, yaw: 30, yawRange: 360, roll: 0, squash: 0, beats: 1 }, // LOGO_A
  { movement: 'SPIN', ms: 4000, x: 0, y: 2, pitch: -14, pitchRange: 3, yaw: -32, yawRange: 425, roll: 22, squash: 2, beats: 1 }, // LOGO_B
  { movement: 'SWAY', ms: 4000, x: 7, y: 4, pitch: -15, pitchRange: 14, yaw: 4, yawRange: 28, roll: 15, squash: 4, beats: 1 }, // MARKETING_A
  { movement: 'SWAY', ms: 4000, x: 0, y: 4, pitch: -1, pitchRange: 22, yaw: 4, yawRange: 29, roll: 15, squash: 5, beats: 1 }, // MARKETING_B
  { movement: 'NOD', ms: 4000, x: 1, y: 4, pitch: 0, pitchRange: 23, yaw: 4, yawRange: 24, roll: 13, squash: 4, beats: 1 }, // MARKETING_C
  { movement: 'JUMP', ms: 4000, x: 0, y: 5, pitch: 0, pitchRange: 8, yaw: -3, yawRange: 24, roll: 11, squash: 12, beats: 2 }, // MARKETING_D
  { movement: 'SPIN', ms: 6000, x: 1, y: 4, pitch: -12, pitchRange: 15, yaw: -32, yawRange: 720, roll: 15, squash: 3, beats: 2 }, // ROTATION_A
  { movement: 'SPIN', ms: 10000, x: 0, y: 0, pitch: -6, pitchRange: 0, yaw: -65, yawRange: 360, roll: 0, squash: 0, beats: 1 }, // ROTATION_B
  { movement: 'NOD', ms: 4000, x: 0, y: 3, pitch: -2, pitchRange: 33, yaw: -27, yawRange: 3, roll: 16, squash: 3, beats: 2 }, // ROTATION_C
  { movement: 'SWAY', ms: 2600, x: 7, y: 5, pitch: -4, pitchRange: 14, yaw: 1, yawRange: 15, roll: 18, squash: 4, beats: 2 }, // STREAMING_A
  { movement: 'NOD', ms: 2600, x: 7, y: 5, pitch: -4, pitchRange: 13, yaw: 8, yawRange: 26, roll: 21, squash: 5, beats: 2 }, // STREAMING_B
  { movement: 'SPIN', ms: 2400, x: 8, y: 5, pitch: -28, pitchRange: 3, yaw: -2, yawRange: 360, roll: 15, squash: 4, beats: 1 }, // STREAMING_C
  { movement: 'SWAY', ms: 8000, x: 10, y: 7, pitch: -7, pitchRange: 27, yaw: -4, yawRange: 22, roll: 11, squash: 5, beats: 3 }, // WORKING_A
  { movement: 'SPIN', ms: 4800, x: 5, y: 1, pitch: -1, pitchRange: 3, yaw: 30, yawRange: -360, roll: 24, squash: 3, beats: 1 }, // WORKING_B
  { movement: 'SWAY', ms: 5000, x: 3, y: 1, pitch: 24, pitchRange: 2, yaw: 0, yawRange: 8, roll: 35, squash: 3, beats: 2 }, // WORKING_C
  { movement: 'NOD', ms: 5000, x: 6, y: 5, pitch: -1, pitchRange: 21, yaw: -2, yawRange: 25, roll: 16, squash: 5, beats: 1 }, // WORKING_D
  { movement: 'SWAY', ms: 4000, x: 7, y: 4, pitch: -16, pitchRange: 14, yaw: 4, yawRange: 29, roll: 15, squash: 4, beats: 1 }, // WORKING_E
  { movement: 'SWAY', ms: 5000, x: 7, y: 8, pitch: -5, pitchRange: 24, yaw: -3, yawRange: 19, roll: 11, squash: 5, beats: 2 }, // WORKING_F
];

type EffectId =
  | 'NONE'
  | 'DOTS'
  | 'ORBIT'
  | 'RADAR'
  | 'SPAWN'
  | 'WAVE'
  | 'SEND'
  | 'RECEIVE'
  | 'UPLOAD'
  | 'WRITE'
  | 'ALERT'
  | 'BOUNCE'
  | 'STANDBY'
  | 'SK_PLANE'
  | 'SK_CHASE'
  | 'SK_BOUNCE'
  | 'SK_WAVE'
  | 'SK_PULSE'
  | 'SK_FLOW'
  | 'SK_SWING'
  | 'SK_CIRCLE'
  | 'SK_GRID'
  | 'SK_FOLD'
  | 'SK_WANDER';

interface RecipeDef {
  clip: number;
  holdMs: number;
  eyes: number;
  effect: EffectId;
}

const RECIPES: Record<string, RecipeDef> = {
  idle: { clip: CLIP_IDLE_B, holdMs: 2950, eyes: EYE_NEUTRAL, effect: 'NONE' },
  listening: { clip: CLIP_IDLE_D, holdMs: 0, eyes: EYE_CALM, effect: 'NONE' },
  thinking: { clip: CLIP_IDLE_B, holdMs: 2200, eyes: EYE_NEUTRAL, effect: 'DOTS' },
  streaming: { clip: CLIP_STREAMING_A, holdMs: 0, eyes: EYE_CALM, effect: 'NONE' },
  searching: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'RADAR' },
  reading: { clip: CLIP_WORKING_D, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  working: { clip: CLIP_WORKING_A, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  coding: { clip: CLIP_WORKING_E, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  running: { clip: CLIP_WORKING_B, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  computing: { clip: CLIP_WORKING_C, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  controlling: { clip: CLIP_WORKING_F, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  waiting: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'ORBIT' },
  blocked: { clip: CLIP_BLOCKED_A, holdMs: 0, eyes: EYE_CONFUSED, effect: 'NONE' },
  finished: { clip: CLIP_DONE_B, holdMs: 0, eyes: EYE_HAPPY, effect: 'NONE' },
  failed: { clip: CLIP_BLOCKED_B, holdMs: 0, eyes: EYE_SAD, effect: 'NONE' },
  sleeping: { clip: CLIP_IDLE_B, holdMs: 3700, eyes: EYE_SLEEPY, effect: 'NONE' },
  waking: { clip: CLIP_IDLE_B, holdMs: 1600, eyes: EYE_SURPRISED, effect: 'NONE' },
  happy: { clip: CLIP_DONE_A, holdMs: 0, eyes: EYE_HAPPY, effect: 'NONE' },
  smile: { clip: CLIP_DONE_A, holdMs: 0, eyes: EYE_HAPPY, effect: 'NONE' },
  excited: { clip: CLIP_DONE_C, holdMs: 0, eyes: EYE_HAPPY, effect: 'NONE' },
  laughing: { clip: CLIP_DONE_B, holdMs: 0, eyes: EYE_HAPPY, effect: 'NONE' },
  proud: { clip: CLIP_MARKETING_B, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  curious: { clip: CLIP_WORKING_B, holdMs: 1800, eyes: EYE_INSPECTING, effect: 'NONE' },
  investigate: { clip: CLIP_WORKING_B, holdMs: 1800, eyes: EYE_INSPECTING, effect: 'NONE' },
  playful: { clip: CLIP_BODYMOVES_A, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  shy: { clip: CLIP_IDLE_D, holdMs: 0, eyes: EYE_CALM, effect: 'NONE' },
  surprised: { clip: CLIP_IDLE_B, holdMs: 1430, eyes: EYE_SURPRISED, effect: 'NONE' },
  shocked: { clip: CLIP_IDLE_B, holdMs: 1430, eyes: EYE_SURPRISED, effect: 'NONE' },
  suspicious: { clip: CLIP_IDLE_D, holdMs: 0, eyes: EYE_SQUINTED, effect: 'NONE' },
  angry: { clip: CLIP_BLOCKED_A, holdMs: 0, eyes: EYE_SQUINTED, effect: 'NONE' },
  confused: { clip: CLIP_BLOCKED_A, holdMs: 0, eyes: EYE_CONFUSED, effect: 'NONE' },
  sad: { clip: CLIP_BLOCKED_B, holdMs: 0, eyes: EYE_SAD, effect: 'NONE' },
  cry: { clip: CLIP_BLOCKED_B, holdMs: 0, eyes: EYE_SAD, effect: 'NONE' },
  drowsy: { clip: CLIP_BLOCKED_C, holdMs: 0, eyes: EYE_SLEEPY, effect: 'NONE' },
  yawn: { clip: CLIP_BLOCKED_C, holdMs: 0, eyes: EYE_SLEEPY, effect: 'NONE' },
  sigh: { clip: CLIP_BLOCKED_C, holdMs: 0, eyes: EYE_SLEEPY, effect: 'NONE' },
  bored: { clip: CLIP_IDLE_B, holdMs: 2900, eyes: EYE_SLEEPY, effect: 'NONE' },
  scared: { clip: CLIP_IDLE_D, holdMs: 0, eyes: EYE_SURPRISED, effect: 'NONE' },
  celebrate: { clip: CLIP_ROTATION_A, holdMs: 0, eyes: EYE_HAPPY, effect: 'NONE' },
  approving: { clip: CLIP_ROTATION_C, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  spawning: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'SPAWN' },
  dictating: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'WAVE' },
  sending: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'SEND' },
  receiving: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'RECEIVE' },
  uploading: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'UPLOAD' },
  writing: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_INSPECTING, effect: 'WRITE' },
  alerting: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'ALERT' },
  bouncing: { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'BOUNCE' },
  'powering-down': { clip: CLIP_IDLE_B, holdMs: 2500, eyes: EYE_NEUTRAL, effect: 'STANDBY' },
  humming: { clip: CLIP_IDLE_B, holdMs: 3000, eyes: EYE_CALM, effect: 'NONE' },
  notifying: { clip: CLIP_DONE_B, holdMs: 2250, eyes: EYE_SURPRISED, effect: 'NONE' },
  dragging: { clip: CLIP_IDLE_B, holdMs: 2750, eyes: EYE_SURPRISED, effect: 'NONE' },
  logo: { clip: CLIP_LOGO_A, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  showcase: { clip: CLIP_MARKETING_A, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  turntable: { clip: CLIP_ROTATION_B, holdMs: 0, eyes: EYE_NEUTRAL, effect: 'NONE' },
  'sk-plane': { clip: CLIP_IDLE_B, holdMs: 1550, eyes: EYE_NEUTRAL, effect: 'SK_PLANE' },
  'sk-chase': { clip: CLIP_IDLE_B, holdMs: 2850, eyes: EYE_NEUTRAL, effect: 'SK_CHASE' },
  'sk-bounce': { clip: CLIP_IDLE_B, holdMs: 2350, eyes: EYE_NEUTRAL, effect: 'SK_BOUNCE' },
  'sk-wave': { clip: CLIP_IDLE_B, holdMs: 1550, eyes: EYE_NEUTRAL, effect: 'SK_WAVE' },
  'sk-pulse': { clip: CLIP_IDLE_B, holdMs: 1550, eyes: EYE_NEUTRAL, effect: 'SK_PULSE' },
  'sk-flow': { clip: CLIP_IDLE_B, holdMs: 1750, eyes: EYE_NEUTRAL, effect: 'SK_FLOW' },
  'sk-swing': { clip: CLIP_IDLE_B, holdMs: 2350, eyes: EYE_NEUTRAL, effect: 'SK_SWING' },
  'sk-circle': { clip: CLIP_IDLE_B, holdMs: 1550, eyes: EYE_NEUTRAL, effect: 'SK_CIRCLE' },
  'sk-grid': { clip: CLIP_IDLE_B, holdMs: 1650, eyes: EYE_NEUTRAL, effect: 'SK_GRID' },
  'sk-fold': { clip: CLIP_IDLE_B, holdMs: 2750, eyes: EYE_NEUTRAL, effect: 'SK_FOLD' },
  'sk-wander': { clip: CLIP_IDLE_B, holdMs: 2350, eyes: EYE_NEUTRAL, effect: 'SK_WANDER' },
};

// 关键帧轨道（idle / curious / surprised）
type KeyTuple = readonly [number, number, number]; // [ms, value, ease]
interface TrackDef {
  channel: number;
  keys: readonly KeyTuple[];
}

const TRACK_IDLE_A: readonly TrackDef[] = [
  { channel: CH_Y_OFFSET, keys: [[0, 0, 0], [760, -2, 0], [1790, 1, 0], [2950, 0, 0]] },
  { channel: CH_PITCH, keys: [[0, 0, 0], [1080, 4, 0], [1900, -3, 0], [2800, 0, 0]] },
  { channel: CH_LID_LEFT, keys: [[0, 100, 0], [800, 100, 0], [915, 0, 0], [1060, 100, 0]] },
  { channel: CH_LID_RIGHT, keys: [[0, 100, 0], [800, 100, 0], [915, 0, 0], [1060, 100, 0]] },
];

const TRACK_LOOK: readonly TrackDef[] = [
  { channel: CH_YAW, keys: [[0, -9, 0], [330, -43, 0], [650, -36, 0], [1280, 98, 0], [1480, 99, 0], [1800, 0, 0]] },
  { channel: CH_PITCH, keys: [[0, -4, 0], [450, -10, 0], [1050, 7, 0], [1800, 0, 0]] },
  { channel: CH_ROLL, keys: [[0, -6, 0], [480, -11, 0], [1100, 8, 0], [1800, 0, 0]] },
  { channel: CH_LID_LEFT, keys: [[0, 100, 0], [450, 81, 0], [950, 100, 0]] },
  { channel: CH_LID_RIGHT, keys: [[0, 100, 0], [450, 81, 0], [950, 100, 0]] },
];

const TRACK_SURPRISE: readonly TrackDef[] = [
  { channel: CH_Y_OFFSET, keys: [[0, 0, EASE_QUICK], [160, -7, 0], [460, 3, 0], [690, -2, 0], [1000, 0, 0]] },
  { channel: CH_SCALE_X, keys: [[0, 100, EASE_QUICK], [130, 93, 0], [420, 108, EASE_BOUNCE], [920, 100, 0]] },
  { channel: CH_SCALE_Y, keys: [[0, 100, EASE_QUICK], [130, 109, 0], [420, 91, EASE_BOUNCE], [920, 100, 0]] },
  { channel: CH_EYE_MORPH, keys: [[0, 12, EASE_QUICK], [150, 100, 0], [500, 100, 0], [980, 0, 0]] },
];

function prvEase(ease: number, t: number): number {
  const curve = S_EASE[ease] ?? S_EASE[0];
  const index = t * 16.0;
  const seg = Math.floor(index);
  if (seg <= 0) return (curve[0] + (curve[1] - curve[0]) * Math.max(0, index)) / 4096.0;
  if (seg >= 16) return 1.0;
  return (curve[seg] + (curve[seg + 1] - curve[seg]) * (index - seg)) / 4096.0;
}

function prvUnit(x: number): number {
  return x < 0 ? 0 : x > 1 ? 1 : x;
}

function prvAngle(x: number): number {
  while (x > 180) x -= 360;
  while (x < -180) x += 360;
  return x;
}

function prvTrack(track: TrackDef, ms: number): number {
  const keys = track.keys;
  let i = 0;
  while (i + 1 < keys.length && ms >= keys[i + 1][0]) {
    i++;
  }
  if (i + 1 >= keys.length || ms <= keys[i][0]) return keys[i][1];
  const k0 = keys[i];
  const k1 = keys[i + 1];
  return k0[1] + (k1[1] - k0[1]) * prvEase(k0[2], (ms - k0[0]) / (k1[0] - k0[0]));
}

function prvEyeBlend(val: number[], targetExpr: number, amount: number) {
  const eyes = S_EXPRESSIONS[targetExpr];
  for (let c = CH_LID_LEFT; c <= CH_EYE_BEND; c++) {
    val[c] += (eyes[c - CH_LID_LEFT] - val[c]) * amount;
  }
}

function sampleFaceChannels(key: string, nowMs: number): { values: number[]; effect: EffectId } {
  const k = key.toLowerCase();
  const recipe = RECIPES[k] ?? RECIPES.idle;
  const perf = S_PERFORMANCES[recipe.clip];
  const periodMs = Math.max(400, recipe.holdMs || perf.ms);
  const ms = nowMs % periodMs;

  const val = S_NEUTRAL.slice();
  const expr = S_EXPRESSIONS[recipe.eyes];
  val[CH_LID_LEFT] = expr[0];
  val[CH_LID_RIGHT] = expr[1];
  val[CH_EYE_MORPH] = expr[2];
  val[CH_EYE_TILT] = expr[3];
  val[CH_EYE_BEND] = expr[4];

  if (recipe.effect !== 'NONE') {
    return { values: val, effect: recipe.effect };
  }

  let tracks: readonly TrackDef[] | null = null;
  if (k === 'idle') tracks = TRACK_IDLE_A;
  else if (k === 'curious' || k === 'investigate') tracks = TRACK_LOOK;
  else if (k === 'surprised' || k === 'shocked') tracks = TRACK_SURPRISE;

  if (tracks) {
    for (const tr of tracks) {
      const s = prvTrack(tr, ms);
      if (tr.channel === CH_LID_LEFT || tr.channel === CH_LID_RIGHT) {
        val[tr.channel] *= s * 0.01;
      } else {
        val[tr.channel] = s;
      }
    }
  } else {
    // prvPerformance
    const t = prvUnit(ms / perf.ms);
    const phase = t * PRV_TAU * perf.beats;
    const wave = Math.sin(phase);
    const offset = Math.sin(phase + PRV_PI * 0.5);
    const hop = Math.abs(Math.sin(phase * 0.5));

    val[CH_X_OFFSET] = perf.x * wave;
    val[CH_Y_OFFSET] = perf.y * offset;
    val[CH_YAW] = perf.yaw + perf.yawRange * wave;
    val[CH_PITCH] = perf.pitch + perf.pitchRange * offset;
    val[CH_ROLL] = perf.roll * wave;
    val[CH_SCALE_X] += perf.squash * wave;
    val[CH_SCALE_Y] -= perf.squash * wave;

    if (perf.movement === 'NOD') {
      val[CH_PITCH] = perf.pitch + perf.pitchRange * hop;
      val[CH_Y_OFFSET] = perf.y * hop;
    } else if (perf.movement === 'JUMP') {
      val[CH_Y_OFFSET] = -perf.y * hop;
      val[CH_SCALE_X] = 100 + perf.squash * (0.5 - hop);
      val[CH_SCALE_Y] = 100 - perf.squash * (0.5 - hop);
    } else if (perf.movement === 'SHAKE') {
      val[CH_X_OFFSET] = perf.x * Math.sin(phase * 2.0) * (1.0 - t);
      val[CH_ROLL] = perf.roll * Math.sin(phase * 2.0) * (1.0 - t);
    } else if (perf.movement === 'SLUMP') {
      val[CH_Y_OFFSET] = perf.y * prvEase(EASE_SMOOTH, t);
      val[CH_PITCH] = perf.pitch * prvEase(EASE_QUICK, t) + perf.pitchRange * wave;
    } else if (perf.movement === 'SPIN') {
      val[CH_YAW] = perf.yaw + perf.yawRange * t;
    }

    // prvClipEyes
    const accent = Math.sin(PRV_PI * prvUnit(ms / perf.ms));
    let blink = 0xffffffff;
    if (recipe.clip === CLIP_IDLE_A) blink = 880;
    else if (recipe.clip === CLIP_ROTATION_C) blink = 1100;
    else if (recipe.clip === CLIP_WORKING_A) {
      blink = 650;
      prvEyeBlend(
        val,
        ms < 2800 ? EYE_SURPRISED : EYE_INSPECTING,
        Math.abs(Math.sin(ms * (PRV_PI / 2800))) * 0.82,
      );
    } else if (recipe.clip === CLIP_WORKING_B) {
      prvEyeBlend(val, EYE_INSPECTING, accent * 0.88);
    } else if (
      recipe.clip === CLIP_WORKING_C ||
      recipe.clip === CLIP_WORKING_E ||
      recipe.clip === CLIP_WORKING_F ||
      recipe.clip === CLIP_STREAMING_B ||
      recipe.clip === CLIP_MARKETING_A
    ) {
      prvEyeBlend(val, EYE_SURPRISED, accent * 0.8);
    } else if (recipe.clip === CLIP_WORKING_D || recipe.clip === CLIP_MARKETING_C) {
      prvEyeBlend(val, EYE_CALM, accent * 0.8);
    } else if (recipe.clip === CLIP_STREAMING_C) {
      prvEyeBlend(val, EYE_SQUINTED, accent);
    } else if (recipe.clip === CLIP_MARKETING_D) {
      prvEyeBlend(val, EYE_HAPPY, accent * 0.88);
    }

    if (ms >= blink && ms - blink < 250) {
      const bt = (ms - blink) / 250;
      const lid = 1 - Math.sin(PRV_PI * bt);
      val[CH_LID_LEFT] *= lid;
      val[CH_LID_RIGHT] *= lid;
    }

    // prvStateAccent
    if (k === 'waking') {
      const wt = prvEase(EASE_QUICK, prvUnit(ms / 950));
      val[CH_LID_LEFT] *= wt;
      val[CH_LID_RIGHT] *= wt;
      val[CH_Y_OFFSET] += 6 - 10 * wt;
    } else if (k === 'sleeping') {
      const w = Math.sin(ms * (PRV_TAU / 2300));
      val[CH_Y_OFFSET] = 6 + 1.5 * w;
      val[CH_SCALE_Y] = 94 + 3 * w;
    } else if (k === 'scared') {
      val[CH_X_OFFSET] -= 8 * (1 - prvUnit(ms / 800));
      val[CH_ROLL] += 6 * Math.sin(ms * 0.032);
    } else if (k === 'shy') {
      val[CH_YAW] = -0.6 * val[CH_YAW] - 14;
      val[CH_PITCH] += 12;
    } else if (k === 'humming') {
      const w = Math.sin(ms * (PRV_TAU / 520));
      val[CH_Y_OFFSET] = 2.5 * w;
      val[CH_ROLL] = 5 * w;
    } else if (k === 'dragging') {
      const w = Math.sin(ms * (PRV_TAU / 1700));
      val[CH_X_OFFSET] = 15 * w;
      val[CH_ROLL] = -18 * w;
    }
  }

  val[CH_YAW] = prvAngle(val[CH_YAW]);
  return { values: val, effect: recipe.effect };
}

// ============================================================================
// 2. 固件 3D 球面眼睛投影（1:1 对齐 app_face_raster.c）
// ============================================================================

const S_RING: readonly (readonly [number, number])[] = [
  [1, 0],
  [1, 0],
  [0.92388, 0.38268],
  [0.70711, 0.70711],
  [0.38268, 0.92388],
  [0, 1],
  [-0.38268, 0.92388],
  [-0.70711, 0.70711],
  [-0.92388, 0.38268],
  [-1, 0],
  [-1, 0],
  [-0.92388, -0.38268],
  [-0.70711, -0.70711],
  [-0.38268, -0.92388],
  [0, -1],
  [0.38268, -0.92388],
  [0.70711, -0.70711],
  [0.92388, -0.38268],
];

interface Vec3 {
  x: number;
  y: number;
  z: number;
}

interface Rot3 {
  sy: number;
  cy: number;
  sp: number;
  cp: number;
  sr: number;
  cr: number;
}

function prvRotate(p: Vec3, r: Rot3): Vec3 {
  const x = r.cy * p.x + r.sy * p.z;
  const z = r.cy * p.z - r.sy * p.x;
  const y = r.cp * p.y - r.sp * z;
  return {
    x: r.cr * x - r.sr * y,
    y: r.sr * x + r.cr * y,
    z: r.sp * p.y + r.cp * z,
  };
}

function prvOnLimb(x: number, y: number): Vec3 {
  const len = Math.hypot(x, y) || 1;
  return { x: x / len, y: y / len, z: 0 };
}

function prvCrossLimb(from: Vec3, to: Vec3): Vec3 {
  const t = from.z / (from.z - to.z);
  return prvOnLimb(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
}

function buildEyePolygon(
  bodyX: number,
  bodyY: number,
  bodyRx: number,
  bodyRy: number,
  rot: Rot3,
  index: 0 | 1,
  lid: number,
  val: number[],
): Array<[number, number]> {
  const centerX = index === 0 ? 0.144 : 0.692;
  const centerY = index === 0 ? -0.219 : -0.321;
  const morph = val[CH_EYE_MORPH] * 0.01;
  const angle = (index === 0 ? 1 : -1) * val[CH_EYE_TILT] * PRV_DEGREES;
  const c = 0.94806 * Math.cos(angle) - 0.3181 * Math.sin(angle);
  const s = 0.3181 * Math.cos(angle) + 0.94806 * Math.sin(angle);
  const halfLen = 0.19 + 0.042 * morph;
  const radius = (index === 0 ? 0.092 : 0.076) + 0.024 * morph;
  const halfStroke = halfLen - radius;

  const ring: Vec3[] = [];
  let first = S_RING.length;

  for (let i = 0; i < S_RING.length; i++) {
    let across = S_RING[i][0] * radius;
    let along = S_RING[i][1] * radius + (i >= 1 && i <= 9 ? halfStroke : -halfStroke);
    const u = along / halfLen;
    across += val[CH_EYE_BEND] * 0.0007 * (1 - u * u);
    along *= lid;
    let px = centerX + c * across + s * along;
    let py = centerY - s * across + c * along;
    let lenSq = px * px + py * py;
    if (lenSq > 0.99) {
      const fit = Math.sqrt(0.99 / lenSq);
      px *= fit;
      py *= fit;
      lenSq = 0.99;
    }
    const pt = prvRotate({ x: px, y: py, z: Math.sqrt(1 - lenSq) }, rot);
    ring.push(pt);
    if (first === S_RING.length && pt.z >= 0) first = i;
  }

  if (first === S_RING.length) return [];

  const pts: Array<[number, number]> = [];
  const pushPt = (p: Vec3) => {
    pts.push([bodyX + bodyRx * p.x, bodyY + bodyRy * p.y]);
  };
  const pushLimbArc = (from: Vec3, to: Vec3) => {
    const mid = prvOnLimb(from.x + to.x, from.y + to.y);
    pushPt(prvOnLimb(from.x + mid.x, from.y + mid.y));
    pushPt(mid);
    pushPt(prvOnLimb(mid.x + to.x, mid.y + to.y));
  };

  let a = ring[first];
  let exit: Vec3 = { x: 0, y: 0, z: 0 };
  for (let i = 1; i <= S_RING.length; i++) {
    const b = ring[(first + i) % S_RING.length];
    if (a.z >= 0 && b.z < 0) {
      exit = prvCrossLimb(a, b);
      pushPt(exit);
    } else if (a.z < 0 && b.z >= 0) {
      const entry = prvCrossLimb(a, b);
      pushLimbArc(exit, entry);
      pushPt(entry);
    }
    if (b.z >= 0) pushPt(b);
    a = b;
  }
  return pts;
}

// ============================================================================
// 3. 固件动态图标与 SpinKit（1:1 对齐 app_face_effects.c）
// ============================================================================

function skPhase(ms: number, period: number): number {
  return (ms % period) / period;
}

function skRamp(t: number, begin: number, end: number, curve: readonly number[] | null): number {
  if (t <= begin) return 0;
  if (t >= end) return 1;
  const u = (t - begin) / (end - begin);
  if (!curve) return u;
  const idx = u * 16;
  const seg = Math.floor(idx);
  if (seg >= 16) return 1;
  return (curve[seg] + (curve[seg + 1] - curve[seg]) * (idx - seg)) / 4096;
}

function skPulse(t: number, peak: number, end: number, curve: readonly number[]): number {
  return skRamp(t, 0, peak, curve) * (1 - skRamp(t, peak, end, curve));
}

function drawFirmwareEffect(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  effect: EffectId,
  nowMs: number,
) {
  const dot = (x: number, y: number, rx: number, ry: number, alpha = 1) => {
    if (rx <= 0.01 || ry <= 0.01 || alpha <= 0.004) return;
    ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
    ctx.fillStyle = '#ffffff';
    ctx.beginPath();
    ctx.ellipse(cx + x, cy + y, rx, ry, 0, 0, PRV_TAU);
    ctx.fill();
  };

  const stroke = (x0: number, y0: number, x1: number, y1: number, width: number, alpha = 1) => {
    const dx = x1 - x0;
    const dy = y1 - y0;
    const len = Math.hypot(dx, dy);
    if (len < 0.1 || alpha <= 0.004) return;
    const nx = (-dy * width) / (2 * len);
    const ny = (dx * width) / (2 * len);
    ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
    ctx.fillStyle = '#ffffff';
    ctx.beginPath();
    ctx.moveTo(cx + x0 + nx, cy + y0 + ny);
    ctx.lineTo(cx + x1 + nx, cy + y1 + ny);
    ctx.lineTo(cx + x1 - nx, cy + y1 - ny);
    ctx.lineTo(cx + x0 - nx, cy + y0 - ny);
    ctx.closePath();
    ctx.fill();
  };

  const arc = (radius: number, start: number, sweep: number, width: number, count: number) => {
    let x0 = radius * Math.cos(start);
    let y0 = radius * Math.sin(start);
    for (let i = 1; i <= count; i++) {
      const a = start + (sweep * i) / count;
      const x1 = radius * Math.cos(a);
      const y1 = radius * Math.sin(a);
      stroke(x0, y0, x1, y1, width);
      x0 = x1;
      y0 = y1;
    }
  };

  const arrow = (x: number, y: number, dx: number, dy: number) => {
    stroke(x - dx * 2.5, y - dy * 2.5, x, y, 3.5);
    stroke(x - dx + dy, y - dy - dx, x, y, 3.5);
    stroke(x - dx - dy, y - dy + dx, x, y, 3.5);
  };

  const skQuad = (xs: readonly number[], ys: readonly number[], alpha: number) => {
    if (alpha <= 0.004) return;
    ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
    ctx.fillStyle = '#ffffff';
    ctx.beginPath();
    ctx.moveTo(cx + xs[0], cy + ys[0]);
    ctx.lineTo(cx + xs[1], cy + ys[1]);
    ctx.lineTo(cx + xs[2], cy + ys[2]);
    ctx.lineTo(cx + xs[3], cy + ys[3]);
    ctx.closePath();
    ctx.fill();
  };

  const skRect = (x: number, y: number, rx: number, ry: number) => {
    if (rx <= 0.01 || ry <= 0.01) return;
    skQuad([x - rx, x + rx, x + rx, x - rx], [y - ry, y - ry, y + ry, y + ry], 1);
  };

  const skTile = (
    tx: number,
    ty: number,
    size: number,
    origin: number,
    ax: number,
    ay: number,
    az: number,
    distance: number,
    alpha: number,
  ) => {
    const low = -size * origin;
    const high = low + size;
    const sx = Math.sin(ax), sy = Math.sin(ay), sz = Math.sin(az);
    const cxr = Math.cos(ax), cyr = Math.cos(ay), czr = Math.cos(az);
    const xs: number[] = [];
    const ys: number[] = [];
    for (let i = 0; i < 4; i++) {
      const u = i === 0 || i === 3 ? low : high;
      const v = i < 2 ? low : high;
      const xx = u * cyr;
      const yy = v * cxr + u * sy * sx;
      const z = v * sx - u * sy * cxr;
      const scale = distance / (distance - z);
      xs.push(tx + (xx * czr - yy * sz) * scale);
      ys.push(ty + (xx * sz + yy * czr) * scale);
    }
    skQuad(xs, ys, alpha);
  };

  const ms = Math.floor(nowMs);
  const phase = (ms % 1800) / 1800;
  const angle = phase * PRV_TAU;
  const pulse = Math.sin(angle);

  ctx.save();
  switch (effect) {
    case 'DOTS':
      for (let i = 0; i < 3; i++) {
        const y = Math.sin(angle + i * 2.1);
        const r = 3.1 + 0.7 * y;
        dot(11 * (i - 1), -4 * y, r, r);
      }
      break;
    case 'ORBIT':
      for (let i = 0; i < 3; i++) {
        const a = angle + i * (PRV_TAU / 3);
        const r = 2.4 + 0.5 * i;
        dot(14 * Math.cos(a), 11 * Math.sin(a), r, r);
      }
      break;
    case 'RADAR':
      arc(16, 0, PRV_TAU, 1.6, 12);
      stroke(0, 0, 15.5 * Math.cos(angle), 15.5 * pulse, 1.9);
      dot(0, 0, 1.9, 1.9);
      dot(-6, 7, 1.5 + 0.5 * pulse, 1.5 + 0.5 * pulse);
      break;
    case 'SPAWN': {
      const r = 6 + 12 * Math.abs(Math.cos(angle * 0.5));
      for (let i = 0; i < 7; i++) {
        const a = angle + i * (PRV_TAU / 7);
        dot(r * Math.cos(a), r * Math.sin(a), 2.3, 2.3);
      }
      break;
    }
    case 'WAVE':
      for (let i = 0; i < 5; i++) {
        const x = 6 * (i - 2);
        const y = 2.5 + (9 - Math.abs(x) * 0.36) * Math.abs(Math.sin(angle + i * 0.91));
        stroke(x, -y, x, y, 2.8);
        dot(x, -y, 1.4, 1.4);
        dot(x, y, 1.4, 1.4);
      }
      break;
    case 'SEND':
      arrow(11 + 4 * pulse, -11 - 4 * pulse, 6, -6);
      dot(-13, 13, 2, 2);
      break;
    case 'RECEIVE':
      arrow(-9 - 2 * pulse, 6 + 2 * pulse, -6, 6);
      stroke(-15, 14, 13, 14, 2.7);
      break;
    case 'UPLOAD':
      arrow(0, -13 - 3 * pulse, 0, -6);
      dot(-9, 11, 5, 4);
      dot(0, 9, 7, 6);
      dot(9, 11, 5, 4);
      break;
    case 'WRITE': {
      const x = 6 * pulse;
      const y = 7 + 2 * Math.sin(angle * 2);
      stroke(x, y, x + 13, y - 18, 4.5);
      stroke(-14, 14, 6 * (1 - Math.cos(angle)), 14, 2);
      break;
    }
    case 'ALERT': {
      const x = 2.2 * pulse;
      stroke(x, -13, x, 4, 5);
      dot(x, 12, 2.8, 2.8);
      break;
    }
    case 'BOUNCE': {
      const y = Math.abs(pulse);
      dot(7 * Math.sin(angle * 0.5), 10 - 20 * y, 8 - 2.8 * y, 5 + 1.4 * y);
      break;
    }
    case 'STANDBY':
      arc(13, -PRV_PI * 0.25, PRV_TAU - PRV_PI * 0.5, 3, 10);
      stroke(0, -17, 0, -2, 3.6 + 0.5 * pulse);
      break;
    case 'SK_PLANE': {
      const t = skPhase(ms, 1200);
      const ax = -PRV_PI * skRamp(t, 0, 0.5, S_SK_EASE);
      const ay = -PRV_PI * skRamp(t, 0.5, 1, S_SK_EASE);
      skTile(0, 0, PRV_SK_SIZE, 0.5, ax, ay, 0, 3 * PRV_SK_SIZE, 1);
      break;
    }
    case 'SK_CHASE':
      for (let i = 0; i < 6; i++) {
        const t = skPhase(ms + 1100 - 100 * i, 2000);
        const a = PRV_TAU * (skPhase(ms, 2500) + skRamp(t, 0, 0.8, S_SK_EASE)) - 0.75 * PRV_PI;
        const r = PRV_SK_SIZE * 0.53033009;
        const sc = 1 - 0.6 * skPulse(t, 0.5, 1, S_SK_EASE);
        dot(r * Math.cos(a), r * Math.sin(a), PRV_SK_SIZE * 0.125 * sc, PRV_SK_SIZE * 0.125 * sc);
      }
      break;
    case 'SK_BOUNCE': {
      const t1 = skPhase(ms, 2000);
      const x = skRamp(t1, 0, 0.45, S_SK_ROUND) * (1 - skRamp(t1, 0.55, 1, S_SK_ROUND));
      const t2 = skPhase(ms + 1000, 2000);
      const y = skRamp(t2, 0, 0.45, S_SK_ROUND) * (1 - skRamp(t2, 0.55, 1, S_SK_ROUND));
      dot(0, 0, 0.5 * PRV_SK_SIZE * Math.max(x, y), 0.5 * PRV_SK_SIZE * Math.max(x, y), 0.6);
      dot(0, 0, 0.5 * PRV_SK_SIZE * Math.min(x, y), 0.5 * PRV_SK_SIZE * Math.min(x, y), 0.24);
      break;
    }
    case 'SK_WAVE':
      for (let i = 0; i < 5; i++) {
        const t = skPhase(ms + 1200 - 100 * i, 1200);
        const sc = 0.4 + 0.6 * skPulse(t, 0.2, 0.4, S_SK_EASE);
        skRect((i - 2) * PRV_SK_SIZE * 0.2125, 0, PRV_SK_SIZE * 0.075, PRV_SK_SIZE * 0.5 * sc);
      }
      break;
    case 'SK_PULSE': {
      const t = skRamp(skPhase(ms, 1200), 0, 1, S_SK_ROUND);
      dot(0, 0, PRV_SK_SIZE * 0.5 * t, PRV_SK_SIZE * 0.5 * t, 1 - t);
      break;
    }
    case 'SK_FLOW':
      for (let i = 0; i < 3; i++) {
        const t = skPhase(ms + 300 - 150 * i, 1400);
        const sc = 0.3 + 0.7 * skPulse(t, 0.4, 0.8, S_SK_ROUND);
        dot((i - 1) * PRV_SK_SIZE * 0.4875, 0, PRV_SK_SIZE * 0.1625 * sc, PRV_SK_SIZE * 0.1625 * sc);
      }
      break;
    case 'SK_SWING': {
      let a = PRV_TAU * skPhase(ms, 1800) - 0.5 * PRV_PI;
      for (let i = 0; i < 2; i++, a += PRV_PI) {
        const t = skPhase(ms + 1000 * i, 2000);
        const sc = 0.2 + 0.8 * skPulse(t, 0.5, 1, S_SK_EASE);
        const r = PRV_SK_SIZE * 0.275;
        dot(r * Math.cos(a), r * Math.sin(a), PRV_SK_SIZE * 0.225 * sc, PRV_SK_SIZE * 0.225 * sc);
      }
      break;
    }
    case 'SK_CIRCLE':
      for (let i = 0; i < 12; i++) {
        const t = skPhase(ms + 1100 - 100 * i, 1200);
        const a = (i + 1) * (PRV_TAU / 12) - 0.75 * PRV_PI;
        const orbit = PRV_SK_SIZE * 0.60104076;
        const sz = skPulse(t, 0.4, 0.8, S_SK_EASE);
        dot(orbit * Math.cos(a), orbit * Math.sin(a), PRV_SK_SIZE * 0.075 * sz, PRV_SK_SIZE * 0.075 * sz);
      }
      break;
    case 'SK_GRID':
      for (let i = 0; i < 9; i++) {
        const delay = 100 * (2 + (i % 3) - Math.floor(i / 3));
        const t = skPhase(ms + 1300 - delay, 1300);
        const r = (PRV_SK_SIZE / 6) * (1 - skPulse(t, 0.35, 0.7, S_SK_EASE));
        skRect(((i % 3) - 1) * (PRV_SK_SIZE / 3), (Math.floor(i / 3) - 1) * (PRV_SK_SIZE / 3), r, r);
      }
      break;
    case 'SK_FOLD':
      for (let i = 0; i < 4; i++) {
        const delay = 300 * i;
        const t = skPhase(ms + 2400 - delay, 2400);
        const x = skRamp(t, 0.1, 0.25, null);
        const y = skRamp(t, 0.75, 0.9, null);
        const sc = x * (1 - y);
        if (sc <= 0) continue;
        skTile(
          0,
          0,
          PRV_SK_SIZE * 0.55,
          1,
          -PRV_PI * (1 - x),
          PRV_PI * y,
          (0.25 + 0.5 * i) * PRV_PI,
          3.5 * PRV_SK_SIZE,
          sc,
        );
      }
      break;
    case 'SK_WANDER': {
      const corners: readonly (readonly [number, number])[] = [
        [-1, -1],
        [1, -1],
        [1, 1],
        [-1, 1],
        [-1, -1],
      ];
      for (let i = 0; i < 3; i++) {
        const time = (ms + 500 * i) % 2000;
        const step = Math.floor(time / 500);
        const t = skRamp(skPhase(time, 500), 0, 1, S_SK_EASE);
        const x = corners[step][0] + (corners[step + 1][0] - corners[step][0]) * t;
        const y = corners[step][1] + (corners[step + 1][1] - corners[step][1]) * t;
        const sc = (step & 1) === 0 ? 1 - 0.4 * t : 0.6 + 0.4 * t;
        skTile(
          x * PRV_SK_SIZE * 0.375,
          y * PRV_SK_SIZE * 0.375,
          PRV_SK_SIZE * 0.2 * sc,
          0.5,
          0,
          0,
          -0.5 * PRV_PI * (step + t),
          3 * PRV_SK_SIZE,
          1,
        );
      }
      break;
    }
    default:
      break;
  }
  ctx.restore();
}

// ============================================================================
// 4. 顶层绘制入口（125x91 逻辑坐标系）
// ============================================================================

export function drawBuiltinVisual(
  ctx: CanvasRenderingContext2D,
  width: number,
  height: number,
  kind: 'builtin-face' | 'builtin-icon',
  key: string,
  timeSec: number,
) {
  ctx.save();
  ctx.fillStyle = '#000000';
  ctx.fillRect(0, 0, width, height);

  const scale = Math.min(width / APP_FACE_W, height / APP_FACE_H);
  const ox = (width - APP_FACE_W * scale) / 2;
  const oy = (height - APP_FACE_H * scale) / 2;
  ctx.translate(ox, oy);
  ctx.scale(scale, scale);

  const nowMs = Math.max(0, timeSec * 1000);
  const { values, effect } = sampleFaceChannels(key, nowMs);

  // 若是动态图标（或配方自带 effect），只绘制前景动态图标（与固件 effect=1.0 时 body.opacity=0 完全一致）
  const activeEffect: EffectId =
    effect !== 'NONE' ? effect : kind === 'builtin-icon' ? 'ORBIT' : 'NONE';

  if (activeEffect !== 'NONE') {
    drawFirmwareEffect(ctx, APP_FACE_W * 0.5, APP_FACE_H * 0.5, activeEffect, nowMs);
    ctx.restore();
    return;
  }

  // 与 AppFaceBuildFrame 1:1 对齐
  const yaw = values[CH_YAW] * PRV_DEGREES;
  const pitch = values[CH_PITCH] * PRV_DEGREES;
  const roll = values[CH_ROLL] * PRV_DEGREES;
  const maxRy = APP_FACE_H * 0.5;
  let bodyX = APP_FACE_W * 0.5 + values[CH_X_OFFSET];
  let bodyY = maxRy + values[CH_Y_OFFSET];
  let bodyRx = PRV_BODY_RADIUS * values[CH_SCALE_X] * 0.01;
  let bodyRy = PRV_BODY_RADIUS * values[CH_SCALE_Y] * 0.01;

  if (bodyRy > maxRy) {
    bodyRx *= maxRy / bodyRy;
    bodyRy = maxRy;
  }
  if (bodyY < bodyRy) bodyY = bodyRy;
  if (bodyY > APP_FACE_H - bodyRy) bodyY = APP_FACE_H - bodyRy;

  const rot: Rot3 = {
    sy: Math.sin(yaw),
    cy: Math.cos(yaw),
    sp: Math.sin(pitch),
    cp: Math.cos(pitch),
    sr: Math.sin(roll),
    cr: Math.cos(roll),
  };

  // 绘制纯白球体
  ctx.fillStyle = '#ffffff';
  ctx.beginPath();
  ctx.ellipse(bodyX, bodyY, bodyRx, bodyRy, 0, 0, PRV_TAU);
  ctx.fill();

  // 在球体内裁剪绘制 3D 投影的双眼多边形
  ctx.save();
  ctx.beginPath();
  ctx.ellipse(bodyX, bodyY, bodyRx, bodyRy, 0, 0, PRV_TAU);
  ctx.clip();
  ctx.fillStyle = '#000000';

  for (let eyeIdx = 0; eyeIdx < 2; eyeIdx++) {
    const lid = Math.max(0.11, values[CH_LID_LEFT + eyeIdx] * 0.01);
    const poly = buildEyePolygon(bodyX, bodyY, bodyRx, bodyRy, rot, eyeIdx as 0 | 1, lid, values);
    if (poly.length >= 3) {
      ctx.beginPath();
      ctx.moveTo(poly[0][0], poly[0][1]);
      for (let i = 1; i < poly.length; i++) {
        ctx.lineTo(poly[i][0], poly[i][1]);
      }
      ctx.closePath();
      ctx.fill();
    }
  }
  ctx.restore();
  ctx.restore();
}
