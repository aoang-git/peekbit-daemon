# peekbit-daemon

面向 PeekBit 全系列硬件（`bar-279`、`mini-169` 等）的 `Rust + Tauri v2` 轻量化常驻后台与系统托盘伴侣，支持脱离 `peekbit-studio` 独立运行，也可作为本地桥接代理与网页端无缝协同。

## 核心职责

- **USB 设备守护**：开机自启、按 VID/PID/UID 自动识别连接、插拔与系统休眠唤醒自动重连、会话心跳保活与自动 RTC 校时。
- **Agent 状态联动**：作为只读 SSE 客户端接入外部 [`Agent_Status_Runtime`](../../Agent_Status_Runtime/README.md) v0.3，完成状态解释、多会话仲裁、租约续期与待机覆盖，并通过 Agent Group v2（`0x20 GET_CAPS` 40 B 握手、`0x60 STATUS_SET` `22 B + TLV 0x01..0x05`）实时下发来源名与状态页视觉配色。
- **外部 PC 性能与在线标签**：通过 `IHardwareMetricsAdapter` 对接 LibreHardwareMonitor HTTP / AIDA64 共享内存 / 通用 JSON HTTP（无内核驱动），并采集活动 IP/网速、天气与粉丝数，支持蜂鸣器状态事件联动。
- **独立轻量控制面板**：提供浅色极简风原生快捷设置窗，覆盖开关类与基础参数调节，以及本地 `.ufs2` 应急刷入/救砖；深层像素配色、字库/GIF 工坊与社区功能由 `peekbit-studio` 承担。
- **本地桥接（`127.0.0.1:17307`）**：向 `peekbit-studio` 网页端代理 UFW1 帧、`.ufs2` 托管烧录、Agent 摘要与后台配置读写，消除 COM 口独占冲突。

## 发布与自动更新

- `tauri-plugin-updater` 从 `https://peekbit.aoangen.top/updates/daemon/latest.json` 检查更新；客户端启动时检查一次，托盘/设置窗可手动触发。
- 发布由 tag 驱动：同步三处版本号 → push `main` → push `vMAJOR.MINOR.PATCH` tag；GitHub Actions 完成测试、NSIS 构建、minisign 签名、GitHub Release 与服务器分发。
- 发布步骤、Secrets 与已知坑见 [`../peekbit-spec/docs/RELEASE_AND_UPDATE.md`](../peekbit-spec/docs/RELEASE_AND_UPDATE.md)。

> 跨仓库协议、板卡清单与黄金测试向量位于 [`../peekbit-spec/`](../peekbit-spec/README.md)。
