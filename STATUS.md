# STATUS.md — peekbit-daemon

> 本文件保持精简（不超过 80 行）；已完成里程碑归档至 `docs/archive/`。

## 当前状态（2026-11-27）

- **所处阶段**：脚手架前准备阶段（已完成中文目录骨架、治理文档与跨仓契约引用）。
- **代码状态**：尚未初始化具体构建工程与源码；契约对齐 `peekbit-spec v1.0-draft`。

## 启动 M1 前待拍板项

1. 确定后台开发语言：**C# / .NET 10**（快速复用 `UFW1`/`Ufw.Link`/`StatusIngress` + `LibreHardwareMonitorLib` 温度采集）还是 **Rust**（极致轻量 + Win/macOS/Linux 原生统一）。
2. 确定 `plugins/` 中 Claude Code、Cursor、OpenCode 采集器的开发优先级。

## 后续里程碑

- **M1**：USB 设备守护、自动连接/RTC 校时、Named Pipe/HTTP 上报、Codex 示例插件、IP/网速采集、极简托盘与 Local Bridge（`127.0.0.1:17307`）。
- **M3**：CPU/GPU 温度采集、天气/粉丝采集、蜂鸣器状态事件联动及 Claude/Cursor/OpenCode 插件补齐。
