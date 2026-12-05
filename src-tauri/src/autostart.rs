//! Windows 开机自动启动管理（HKCU\Software\Microsoft\Windows\CurrentVersion\Run）
//!
//! 特点：
//! - 仅操作当前用户注册表，无需管理员权限（无 UAC 弹窗）；
//! - 自启命令行附带 `--silent`，登录后静默常驻系统托盘，不主动弹出设置窗。

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "windows")]
use std::process::Command;

#[cfg(target_os = "windows")]
use tracing::{info, warn};

#[cfg(target_os = "windows")]
const RUN_REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const RUN_VALUE_NAME: &str = "PeekBitDaemon";
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 判断当前进程是否以静默模式（`--silent`）启动
pub fn is_silent_launch() -> bool {
    std::env::args().any(|a| a == "--silent")
}

/// 将 Windows 当前用户开机自启项与 `enabled` 同步
#[cfg(target_os = "windows")]
pub fn sync_autostart(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe()
            .map_err(|e| format!("无法获取当前程序路径: {e}"))?;
        let exe_str = exe.to_string_lossy();
        let command_value = format!("\"{exe_str}\" --silent");

        let output = Command::new("reg")
            .args([
                "add",
                RUN_REG_KEY,
                "/v",
                RUN_VALUE_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &command_value,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("调用 reg.exe 写入开机自启失败: {e}"))?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!("启用开机自启失败: {err}"));
        }
        info!("已启用 Windows 开机自动启动: {}", command_value);
        Ok(())
    } else {
        let output = Command::new("reg")
            .args(["delete", RUN_REG_KEY, "/v", RUN_VALUE_NAME, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("调用 reg.exe 移除开机自启失败: {e}"))?;

        if !output.status.success() {
            // 若原本就不存在该启动项，reg delete 返回非 0，属于正常幂等情况
            let combined = format!(
                "{} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let exists = query_autostart_enabled();
            if exists {
                warn!("移除开机自启失败: {}", combined.trim());
                return Err(format!("关闭开机自启失败: {}", combined.trim()));
            }
        }
        info!("已关闭 Windows 开机自动启动");
        Ok(())
    }
}

#[cfg(target_os = "windows")]
pub fn query_autostart_enabled() -> bool {
    Command::new("reg")
        .args(["query", RUN_REG_KEY, "/v", RUN_VALUE_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(not(target_os = "windows"))]
pub fn sync_autostart(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn query_autostart_enabled() -> bool {
    false
}
