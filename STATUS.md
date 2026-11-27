# STATUS.md — peekbit-daemon

> 本文件保持精简（不超过 80 行）；已完成的历史阶段归档至 `docs/archive/`。

## 当前状态（2026-11-28）

- **所处阶段**：M1 工程初始化前（已完成技术栈拍板、外部数据源边界收敛与固件 Agent Group v2 对齐）。
- **已冻结选型**：`C# / .NET 10`、支持脱离 Studio 独立运行（托盘 + 浅色极简风轻量开关设置窗）、接入 `Agent_Status_Runtime` v0.3 SSE 与外部 PC 监控软件（LHM / AIDA64 / 通用 JSON HTTP）、纯净 `.ufs2`，对齐固件 Agent Group v2（`features=0x00003FFF`、`40 B GET_CAPS`、`0x60` TLV `0x01..0x05`、`Domain 0 schema 13`，已退役 `0x3D/0x3E`）。

## 启动 M1 前待确认项

1. 评审通过 `peekbit-studio/docs/DESIGN_SYSTEM.md` 中的浅色极简视觉基调（确保 Daemon 轻量设置窗与 Studio 保持同一家族审美）。
2. 明确外部 PC 监控（LibreHardwareMonitor / AIDA64）字段映射默认模板。

## 后续里程碑

- **M1**：初始化 `.NET 10` 解决方案；实现 USB 自动连接/RTC 校时、`Agent_Status_Runtime` v0.3 SSE 客户端、Local Bridge（`127.0.0.1:17307`）、`.ufs2` 托管烧录/救砖引擎与极简系统托盘。
- **M2**：落地浅色极简风原生轻量开关设置窗，实现脱离浏览器的基础调节能力。
- **M3**：补齐 LHM / AIDA64 / 通用 JSON 适配器、天气/粉丝采集与蜂鸣器状态事件联动，完成安装包与长稳回归。
