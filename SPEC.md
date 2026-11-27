# SPEC.md — peekbit-daemon

## 核心功能范围

1. **USB 守护与自动连接**：按 VID/PID/UID 自动识别 PeekBit 设备，支持开机自启、插拔与 Windows 休眠唤醒自动重连、会话心跳维持与 RTC 自动校时。
2. **多固件数据管线（`IDevicePipeline`）**：
   - `clock-agent`：多实例 Agent 仲裁（`codex`、`claude`、`cursor`、`opencode`、`agent-tool`）、租约续期、`standby` 待机表情覆盖及每 5 秒底部标签刷新（`1–13`）。
   - `hw-monitor`（规划中）：面向硬件监控固件的高频（`1–2 Hz`）CPU/GPU/内存/温度/网速数据流推送。
3. **数据采集器（`IMetricCollector`）**：活动 IPv4 与上下行网速、CPU/GPU 占用率与温度（无提权时优雅降级）、带缓存与退避策略的天气 API 及平台粉丝数采集。
4. **蜂鸣器事件联动引擎**：在 Agent 状态跳变（如进入等待确认、任务完成、执行失败）时自动触发 `0x57 BUZZER_PLAY` 音效，并受本地夜间静音时段约束。
5. **本地桥接（`127.0.0.1:17307`）**：向 `peekbit-studio` 提供配置读写、UFW1 互斥透传与全自动 `.ufs2` 跨 Bootloader 烧录服务。
6. **极简系统托盘**：仅保留原生右键菜单（连接状态、当前活动状态、亮度/皮肤快捷调节、暂停监测、立即校时、「打开 PeekBit Studio」、退出）。

## 资源与可靠性指标

- **常驻内存**：目标 `<= 30 MB`（`.NET 10` 精简/NativeAOT）或 `<= 15 MB`（`Rust`）。
- **空闲 CPU 占用**：平均 `< 0.5%`。
- **长期稳定性**：连续 10 次以上 USB 热插拔与系统休眠唤醒后无句柄泄漏、无串口死锁并自动恢复推送。

## 明确不做（Non-Goals）

- 不内置复杂桌面设置窗口、像素画布编辑器或 TTF/GIF 转码器（统一由 `peekbit-studio` 承担）。
- 不承担云端社区托管或用户账号体系。
