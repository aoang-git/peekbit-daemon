# AGENTS.md — peekbit-daemon

PeekBit 轻量化常驻后台服务。跨仓契约位于 `../peekbit-spec/`。

## 边界规则

### Always（必做）
- 面向用户的解释性内容（`README.md`、`AGENTS.md`、规格文档、代码注释及日志/托盘提示）统一使用中文；代码标识符、协议字段名与 JSON 键保持英文。
- Local Bridge 严格仅监听 `127.0.0.1:17307`，校验 `Origin` 白名单、返回 `Access-Control-Allow-Private-Network: true`，写操作强制校验 `X-PeekBit-Token`。
- 依据 `(boardId, appId, caps)` 动态选择后台数据管线，禁止写死单一硬件或固件。
- 配置文件读写必须对照 `../peekbit-spec/schemas/daemon-config.schema.json`，协议帧必须通过 `../peekbit-spec/vectors/PROTOCOL_VECTORS.json`。
- 硬件温度传感器无权限或采集失败时必须优雅降级（保留 CPU 占用率与网速推送，严禁导致后台启动失败）。
- 所有串口、命名管道与 HTTP 请求必须带有限超时；`0x71–0x73` 资源写入期间自动暂停后台轮询。

### Ask First（改动前先确认）
- 最终锁定后台开发语言（`.NET 10` 极简托盘服务 vs `Rust`）。
- 引入内核驱动级依赖、强制管理员提权或新增本地监听端口。

### Never（严禁）
- 引入 Electron、WebView2、WPF 或任何重型桌面 GUI 运行时。
- 将 Local Bridge 或 Agent HTTP 入口绑定到 `0.0.0.0` 或对外网网卡暴露。
- 把用户 Prompt、项目路径或工具输入输出透传发送给设备 MCU。

## 校验命令

- 构建、静态检查与测试：`TBD`（M1 初始化工程后接入 `dotnet test` 或 `cargo test && cargo clippy -- -D warnings`）。

## 按需阅读索引（仅在触及对应领域时读取）

- 硬件板卡清单 -> `../peekbit-spec/contracts/HARDWARE_BOARDS.md`
- UFW1 与 UFS2 协议 -> `../peekbit-spec/contracts/UFW1_PROTOCOL.md`
- 本地桥接 API -> `../peekbit-spec/contracts/LOCAL_BRIDGE_API.md`
- Agent 状态上报规范 -> `../peekbit-spec/contracts/AGENT_INGRESS_SPEC.md`
- 跨仓开发规范 -> `../peekbit-spec/docs/DEV_STANDARDS.md`

## Gotchas（踩坑提示）

- **串口并发争抢**：当 `WS /api/v1/device/ufw1` 处于资源上传或 `.ufs2` 烧录期间，必须暂停 5 s 在线标签轮询与周期状态查询。
- **UFW1 帧定界**：握手或超时重试前先清陈旧 RX 并前置 `0x00`。
- **优雅退出**：退出或系统休眠前尝试发一次短超时 `STATUS_CLEAR`，但设备安全退回仍须依赖 MCU 本地租约超时。
