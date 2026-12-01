# SPEC.md — peekbit-daemon

## 技术栈与运行定位

- **开发语言与框架**：`Rust + Tauri v2`（纯 Rust 后台常驻守护 + 按需创建/关闭即销毁的 Tauri v2 React/Tailwind 设置窗，支持独立运行，不强依赖浏览器打开）。
- **视觉定位**：纯系统托盘 + **Windows 11 Mica 云母浅色极简风轻量设置窗**（`window-vibrancy` 融合标题栏 + 半透明纯白圆角卡片，延续 `peekbit-studio/docs/DESIGN_SYSTEM.md` 品牌家族感）。

## 核心功能范围

1. **USB 守护与自动连接**：按 `VID=0x36B7 / PID=0xFF10,0xFF11` 与 `UID` 自动识别 PeekBit 设备，支持开机自启、插拔与 Windows 休眠唤醒自动重连、心跳维持与 RTC 自动校时。
2. **外部 `Agent_Status_Runtime` v0.3 消费与仲裁（Agent Group v2）**：
   - 自动发现 `%APPDATA%\AgentStatusRuntime\private\connection.json` 并通过 Bearer Token 订阅 `/v3/events` SSE。
   - 握手时直接从 `40 B` `0x20 GET_CAPS` 读取租约上下限、默认续期间隔与状态掩码（无需额外请求 `0x24`）。
   - 解释会话状态并通过 `0x60 STATUS_SET` v2（`22 B` 核心头 + `4*count B` 动作 ID + TLV `0x01..0x05`）实时下发 `1..16 B` 可打印 ASCII `source_label`（省略时设备端兜底显示 `"SRC UNKNOWN"`）、来源圆点色、胶囊底字色、提示条色与状态主字单/渐变色；支持多会话仲裁、续约原位热更新样式与动作、`maxDisplaySeconds`，以及发送 `state=9 STANDBY`（不携带任何 TLV、`agent_instance_id=0`）待机覆盖。
3. **外部 PC 性能适配器与系统采集器**：
   - `IHardwareMetricsAdapter`：对接 `LibreHardwareMonitor`（`http://127.0.0.1:8085/data.json`）、`AIDA64` 共享内存（`AIDA64_SensorValues`）及通用本地 JSON API（零内核驱动，软件未开时优雅降级）。
   - 系统/在线数据：活动 IPv4、上下行网速、天气 API（带缓存与退避）、粉丝数与最多 5 个自定义 ASCII 槽，按每 5 秒刷新 `clock-agent` 底部标签，未来兼容 `hw-monitor` 高频推送（`1–2 Hz`）。
4. **独立轻量设置与开关控制（脱离 Studio 可用）**：
   - 覆盖设备连接/开机自启/自动校时开关、默认亮度与夜间分时亮度开关、数字皮肤/切换动画/屏幕方向/分钟表情/开机音开关、蜂鸣静音与夜间静音时段、Agent 来源开关与 `Agent_Status_Runtime` 连接检测、PC 性能数据源选择与检测向导、底部标签开关/顺序，以及本地 `.ufs2` 一键应急刷入与救砖恢复。
5. **蜂鸣器事件联动引擎**：在 Agent 状态跳变（等待确认、完成、失败）时触发 `0x57 BUZZER_PLAY`，受本地夜间静音时段约束。
6. **本地桥接（`127.0.0.1:17307`）**：向 `peekbit-studio` 提供配对鉴权、配置读写、UFW1 互斥透传（`0x71–0x73` 暂停轮询）与 `.ufs2` 托管烧录进度推送。

## 资源与可靠性指标

- **常驻内存**：托盘纯 Rust 后台目标 `<= 20 MB`（设置窗关闭即销毁 WebView2 实例，不保留隐藏渲染进程）。
- **安装包体积**：目标 `<= 10 MB`（复用系统 WebView2）。
- **空闲 CPU 占用**：平均 `< 0.5%`。
- **长期稳定性**：连续 10 次以上 USB 热插拔与休眠唤醒后无句柄泄漏、无串口死锁并自动恢复推送。

## 明确不做（Non-Goals）

- 不内置像素级数字/卡片/状态渐变配色编辑器、TTF 字库点阵工坊、32 槽 GIF 转码工坊或蜂鸣器多轨编曲台（统一由 `peekbit-studio` 承担）。
- 不自建 Agent Hook / Named Pipe 服务端或内核驱动硬件传感器采样器。
- 不承担云端社区托管、用户账号体系、`.nvtheme` 历史兼容或明文 `.ufw` 支持。
