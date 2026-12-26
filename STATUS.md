# STATUS.md — peekbit-daemon

> 本文件保持精简（不超过 80 行）；已完成的历史阶段归档至 `docs/archive/`。

## 当前状态（2026-12-26）

- **所处阶段**：M1/M2/M3 已落地；外部 Agent 自主上报闭环（ADR-016）已完成前后端验证，当前版本 `v0.2.1` 完成 AI 状态页交互与视觉精修（扩展状态按需展开、外部插件接入指引独立折叠含通用自动发现提示词与示例仓库入口、来源选择记忆、全局配置状态文案与轻量接管提示、来源卡片层级与参数网格优化）。
- **外部 Agent 自主上报与状态自动发现（2026-12-26，ADR-016 / v0.2.0）**：
  - 将「管理来源」拆分为「本地自动监测（`local`）」与「外部自主上报（`external`）」，卡片详情取消 4 段模式切换，改为独立启停开关；左侧导航栏「Agent」更名为「AI状态」，「提醒」移至「标签」下方；
  - 「全局配置」明确仅接管本地监测来源；外部来源默认预置 5 种基础状态，支持自由启停与扩展自定义状态（绑定 `active` / `attention` / `terminal` / `terminal_error` 行为角色），独立于本地监控服务开关与连接状态；
  - `127.0.0.1:17307` 开放 `POST /v1/agent/register`、`POST /v1/agent/report`（支持 `fallback` 无缝降级与被动发现）、`POST /v1/agent/clear`、`GET /v1/agent/sources`（拒绝非空 `Origin` 防止网页跨站）；UI 支持一键收编外部来源（含插件声明扩展态）、状态栏自动发现扩展状态单选/全部一键添加、常用扩展态快捷预设、复制 AI 接入提示词与一键模拟上报/退场；
  - 同步修复 Runtime `tool_activity` 状态映射与顶层 `origin` 通道过滤，兼容无感迁移旧 `config.json` 与 `workspace_history.json`。
- **技术栈（ADR-013）**：`Rust + Tauri v2`（纯 Rust 后台常驻 `<= 20 MB` + 关闭即销毁 WebView2 的 Win11 Mica 浅色极简设置窗），接入 `Agent_Status_Runtime` v0.3 SSE 与外部 PC 监控（LHM / AIDA64 / 通用 JSON HTTP），纯净 `.ufs2`，对齐固件 Agent Group v2（`features=0x00003FFF`、`40 B GET_CAPS`、`0x60` TLV `0x01..0x05`、`Domain 0 schema 13`）。
- **自动更新**：`tauri-plugin-updater` 主源 `https://peekbit.aoangen.top/updates/daemon/latest.json`；tag `v*` 触发 GitHub Actions（Windows Runner）完成测试、NSIS 构建、minisign 签名、GitHub Release 与服务器分发；客户端启动时检查一次，托盘/设置窗可手动触发。
- **发布状态**：v0.1.4 已上线；`latest.json` 60 秒缓存；`releases/*` 为 1 年 immutable，同版本号禁止重发。

## 工程基线

- 本机已就绪：`rustc 1.100.1` + `VS 2022 BuildTools` + `Node v22.23.0` + `WebView2 158.0`。
- 外部 PC 监控（LibreHardwareMonitor / AIDA64）字段映射默认模板已落地。

## 后续里程碑

- **M3 收尾**：长稳回归；多语言（中/英 i18n）适配（见 `../BACKLOG.md`）。
- **发布运维**：确认签名私钥已离线备份、清理服务器旧 CI 私钥文件、旧版本保留策略（见 `../peekbit-spec/docs/RELEASE_AND_UPDATE.md`）。
