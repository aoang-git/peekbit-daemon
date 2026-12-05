# STATUS.md — peekbit-daemon

> 本文件保持精简（不超过 80 行）；已完成的历史阶段归档至 `docs/archive/`。

## 当前状态（2026-12-06）

- **所处阶段**：M1/M2 已完成；M3 适配器与联动已落地；v0.1.4 已通过完整自动更新链路发布，并在上位机完成 0.1.2 → 0.1.4 实机安装验证。
- **技术栈（ADR-013）**：`Rust + Tauri v2`（纯 Rust 后台常驻 `<= 20 MB` + 关闭即销毁 WebView2 的 Win11 Mica 浅色极简设置窗），接入 `Agent_Status_Runtime` v0.3 SSE 与外部 PC 监控（LHM / AIDA64 / 通用 JSON HTTP），纯净 `.ufs2`，对齐固件 Agent Group v2（`features=0x00003FFF`、`40 B GET_CAPS`、`0x60` TLV `0x01..0x05`、`Domain 0 schema 13`）。
- **自动更新**：`tauri-plugin-updater` 主源 `https://peekbit.aoangen.top/updates/daemon/latest.json`；tag `v*` 触发 GitHub Actions（Windows Runner）完成测试、NSIS 构建、minisign 签名、GitHub Release 与服务器分发；客户端启动时检查一次，托盘/设置窗可手动触发。
- **发布状态**：v0.1.4 已上线；`latest.json` 60 秒缓存；`releases/*` 为 1 年 immutable，同版本号禁止重发。

## 工程基线

- 本机已就绪：`rustc 1.100.1` + `VS 2022 BuildTools` + `Node v22.23.0` + `WebView2 158.0`。
- 外部 PC 监控（LibreHardwareMonitor / AIDA64）字段映射默认模板已落地。

## 后续里程碑

- **M3 收尾**：长稳回归；多语言（中/英 i18n）适配（见 `../BACKLOG.md`）。
- **发布运维**：确认签名私钥已离线备份、清理服务器旧 CI 私钥文件、旧版本保留策略（见 `../peekbit-spec/docs/RELEASE_AND_UPDATE.md`）。
