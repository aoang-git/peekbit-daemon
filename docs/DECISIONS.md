# 设计决策记录 — peekbit-daemon

跨仓库通用架构决策见 [`../peekbit-spec/docs/DECISIONS.md`](../peekbit-spec/docs/DECISIONS.md)。

## 本仓局部决策

- **Rust + Tauri v2 + 独立运行能力（ADR-013）**：纯 Rust 后台常驻系统托盘（目标内存 `<= 20 MB`），附带按需创建、关闭即销毁 WebView2 的 Windows 11 Mica 云母浅色极简轻量设置窗（仅承载开关类与基础参数调节、外部数据源检测及本地 `.ufs2` 应急刷入）；复杂像素创作与工坊留在 `peekbit-studio`。
- **外部化传感器与 Agent 消费**：通过 HTTP/SSE 只读订阅 `Agent_Status_Runtime` v0.3；PC 硬件监控通过 LibreHardwareMonitor HTTP / AIDA64 共享内存 / 通用 JSON HTTP 接入，绝不捆绑 `WinRing0` 等内核驱动，外部软件未运行时自动优雅降级。
- **无历史包袱**：移除旧 `SglAgentStatusHost.Ingress.v1` Named Pipe 与自建插件目录，专注官方正式版体验。
