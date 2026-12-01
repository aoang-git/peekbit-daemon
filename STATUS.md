# STATUS.md — peekbit-daemon

> 本文件保持精简（不超过 80 行）；已完成的历史阶段归档至 `docs/archive/`。

## 当前状态（2026-12-02）

- **所处阶段**：M1/M2 核心本地控制已完成（`Rust + Tauri v2` Win11 Mica 托盘守护、UFW1 基础连接/自动重连/手动断开锁存/连接提示音、固件能力画像自动识别与切换、显示页自动回读与实时亮度预览写入、离线/在线双套底部标签接管与全量本机+在线采集器均已实机验收通过）。
- **已冻结选型（ADR-013）**：`Rust + Tauri v2`（纯 Rust 后台常驻 `<= 20 MB` + 关闭即销毁 WebView2 的 Win11 Mica 浅色极简设置窗）、接入 `Agent_Status_Runtime` v0.3 SSE 与外部 PC 监控软件（LHM / AIDA64 / 通用 JSON HTTP）、纯净 `.ufs2`，对齐固件 Agent Group v2（`features=0x00003FFF`、`40 B GET_CAPS`、`0x60` TLV `0x01..0x05`、`Domain 0 schema 13`）。

## 启动 M1 前待完成项

1. ~~本机安装 Rust 工具链与 MSVC C++ Build Tools~~（已就绪：`rustc 1.100.1` + `VS 2022 BuildTools` + `Node v22.23.0` + `WebView2 158.0`）。
2. 明确外部 PC 监控（LibreHardwareMonitor / AIDA64）字段映射默认模板。

## 后续里程碑

- **M1**：初始化 `Rust + Tauri v2` 工程骨架；实现 USB 自动连接/RTC 校时、UFW1/UFS2 协议与烧录引擎、`Agent_Status_Runtime` v0.3 SSE 消费与多 Agent 仲裁、Local Bridge（`127.0.0.1:17307`）与极简系统托盘。
- **M2**：按 Win11 Mica 视觉稿落地 6 模块轻量开关设置窗（关闭窗口销毁 WebView2），实现脱离浏览器的基础调节能力。
- **M3**：补齐 LHM / AIDA64 / 通用 JSON 适配器、天气/粉丝采集与蜂鸣器状态事件联动，完成安装包与长稳回归。
