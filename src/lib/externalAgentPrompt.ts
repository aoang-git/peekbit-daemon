import type {
  AgentProfileConfig,
  AgentSourceType,
  AgentStateBehavior,
  AgentStateOverride,
  AgentVisualStateKey,
  DiscoveredAgentState,
} from '../types/daemon';

export const PEEKBIT_CONNECT_REPO_URL = 'https://github.com/aoang-git/peekbit-connect';

export const BUILTIN_LOCAL_AGENT_IDS = new Set([
  'codex',
  'claude',
  'antigravity',
  'deepseek',
  'pi',
]);

export interface StandardStateMeta {
  key: AgentVisualStateKey;
  label: string;
  screenText: string;
  behavior: AgentStateBehavior;
  defaultBar: string;
  defaultSec: number;
  defaultTimeoutSec: number;
}

export const STANDARD_STATE_TABS: readonly StandardStateMeta[] = [
  {
    key: 'working',
    label: '工作中',
    screenText: 'WORKING',
    behavior: 'active',
    defaultBar: '#38BDF8',
    defaultSec: 0,
    defaultTimeoutSec: 300,
  },
  {
    key: 'waiting_confirmation',
    label: '等待确认',
    screenText: 'WAIT CONFIRM',
    behavior: 'attention',
    defaultBar: '#F5A524',
    defaultSec: 0,
    defaultTimeoutSec: 1800,
  },
  {
    key: 'completed',
    label: '已完成',
    screenText: 'COMPLETED',
    behavior: 'terminal',
    defaultBar: '#2FBF71',
    defaultSec: 10,
    defaultTimeoutSec: 0,
  },
  {
    key: 'failed',
    label: '失败',
    screenText: 'FAILED',
    behavior: 'terminal_error',
    defaultBar: '#EF4444',
    defaultSec: 15,
    defaultTimeoutSec: 0,
  },
  {
    key: 'interrupted',
    label: '中断',
    screenText: 'INTERRUPTED',
    behavior: 'terminal',
    defaultBar: '#A855F7',
    defaultSec: 10,
    defaultTimeoutSec: 0,
  },
];

export const STANDARD_STATE_KEY_SET = new Set<string>(STANDARD_STATE_TABS.map((t) => t.key));

export interface RecommendedExtendedStateMeta {
  key: string;
  label: string;
  behavior: AgentStateBehavior;
  barColor: string;
  desc: string;
}

export const RECOMMENDED_EXTENDED_STATES: readonly RecommendedExtendedStateMeta[] = [
  {
    key: 'thinking',
    label: '思考中',
    behavior: 'active',
    barColor: '#38BDF8',
    desc: '推理模型思考/思维链阶段',
  },
  {
    key: 'responding',
    label: '输出回复',
    behavior: 'active',
    barColor: '#22D3EE',
    desc: '模型开始流式输出正文回复',
  },
  {
    key: 'tool_running',
    label: '执行工具',
    behavior: 'active',
    barColor: '#6366F1',
    desc: '调用终端命令、编辑文件或检索工具',
  },
  {
    key: 'plan_review',
    label: '待审方案',
    behavior: 'attention',
    barColor: '#F5A524',
    desc: 'Plan Mode 提交方案等待人工审批',
  },
  {
    key: 'asking',
    label: '等待回复',
    behavior: 'attention',
    barColor: '#EC4899',
    desc: '模型向用户提问暂停等待人工回答',
  },
  {
    key: 'retrying',
    label: '重试中',
    behavior: 'active',
    barColor: '#FB923C',
    desc: '限流或临时波动进入自动退避重试',
  },
  {
    key: 'compacting',
    label: '整理上下文',
    behavior: 'active',
    barColor: '#94A3B8',
    desc: '上下文摘要压缩整理期间',
  },
];

const RECOMMENDED_STATE_ORDER = new Map<string, number>(
  RECOMMENDED_EXTENDED_STATES.map((item, idx) => [item.key, idx]),
);

export function normalizeAgentStateBehavior(raw?: string | null): AgentStateBehavior {
  if (
    raw === 'active' ||
    raw === 'attention' ||
    raw === 'terminal' ||
    raw === 'terminal_error'
  ) {
    return raw;
  }
  return 'active';
}

export function sortDiscoveredStates(
  items: DiscoveredAgentState[],
): DiscoveredAgentState[] {
  return [...items].sort((a, b) => {
    const oa = RECOMMENDED_STATE_ORDER.get(a.key);
    const ob = RECOMMENDED_STATE_ORDER.get(b.key);
    if (oa !== undefined && ob !== undefined) return oa - ob;
    if (oa !== undefined) return -1;
    if (ob !== undefined) return 1;
    return a.key.localeCompare(b.key);
  });
}

export function buildStateOverrideFromSpec(spec: {
  key: string;
  label?: string;
  behavior?: string;
  barColor?: string;
  maxDisplaySeconds?: number;
  staleTimeoutSeconds?: number;
}): AgentStateOverride {
  const recommended = RECOMMENDED_EXTENDED_STATES.find((r) => r.key === spec.key);
  const behavior = normalizeAgentStateBehavior(spec.behavior ?? recommended?.behavior);
  const behMeta =
    STATE_BEHAVIOR_OPTIONS.find((b) => b.value === behavior) ?? STATE_BEHAVIOR_OPTIONS[0];
  const barColor =
    spec.barColor && /^#[0-9a-fA-F]{6}$/.test(spec.barColor.trim())
      ? spec.barColor.trim().toUpperCase()
      : (recommended?.barColor ?? behMeta.defaultBar);
  return {
    enabled: true,
    behavior,
    faceIds: [0],
    barColor,
    maxDisplaySeconds: spec.maxDisplaySeconds ?? behMeta.defaultMaxSec,
    staleTimeoutSeconds: spec.staleTimeoutSeconds ?? behMeta.defaultTimeoutSec,
    customTitle: spec.label?.trim() || recommended?.label || spec.key,
  };
}

export const STATE_BEHAVIOR_OPTIONS: ReadonlyArray<{
  value: AgentStateBehavior;
  label: string;
  shortHint: string;
  defaultBar: string;
  defaultMaxSec: number;
  defaultTimeoutSec: number;
}> = [
  {
    value: 'active',
    label: '持续活跃',
    shortHint: '连续计时、支持并行与步数递增，默认 300 秒无更新超时',
    defaultBar: '#38BDF8',
    defaultMaxSec: 0,
    defaultTimeoutSec: 300,
  },
  {
    value: 'attention',
    label: '高优等待',
    shortHint: '最高优先级抢占显示，适合审批/等待人工介入',
    defaultBar: '#F5A524',
    defaultMaxSec: 0,
    defaultTimeoutSec: 1800,
  },
  {
    value: 'terminal',
    label: '瞬时完成',
    shortHint: '冻结计时、归档历史并展示数秒后自动退回时钟',
    defaultBar: '#2FBF71',
    defaultMaxSec: 10,
    defaultTimeoutSec: 0,
  },
  {
    value: 'terminal_error',
    label: '瞬时异常',
    shortHint: '高于普通完成的异常抢占提示，展示后自动退回时钟',
    defaultBar: '#EF4444',
    defaultMaxSec: 15,
    defaultTimeoutSec: 0,
  },
];

export function resolveProfileSourceType(
  agentId: string,
  profile: AgentProfileConfig,
): AgentSourceType {
  if (profile.sourceType === 'local' || profile.sourceType === 'external') {
    return profile.sourceType;
  }
  if (profile.mode === 'plugin') return 'external';
  if (profile.mode === 'file' || profile.mode === 'hybrid') return 'local';
  return BUILTIN_LOCAL_AGENT_IDS.has(agentId.toLowerCase()) ? 'local' : 'external';
}

export function resolveProfileEnabled(profile: AgentProfileConfig): boolean {
  if (typeof profile.enabled === 'boolean') return profile.enabled;
  return profile.mode !== 'off';
}

export function resolveStateBehavior(
  stateKey: string,
  rule?: AgentStateOverride,
): AgentStateBehavior {
  if (rule?.behavior) return rule.behavior;
  const std = STANDARD_STATE_TABS.find((t) => t.key === stateKey);
  return std?.behavior ?? 'active';
}

export function resolveStateDefaultMeta(
  stateKey: string,
  rule?: AgentStateOverride,
): {
  key: string;
  label: string;
  behavior: AgentStateBehavior;
  defaultBar: string;
  defaultSec: number;
  defaultTimeoutSec: number;
  isBuiltin: boolean;
} {
  const std = STANDARD_STATE_TABS.find((t) => t.key === stateKey);
  if (std) {
    return {
      key: std.key,
      label: std.label,
      behavior: rule?.behavior ?? std.behavior,
      defaultBar: std.defaultBar,
      defaultSec: std.defaultSec,
      defaultTimeoutSec: std.defaultTimeoutSec,
      isBuiltin: true,
    };
  }
  const behavior = rule?.behavior ?? 'active';
  const behMeta =
    STATE_BEHAVIOR_OPTIONS.find((b) => b.value === behavior) ?? STATE_BEHAVIOR_OPTIONS[0];
  return {
    key: stateKey,
    label: rule?.customTitle?.trim() || stateKey,
    behavior,
    defaultBar: behMeta.defaultBar,
    defaultSec: behMeta.defaultMaxSec,
    defaultTimeoutSec: behMeta.defaultTimeoutSec,
    isBuiltin: false,
  };
}

export function listOrderedStateKeys(
  profile: AgentProfileConfig,
  isExternal: boolean,
): string[] {
  const baseKeys: string[] = STANDARD_STATE_TABS.map((t) => t.key);
  if (!isExternal) return baseKeys;
  const customKeys = Object.keys(profile.states ?? {})
    .filter((k) => !STANDARD_STATE_KEY_SET.has(k))
    .sort();
  return [...baseKeys, ...customKeys];
}

export function buildDefaultAgentStates(): Record<string, AgentStateOverride> {
  return {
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
  };
}

export function buildExternalPowerShellExample(
  agentId: string,
  stateKey: string,
  port = 17307,
): string {
  return `Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:${port}/v1/agent/report" -ContentType "application/json" -Body '{"agent":"${agentId}","state":"${stateKey}","sessionId":"demo-1","step":true}'`;
}

export function buildGenericExternalAiIntegrationPrompt(port = 17307): string {
  const recommendedBlock = RECOMMENDED_EXTENDED_STATES.map((item) => {
    const behLabel =
      STATE_BEHAVIOR_OPTIONS.find((b) => b.value === item.behavior)?.label ?? '持续活跃';
    return `- \`${item.key}\`（${item.label} · ${behLabel}）：${item.desc}`;
  }).join('\n');

  return `请为当前平台/AI 工具编写一个 PeekBit 桌面副屏状态上报插件（或原生 Hook 脚本）。

## 1. 官方参考仓库（强烈建议先查阅协议与参考实现）
- 仓库地址：${PEEKBIT_CONNECT_REPO_URL}
- 包含完整本地协议规范（\`docs/EXTERNAL_REPORT_PROTOCOL.md\`）、标准 AI 接入 Skill（\`skills/peekbit-agent-integration/SKILL.md\`）以及 DeepSeek Harness 参考插件（\`plugins/dsh-peekbit-status/\`）。

## 2. 本地 HTTP 接口（无需提前在上位机建卡，支持自动发现）
- 能力注册：\`POST http://127.0.0.1:${port}/v1/agent/register\`（启动时发送一次，声明来源 ID、显示名及支持的扩展状态；PeekBit 上位机「管理来源」会自动发现并提示一键收编）
- 状态上报：\`POST http://127.0.0.1:${port}/v1/agent/report\`（Content-Type: application/json，**不要携带 Origin 头**）
- 清除会话：\`POST http://127.0.0.1:${port}/v1/agent/clear\`（请求体 \`{"agent":"<你的来源ID>","sessionId":"..."}\`）
- 来源自检：\`GET http://127.0.0.1:${port}/v1/agent/sources\`

## 3. 来源 ID 与状态映射
- 请为当前宿主选择一个简短小写 \`agent\` ID（仅小写字母/数字/\`_\`/\`-\`，例如 \`cursor-plugin\`、\`opencode-plugin\`、\`dsh-plugin\`）与简短副屏显示名 \`label\`。
- **5 种基础状态**（默认全部支持，建议同时作为扩展状态的 \`fallback\`）：
  - \`working\`（工作中 · 持续活跃）
  - \`waiting_confirmation\`（等待确认 · 高优等待）
  - \`completed\`（已完成 · 瞬时完成）
  - \`failed\`（失败 · 瞬时异常）
  - \`interrupted\`（中断 · 瞬时完成）
  - \`idle\`（可选，用于会话关闭或显式退回主时钟）
- **可选扩展状态**（如宿主原生事件支持更细粒度阶段，可通过 \`/v1/agent/register\` 声明并在 \`/v1/agent/report\` 中配合 \`fallback\` 上报）：
${recommendedBlock}

## 4. 请求 JSON 示例
启动注册（\`POST /v1/agent/register\`）：
\`\`\`json
{
  "agent": "my-agent-plugin",
  "label": "MyAgent",
  "states": [
    { "key": "thinking", "label": "思考中", "behavior": "active", "barColor": "#38BDF8" },
    { "key": "tool_running", "label": "执行工具", "behavior": "active", "barColor": "#6366F1" }
  ]
}
\`\`\`

实时上报（\`POST /v1/agent/report\`）：
\`\`\`json
{
  "agent": "my-agent-plugin",
  "label": "MyAgent",
  "state": "tool_running",
  "fallback": "working",
  "stateLabel": "执行工具",
  "behavior": "active",
  "sessionId": "当前会话或窗口唯一ID",
  "step": true,
  "event": "原生事件名（可选，便于日志排查）"
}
\`\`\`

## 5. 必须遵守的开发与避坑守则
1. **先核对当前工具/IDE 版本的官方原生插件或 Hook 生命周期接口**，优先使用确定性原生回调，绝不依赖模型在对话里“记得执行命令”。
2. **避免误判终态**：单次工具调用失败（模型可能继续重试）不要报 \`failed\`；中间回复结束（仍有后续步骤）不要报 \`completed\`。
3. **不伪造进展**：只在真实阶段变化或工具/步骤推进时传 \`"step": true\`；如需对超长单步保活请传 \`"step": false\`。
4. **严格非阻塞（best-effort）**：HTTP 超时控制在 \`<= 1000 ms\`，PeekBit 未启动或网络异常时静默吞错，绝不可卡死或中断宿主工作。
5. **隐私红线**：严禁上报用户 Prompt、代码片段、本地路径、工具入参/输出正文或任何密钥。
6. **自测验证**：写完后请先向 \`/v1/agent/register\` 与 \`/v1/agent/report\` 各发一次请求；插件上报到位后，用户即可在 PeekBit 上位机「管理来源」看到自动发现的新来源并一键收编。`;
}

export function buildExternalAiIntegrationPrompt(
  agentId: string,
  profile: AgentProfileConfig,
  port = 17307,
): string {
  const keys = listOrderedStateKeys(profile, true);
  const enabledEntries = keys
    .map((key) => {
      const rule = profile.states?.[key];
      const enabled = rule?.enabled ?? true;
      if (!enabled) return null;
      const meta = resolveStateDefaultMeta(key, rule);
      const displayTitle = rule?.customTitle?.trim() || meta.label;
      const behLabel =
        STATE_BEHAVIOR_OPTIONS.find((b) => b.value === meta.behavior)?.label ?? '持续活跃';
      return `- \`${key}\`（${displayTitle} · ${behLabel}）`;
    })
    .filter((line): line is string => line !== null);

  const statesBlock =
    enabledEntries.length > 0
      ? enabledEntries.join('\n')
      : '- `working`（工作中 · 持续活跃）\n- `completed`（已完成 · 瞬时完成）';

  return `请为当前平台/AI 工具编写一个 PeekBit 桌面副屏状态上报插件（或原生 Hook 脚本）。

## 1. 上报目标与参考仓库
- 官方示例与协议参考：${PEEKBIT_CONNECT_REPO_URL}
- 能力声明：\`POST http://127.0.0.1:${port}/v1/agent/register\`（启动时发送一次，声明来源显示名与支持的扩展状态，供上位机一键添加）
- 上报接口：\`POST http://127.0.0.1:${port}/v1/agent/report\`（Content-Type: application/json，**不要携带 Origin 头**）
- 清除接口：\`POST http://127.0.0.1:${port}/v1/agent/clear\`（请求体 \`{"agent":"${agentId}","sessionId":"..."}\`）
- 来源自检：\`GET http://127.0.0.1:${port}/v1/agent/sources\`
- 固定来源 ID（\`agent\`）：\`${agentId}\`（显示名：${profile.label}）

## 2. 本来源当前已启用的状态列表（请将宿主原生生命周期精确映射到以下 \`state\`）
${statesBlock}
- \`idle\`（可选，用于会话关闭或显式退回主时钟）

## 3. 请求 JSON 格式
\`\`\`json
{
  "agent": "${agentId}",
  "state": "tool_running",
  "fallback": "working",
  "stateLabel": "执行工具",
  "behavior": "active",
  "sessionId": "当前会话或窗口唯一ID",
  "step": true,
  "event": "原生事件名（可选，便于日志排查）",
  "title": "可选短状态文案（留空则使用上位机预设）"
}
\`\`\`

## 4. 必须遵守的开发与避坑守则
1. **先核对当前工具/IDE 版本的官方原生插件或 Hook 生命周期接口**，优先使用确定性原生回调，绝不依赖模型在对话里“记得执行命令”。
2. **避免误判终态**：单次工具调用失败（模型可能继续重试）不要报 \`failed\`；中间回复结束（仍有后续步骤）不要报 \`completed\`。
3. **不伪造进展**：只在真实阶段变化或工具/步骤推进时传 \`"step": true\`；如需对超长单步保活请传 \`"step": false\`。
4. **严格非阻塞（best-effort）**：HTTP 超时控制在 \`<= 1000 ms\`，PeekBit 未启动或网络异常时静默吞错，绝不可卡死或中断宿主工作。
5. **隐私红线**：严禁上报用户 Prompt、代码片段、本地路径、工具入参/输出正文或任何密钥。
6. **自测验证**：写完后请先用真实接口发一次状态上报，确认返回 \`{"ok":true,"accepted":true,...}\`（若返回 \`accepted: false\`，请根据 \`reason\` 和 \`allowedStates\` 立即自纠）。`;
}
