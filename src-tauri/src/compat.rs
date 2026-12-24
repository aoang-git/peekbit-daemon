//! 本地固件能力体检引擎（0 网络依赖）
//!
//! 原则：用 64 位能力位判断“功能满不满足”，用 buildVer 判断“有无新版本”，
//! 用 profile/appId 判断“固件形态”。

use serde::Serialize;

use crate::device::ConnectedDeviceSnapshot;
use crate::protocol::ufw1::{
    FEATURE_AGENT_GROUP_V2, FEATURE_BOTTOM_CANVAS, FEATURE_BOTTOM_CANVAS_FLASH_PERSIST,
    FEATURE_OFFLINE_DIM, FEATURE_PERSIST_TAGS, FEATURE_SGPK3_SFNT2,
    FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM,
};
use crate::tray::STUDIO_URL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequirementSeverity {
    Required,
    Recommended,
}

struct FeatureRequirement {
    bit: u32,
    severity: RequirementSeverity,
    code: &'static str,
    label: &'static str,
}

/// Clock + Agent 固件家族所需能力清单（新能力只需在此追加 1 行）
const CLOCK_AGENT_REQUIREMENTS: &[FeatureRequirement] = &[
    FeatureRequirement {
        bit: FEATURE_SGPK3_SFNT2,
        severity: RequirementSeverity::Required,
        code: "sgpk3_sfnt2",
        label: "资源包与双槽字体协议 (SGPK v3 / SFNT v2)",
    },
    FeatureRequirement {
        bit: FEATURE_AGENT_GROUP_V2,
        severity: RequirementSeverity::Required,
        code: "agent_group_v2",
        label: "Agent Group v2 实时状态控制协议",
    },
    FeatureRequirement {
        bit: FEATURE_PERSIST_TAGS,
        severity: RequirementSeverity::Recommended,
        code: "persist_tags",
        label: "离线持久化自定义标签",
    },
    FeatureRequirement {
        bit: FEATURE_UTF8_CHARSET_AND_AGENT_CUSTOM,
        severity: RequirementSeverity::Recommended,
        code: "utf8_charset_agent_custom",
        label: "UTF-8 胶囊与自定义 Agent 标题/胶囊",
    },
    FeatureRequirement {
        bit: FEATURE_OFFLINE_DIM,
        severity: RequirementSeverity::Recommended,
        code: "offline_dim",
        label: "断联自动降亮 / 息屏",
    },
    FeatureRequirement {
        bit: FEATURE_BOTTOM_CANVAS,
        severity: RequirementSeverity::Recommended,
        code: "bottom_canvas",
        label: "底栏任意字符像素渲染（脱离本地字库）",
    },
    FeatureRequirement {
        bit: FEATURE_BOTTOM_CANVAS_FLASH_PERSIST,
        severity: RequirementSeverity::Recommended,
        code: "bottom_canvas_flash_persist",
        label: "离线底栏全字符 / Emoji Flash 持久画布",
    },
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MissingFeatureItem {
    pub code: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirmwareCompatibilityReport {
    /// "disconnected" | "bootloader" | "ok" | "partial" | "incompatible"
    pub status: String,
    pub board_id: String,
    pub detected_app_id: Option<String>,
    pub installed_version: Option<String>,
    pub supports_offline_dim: bool,
    pub supports_bottom_canvas: bool,
    pub supports_offline_canvas_persist: bool,
    pub bottom_canvas_max_bytes: u16,
    pub missing_required: Vec<MissingFeatureItem>,
    pub missing_recommended: Vec<MissingFeatureItem>,
    pub studio_upgrade_url: String,
}

impl Default for FirmwareCompatibilityReport {
    fn default() -> Self {
        Self {
            status: "disconnected".to_string(),
            board_id: "bar-279".to_string(),
            detected_app_id: None,
            installed_version: None,
            supports_offline_dim: true,
            supports_bottom_canvas: false,
            supports_offline_canvas_persist: false,
            bottom_canvas_max_bytes: 0,
            missing_required: Vec::new(),
            missing_recommended: Vec::new(),
            studio_upgrade_url: build_studio_upgrade_url("bar-279", None),
        }
    }
}

pub fn build_studio_upgrade_url(board_id: &str, app_id: Option<&str>) -> String {
    let base = STUDIO_URL.trim_end_matches('/');
    match app_id {
        Some(app) if !app.is_empty() => {
            format!("{base}/?board={board_id}&app={app}&intent=upgrade")
        }
        _ => format!("{base}/?board={board_id}&intent=upgrade"),
    }
}

pub fn format_u32_version(ver: u32) -> String {
    let major = (ver >> 16) & 0xFF;
    let minor = (ver >> 8) & 0xFF;
    let patch = ver & 0xFF;
    format!("v{major}.{minor}.{patch}")
}

pub fn evaluate_firmware_compatibility(
    snap: Option<&ConnectedDeviceSnapshot>,
) -> FirmwareCompatibilityReport {
    let Some(dev) = snap else {
        return FirmwareCompatibilityReport::default();
    };

    let board_id = dev.board_id.clone();
    let app_id = dev.detected_app_id.clone();
    let installed_ver = if dev.installed_build_ver != 0 {
        Some(format_u32_version(dev.installed_build_ver))
    } else {
        None
    };
    let upgrade_url = build_studio_upgrade_url(&board_id, app_id.as_deref());

    if dev.mode == "boot" {
        return FirmwareCompatibilityReport {
            status: "bootloader".to_string(),
            board_id,
            detected_app_id: app_id,
            installed_version: installed_ver,
            supports_offline_dim: false,
            supports_bottom_canvas: false,
            supports_offline_canvas_persist: false,
            bottom_canvas_max_bytes: 0,
            missing_required: Vec::new(),
            missing_recommended: Vec::new(),
            studio_upgrade_url: upgrade_url,
        };
    }

    let Some(ref caps) = dev.caps else {
        return FirmwareCompatibilityReport {
            status: "incompatible".to_string(),
            board_id,
            detected_app_id: app_id,
            installed_version: installed_ver,
            supports_offline_dim: false,
            supports_bottom_canvas: false,
            supports_offline_canvas_persist: false,
            bottom_canvas_max_bytes: 0,
            missing_required: vec![MissingFeatureItem {
                code: "get_caps".to_string(),
                label: "基础能力协商接口 (GET_CAPS)".to_string(),
            }],
            missing_recommended: Vec::new(),
            studio_upgrade_url: upgrade_url,
        };
    };

    let features_lo = caps.features;
    let supports_offline_dim = (features_lo & FEATURE_OFFLINE_DIM) != 0;
    let supports_bottom_canvas =
        (features_lo & FEATURE_BOTTOM_CANVAS) != 0 && caps.bottom_canvas_max_bytes >= 512;
    let supports_offline_canvas_persist =
        supports_bottom_canvas && (features_lo & FEATURE_BOTTOM_CANVAS_FLASH_PERSIST) != 0;

    let mut missing_required = Vec::new();
    let mut missing_recommended = Vec::new();

    if dev.detected_profile != "hw-monitor" {
        for req in CLOCK_AGENT_REQUIREMENTS {
            if (features_lo & req.bit) == 0 {
                let item = MissingFeatureItem {
                    code: req.code.to_string(),
                    label: req.label.to_string(),
                };
                match req.severity {
                    RequirementSeverity::Required => missing_required.push(item),
                    RequirementSeverity::Recommended => missing_recommended.push(item),
                }
            }
        }
    }

    let status = if !missing_required.is_empty() {
        "incompatible"
    } else if !missing_recommended.is_empty() {
        "partial"
    } else {
        "ok"
    };

    FirmwareCompatibilityReport {
        status: status.to_string(),
        board_id,
        detected_app_id: app_id,
        installed_version: installed_ver,
        supports_offline_dim,
        supports_bottom_canvas,
        supports_offline_canvas_persist,
        bottom_canvas_max_bytes: caps.bottom_canvas_max_bytes,
        missing_required,
        missing_recommended,
        studio_upgrade_url: upgrade_url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ufw1::DeviceCaps;

    fn make_snap(features: u32, canvas_bytes: u16) -> ConnectedDeviceSnapshot {
        ConnectedDeviceSnapshot {
            port_name: "COM5".into(),
            uid_hex: "00112233445566778899AABB".into(),
            mode: "app".into(),
            board_id: "bar-279".into(),
            detected_profile: "clock-agent".into(),
            detected_app_id: Some("clock-agent-proc".into()),
            installed_build_ver: 0x0001_0000,
            board_name: "PeekBit Bar 2.79\"".into(),
            board_resolution: "2.79 英寸 428x142".into(),
            firmware_label: "clock-agent-proc v1.0.0".into(),
            caps: Some(DeviceCaps {
                version: 1,
                profile: 2,
                width: 428,
                height: 142,
                max_payload: 260,
                features,
                features_hi: 0,
                bottom_canvas_max_bytes: canvas_bytes,
                bottom_canvas_formats: if canvas_bytes > 0 { 0x03 } else { 0 },
                lease_min_ms: 3000,
                lease_max_ms: 60000,
                lease_default_ms: 60000,
                renew_default_ms: 30000,
                status_mask: 0x3FFE,
            }),
        }
    }

    #[test]
    fn full_v1_firmware_passes_all_checks() {
        let snap = make_snap(0x0007_FFFF, 6144);
        let rep = evaluate_firmware_compatibility(Some(&snap));
        assert_eq!(rep.status, "ok");
        assert!(rep.supports_offline_dim);
        assert!(rep.supports_bottom_canvas);
        assert!(rep.supports_offline_canvas_persist);
        assert!(rep.missing_required.is_empty());
        assert!(rep.missing_recommended.is_empty());
        assert_eq!(rep.installed_version.as_deref(), Some("v1.0.0"));
    }

    #[test]
    fn legacy_0xffff_firmware_reports_partial_with_missing_new_features() {
        let snap = make_snap(0x0000_FFFF, 0);
        let rep = evaluate_firmware_compatibility(Some(&snap));
        assert_eq!(rep.status, "partial");
        assert!(!rep.supports_offline_dim);
        assert!(!rep.supports_bottom_canvas);
        assert!(!rep.supports_offline_canvas_persist);
        assert!(rep.missing_required.is_empty());
        assert_eq!(rep.missing_recommended.len(), 3);
        assert!(rep.studio_upgrade_url.contains("board=bar-279"));
        assert!(rep.studio_upgrade_url.contains("app=clock-agent-proc"));
        assert!(rep.studio_upgrade_url.contains("intent=upgrade"));
    }

    #[test]
    fn ancient_firmware_missing_required_reports_incompatible() {
        let snap = make_snap(0x0000_00FF, 0);
        let rep = evaluate_firmware_compatibility(Some(&snap));
        assert_eq!(rep.status, "incompatible");
        assert_eq!(rep.missing_required.len(), 2);
    }
}
