# AGENTS.md — peekbit-daemon

PeekBit `Rust + Tauri v2` 轻量化常驻后台服务。跨仓契约位于 `../peekbit-spec/`。

**本项目暂未正式发布，无老用户，效率/功能易用性的考虑优先于兼容性，注意到的细节可以在任何时候提出修改建议，不需要因为历史包袱而选择补丁方式实现——这个要求只要存在则有效**

## 边界规则

### Always（必做）

- 面向用户的解释性内容（`README.md`、`AGENTS.md`、规格文档、代码注释及日志/托盘/设置窗提示）统一使用中文；代码标识符、协议字段名与 JSON 键保持英文。
- Local Bridge 严格仅监听 `127.0.0.1:17307`，校验 `Origin` 白名单、返回 `Access-Control-Allow-Private-Network: true`，除 `/health` 与 `/pair` 外强制校验 `X-PeekBit-Token`。
- 依据 `(boardId, appId, caps)` 与 Bootloader `HELLO/UFS2_INFO` 动态适配硬件与管线，禁止写死单一屏幕或容量参数。
- 配置文件读写严格对照 `../peekbit-spec/schemas/daemon-config.schema.json`，协议帧通过 `../peekbit-spec/vectors/PROTOCOL_VECTORS.json`。
- **发布**：同步 `package.json` / `src-tauri/tauri.conf.json` / `src-tauri/Cargo.toml` 版本后，push `main` 再推 `vMAJOR.MINOR.PATCH` tag；同一版本号禁止重发；Tauri 签名私钥仅存 GitHub Secrets 与离线备份，禁止入库。详见 `../peekbit-spec/docs/RELEASE_AND_UPDATE.md`。
- `Agent_Status_Runtime` 与外部 PC 监控软件（LHM / AIDA64）未启动或超时时必须优雅降级，严禁阻塞启动或弹窗报错卡死。
- 所有串口与 HTTP 请求带有限超时；`0x71–0x73` 资源写入与 `.ufs2` 烧录期间自动独占串口并暂停轮询。

### Ask First（改动前先确认）

- 引入内核驱动级依赖、强制管理员 UAC 提权或新增本地监听端口。
- 变更 `daemon-config.schema.json` 或 `LOCAL_BRIDGE_API.md` 接口契约。

### Never（严禁）

- 引入 Electron、在托盘常驻隐藏 WebView2 渲染进程（设置窗关闭后必须销毁 WebView2 实例），或将像素配色/渐变、TTF 字库工坊、32 槽 GIF 工坊、蜂鸣编曲等重型创作器塞入后台。
- 将 Local Bridge 绑定到 `0.0.0.0` 或对外网网卡暴露。
- 把用户 Prompt、项目路径或工具输入输出透传发送给设备 MCU，或在本仓包含签名私钥/明文 `.ufw` 支持。

## 校验命令

- 构建、静态检查与测试：`npm run build` + `cargo test --manifest-path src-tauri/Cargo.toml`。

## 按需阅读索引（仅在触及对应领域时读取）

- 硬件板卡清单 -> `../peekbit-spec/contracts/HARDWARE_BOARDS.md`
- UFW1 与 UFS2 协议 -> `../peekbit-spec/contracts/UFW1_PROTOCOL.md`
- 本地桥接 API -> `../peekbit-spec/contracts/LOCAL_BRIDGE_API.md`
- 外部 Agent Runtime 与 PC 监控接入规范 -> `../peekbit-spec/contracts/AGENT_INGRESS_SPEC.md`
- 浅色极简视觉基调 -> `../peekbit-studio/docs/DESIGN_SYSTEM.md`
- 跨仓开发规范 -> `../peekbit-spec/docs/DEV_STANDARDS.md`

## Gotchas（踩坑提示）

- **串口并发争抢**：当 `WS /api/v1/device/ufw1` 处于资源上传或 `.ufs2` 烧录期间，必须暂停 5 s 在线标签轮询与周期状态查询。
- **UFW1 帧定界**：握手或超时重试前先清陈旧 RX 并前置 `0x00`。
- **优雅退出**：退出或系统休眠前尝试发一次短超时 `STATUS_CLEAR`，但设备安全退回仍须依赖 MCU 本地租约超时。
