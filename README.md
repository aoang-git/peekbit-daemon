# peekbit-daemon

面向 PeekBit 全系列硬件（`bar-279`、`mini-169` 等）的轻量化常驻后台服务与系统托盘伴侣。

## 核心职责

- **USB 设备守护**：开机自启、按 VID/PID/UID 自动识别连接、插拔与系统休眠唤醒自动重连、会话心跳保活。
- **RTC 自动校时**：握手即校时，并配合定时与休眠唤醒自动补校。
- **Agent 监测与仲裁**：兼容 Named Pipe（`SglAgentStatusHost.Ingress.v1`）与本地 HTTP 上报，执行多实例优先级仲裁、租约续期、待机覆盖，并提供各 Agent 采集插件。
- **多固件数据管线与采集器**：按当前设备 `appId` 自动切换数据管线（`clock-agent` / `hw-monitor`），采集 IP/网速、CPU/GPU 占用与温度、天气、粉丝数，并执行蜂鸣器事件联动提示。
- **本地桥接（`127.0.0.1:17307`）**：向 `peekbit-studio` 网页端代理 UFW1 帧、`.ufs2` 无感烧录与后台配置读写，彻底消除 COM 口独占冲突。

> 跨仓库协议与黄金测试向量位于 [`../peekbit-spec/`](../peekbit-spec/README.md)。
