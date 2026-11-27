# 设计决策记录 — peekbit-daemon

跨仓库通用架构决策见 [`../peekbit-spec/docs/DECISIONS.md`](../peekbit-spec/docs/DECISIONS.md)。

## 本仓局部决策

- **纯托盘无重 UI**：后台仅提供极简原生系统托盘菜单；点击「详细设置」直接打开浏览器中的 `peekbit-studio` 并通过 Local Bridge 读写后台配置。
- **传感器无权限优雅降级**：硬件温度采集禁止要求后台开机必须以管理员 UAC 提权运行；无传感器权限时自动降级为仅上报基础 CPU 占用与网络指标。
