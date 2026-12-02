//! 蜂鸣器音效解析、Agent 状态蜂鸣联动、多功能闹钟/计时/整点提醒调度引擎

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, Timelike};
use serde::Serialize;
use tracing::{info, warn};

use crate::config::{BuzzerStepConfig, CustomBuzzerPreset, DaemonConfig, ReminderRuleConfig};
use crate::device::{is_in_quiet_hours, DeviceManager};
use crate::protocol::ufw1::{normalize_face_wire_id, BuzzerStep};

/// 与 peekbit-studio BUZZER_PRESETS 完全一致的 6 组内置预置音效
pub fn builtin_buzzer_preset(id: &str) -> Option<(u8, Vec<BuzzerStep>)> {
    let canonical = match id.trim().to_lowercase().as_str() {
        "boot" => "boot",
        "done" | "triad_up" => "done",
        "alert" | "double_beep" => "alert",
        "bubble" => "bubble",
        "coin" => "coin",
        "error" | "low_warn" => "error",
        _ => return None,
    };
    let (repeat, steps) = match canonical {
        "boot" => (
            1,
            vec![
                BuzzerStep { start_hz: 880, end_hz: 880, duty_permille: 300, duration_ms: 70 },
                BuzzerStep { start_hz: 0, end_hz: 0, duty_permille: 0, duration_ms: 25 },
                BuzzerStep { start_hz: 1320, end_hz: 1320, duty_permille: 320, duration_ms: 95 },
            ],
        ),
        "done" => (
            1,
            vec![
                BuzzerStep { start_hz: 1046, end_hz: 1046, duty_permille: 280, duration_ms: 75 },
                BuzzerStep { start_hz: 1318, end_hz: 1318, duty_permille: 300, duration_ms: 75 },
                BuzzerStep { start_hz: 1568, end_hz: 1568, duty_permille: 320, duration_ms: 140 },
            ],
        ),
        "alert" => (
            2,
            vec![
                BuzzerStep { start_hz: 2200, end_hz: 1600, duty_permille: 420, duration_ms: 110 },
                BuzzerStep { start_hz: 0, end_hz: 0, duty_permille: 0, duration_ms: 70 },
            ],
        ),
        "bubble" => (
            1,
            vec![BuzzerStep {
                start_hz: 420,
                end_hz: 1280,
                duty_permille: 320,
                duration_ms: 120,
            }],
        ),
        "coin" => (
            1,
            vec![
                BuzzerStep { start_hz: 988, end_hz: 988, duty_permille: 300, duration_ms: 75 },
                BuzzerStep { start_hz: 1319, end_hz: 1319, duty_permille: 320, duration_ms: 220 },
            ],
        ),
        "error" => (
            1,
            vec![
                BuzzerStep { start_hz: 440, end_hz: 260, duty_permille: 360, duration_ms: 180 },
                BuzzerStep { start_hz: 0, end_hz: 0, duty_permille: 0, duration_ms: 40 },
                BuzzerStep { start_hz: 260, end_hz: 180, duty_permille: 360, duration_ms: 220 },
            ],
        ),
        _ => return None,
    };
    Some((repeat, steps))
}

pub fn steps_from_config(steps: &[BuzzerStepConfig]) -> Vec<BuzzerStep> {
    steps
        .iter()
        .take(16)
        .map(|s| BuzzerStep {
            start_hz: s.start_hz,
            end_hz: s.end_hz,
            duty_permille: s.duty_permille,
            duration_ms: s.duration_ms,
        })
        .collect()
}

/// 按音效 ID（内置预置或用户自定义保存）解析最终 (repeat, steps)，自动保证总时长 <= 15,000 ms
pub fn resolve_buzzer_sound(
    sound_id: &str,
    repeat_override: Option<u8>,
    custom_presets: &[CustomBuzzerPreset],
) -> Option<(u8, Vec<BuzzerStep>)> {
    let trimmed = sound_id.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }

    let (base_repeat, steps) = if let Some(found) = custom_presets.iter().find(|p| p.id == trimmed)
    {
        (found.repeat, steps_from_config(&found.steps))
    } else {
        builtin_buzzer_preset(trimmed)?
    };

    if steps.is_empty() {
        return None;
    }

    let mut repeat = repeat_override.unwrap_or(base_repeat).clamp(1, 5);
    let single_ms: u32 = steps.iter().map(|s| s.duration_ms as u32).sum();
    if single_ms > 0 {
        while repeat > 1 && single_ms.saturating_mul(repeat as u32) > 15_000 {
            repeat -= 1;
        }
    }
    Some((repeat, steps))
}

#[derive(Debug, Clone)]
struct RuleRuntime {
    kind: String,
    interval_minutes: u32,
    next_fire_ms: Option<i64>,
    last_fired_key: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReminderRuntimeStatus {
    pub remaining_seconds: Option<u64>,
    pub next_fire_ms: Option<i64>,
}

pub struct AlertsTickOutcome {
    pub auto_disable_rule_ids: Vec<String>,
    pub tag_takeover_just_expired: bool,
}

struct AlertsInner {
    rules: HashMap<String, RuleRuntime>,
    active_tag_takeover_until: Option<Instant>,
}

pub struct AlertsEngine {
    inner: Mutex<AlertsInner>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuzzerTriggerResult {
    SkippedNoSound,
    MutedDisabled,
    MutedQuietHours { start: u8, end: u8 },
    Played { sound_id: String, repeat: u8 },
    Failed(String),
}

impl AlertsEngine {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(AlertsInner {
                rules: HashMap::new(),
                active_tag_takeover_until: None,
            }),
        })
    }

    pub fn is_tag_takeover_active(&self) -> bool {
        let guard = self.inner.lock().unwrap();
        guard
            .active_tag_takeover_until
            .map(|until| Instant::now() < until)
            .unwrap_or(false)
    }

    /// Agent 状态切换时按该 Agent 该状态的独立配置触发蜂鸣器（默认关闭，未配置 sound_id 则不响）
    pub fn trigger_agent_state_sound(
        &self,
        cfg: &DaemonConfig,
        device: &DeviceManager,
        supports_buzzer: bool,
        state_key: &str,
        sound_id: Option<&str>,
        sound_repeat: Option<u8>,
    ) -> BuzzerTriggerResult {
        let Some(sound_id) = sound_id.map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")) else {
            return BuzzerTriggerResult::SkippedNoSound;
        };
        if !cfg.alerts.enabled || !supports_buzzer {
            return BuzzerTriggerResult::MutedDisabled;
        }
        let now_hour = Local::now().hour() as u8;
        if is_in_quiet_hours(
            now_hour,
            cfg.alerts.quiet_start_hour,
            cfg.alerts.quiet_end_hour,
        ) {
            return BuzzerTriggerResult::MutedQuietHours {
                start: cfg.alerts.quiet_start_hour,
                end: cfg.alerts.quiet_end_hour,
            };
        }
        if let Some((repeat, steps)) =
            resolve_buzzer_sound(sound_id, sound_repeat, &cfg.alerts.custom_presets)
        {
            match device.play_buzzer(repeat, &steps) {
                Ok(()) => BuzzerTriggerResult::Played {
                    sound_id: sound_id.to_string(),
                    repeat,
                },
                Err(err) => {
                    warn!("Agent 状态 [{state_key}] 蜂鸣器触发失败: {err}");
                    BuzzerTriggerResult::Failed(err.to_string())
                }
            }
        } else {
            BuzzerTriggerResult::SkippedNoSound
        }
    }

    /// 执行单条提醒规则（蜂鸣音效 + 表情播放列表 + 临时接管主页胶囊标签）
    pub fn trigger_reminder_now(
        &self,
        cfg: &DaemonConfig,
        device: &DeviceManager,
        supports_buzzer: bool,
        rule: &ReminderRuleConfig,
        bypass_quiet: bool,
    ) {
        let now_hour = Local::now().hour() as u8;
        let in_quiet = !bypass_quiet
            && is_in_quiet_hours(
                now_hour,
                cfg.alerts.quiet_start_hour,
                cfg.alerts.quiet_end_hour,
            );

        // 1. 蜂鸣音效（允许 sound_id 为空或 "none"，实现纯视觉无声提醒）
        if supports_buzzer && !in_quiet {
            if let Some(ref sound_id) = rule.sound_id {
                if let Some((repeat, steps)) = resolve_buzzer_sound(
                    sound_id,
                    Some(rule.sound_repeat.clamp(1, 5)),
                    &cfg.alerts.custom_presets,
                ) {
                    if let Err(err) = device.play_buzzer(repeat, &steps) {
                        warn!("提醒 [{}] 蜂鸣播放失败: {err}", rule.name);
                    }
                }
            }
        }

        let display_sec = rule.display_seconds.clamp(3, 60);

        // 2. 触发时播放表情 / 图片播放列表（STANDBY=9 租约定时退出，不写 Flash）
        let action_ids: Vec<u32> = rule
            .face_ids
            .iter()
            .filter_map(|&raw| normalize_face_wire_id(raw))
            .take(16)
            .collect();
        if !action_ids.is_empty() {
            let lease_ms = ((display_sec as u32) * 1000).clamp(3000, 30000) as u16;
            if let Err(err) = device.preview_hardware_face_playlist(&action_ids, lease_ms) {
                warn!("提醒 [{}] 表情播放失败: {err}", rule.name);
            }
        }

        // 3. 触发时临时接管主页胶囊标签（动态槽 13，纯 RAM，零 Flash 擦写）
        if let Some(ref raw_text) = rule.tag_text {
            let trimmed = raw_text.trim();
            if !trimmed.is_empty() {
                let bg = rule.tag_bg_color.as_deref().unwrap_or("#FF5B1C");
                let fg = rule.tag_fg_color.as_deref().unwrap_or("#FFFFFF");
                if let Err(err) =
                    device.push_temporary_alert_tag(trimmed, bg, fg, (display_sec as u16) + 2)
                {
                    warn!("提醒 [{}] 临时胶囊接管失败: {err}", rule.name);
                } else if let Ok(mut guard) = self.inner.lock() {
                    guard.active_tag_takeover_until =
                        Some(Instant::now() + Duration::from_secs(display_sec as u64));
                }
            }
        }

        info!("已触发提醒 [{}] (kind={})", rule.name, rule.kind);
    }

    /// 重置指定计时器的倒计时起点
    pub fn reset_timer(&self, rule_id: &str, interval_minutes: u32) {
        let now_ms = Local::now().timestamp_millis();
        let mins = interval_minutes.clamp(1, 1440) as i64;
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(rt) = guard.rules.get_mut(rule_id) {
                rt.interval_minutes = interval_minutes;
                rt.next_fire_ms = Some(now_ms + mins * 60_000);
            } else {
                guard.rules.insert(
                    rule_id.to_string(),
                    RuleRuntime {
                        kind: "timer_once".to_string(),
                        interval_minutes,
                        next_fire_ms: Some(now_ms + mins * 60_000),
                        last_fired_key: None,
                    },
                );
            }
        }
    }

    /// 返回各提醒规则的实时倒计时状态（供前端显示剩余时间）
    pub fn runtime_statuses(
        &self,
        rules: &[ReminderRuleConfig],
    ) -> BTreeMap<String, ReminderRuntimeStatus> {
        let now_ms = Local::now().timestamp_millis();
        let guard = self.inner.lock().unwrap();
        let mut map = BTreeMap::new();
        for r in rules {
            if !r.enabled {
                continue;
            }
            if let Some(rt) = guard.rules.get(&r.id) {
                if let Some(fire_ms) = rt.next_fire_ms {
                    let rem = if fire_ms > now_ms {
                        ((fire_ms - now_ms) / 1000) as u64
                    } else {
                        0
                    };
                    map.insert(
                        r.id.clone(),
                        ReminderRuntimeStatus {
                            remaining_seconds: Some(rem),
                            next_fire_ms: Some(fire_ms),
                        },
                    );
                }
            }
        }
        map
    }

    /// 守护线程周期调用：检查临时胶囊到期 + 调度所有已启用的计时/定时/整点提醒
    pub fn tick(
        &self,
        cfg: &DaemonConfig,
        device: &DeviceManager,
        device_connected: bool,
        supports_buzzer: bool,
    ) -> AlertsTickOutcome {
        let mut outcome = AlertsTickOutcome {
            auto_disable_rule_ids: Vec::new(),
            tag_takeover_just_expired: false,
        };

        // 1. 检查临时胶囊接管是否到期
        {
            let mut guard = self.inner.lock().unwrap();
            if let Some(until) = guard.active_tag_takeover_until {
                if Instant::now() >= until {
                    guard.active_tag_takeover_until = None;
                    outcome.tag_takeover_just_expired = true;
                }
            }
        }

        if !cfg.alerts.enabled {
            return outcome;
        }

        let now = Local::now();
        let now_ms = now.timestamp_millis();
        let date_str = format!("{:04}-{:02}-{:02}", now.year(), now.month(), now.day());
        let minute_key = format!("{date_str} {:02}:{:02}", now.hour(), now.minute());
        let hour_key = format!("{date_str} {:02}", now.hour());

        let mut to_fire: Vec<ReminderRuleConfig> = Vec::new();
        {
            let mut guard = self.inner.lock().unwrap();
            let active_ids: std::collections::HashSet<&str> =
                cfg.alerts.reminders.iter().map(|r| r.id.as_str()).collect();
            guard.rules.retain(|id, _| active_ids.contains(id.as_str()));

            for rule in &cfg.alerts.reminders {
                if !rule.enabled {
                    guard.rules.remove(&rule.id);
                    continue;
                }

                let mins = rule.interval_minutes.clamp(1, 1440);
                let rt = guard.rules.entry(rule.id.clone()).or_insert_with(|| {
                    let next_fire_ms =
                        if matches!(rule.kind.as_str(), "timer_once" | "timer_interval") {
                            Some(now_ms + (mins as i64) * 60_000)
                        } else {
                            None
                        };
                    RuleRuntime {
                        kind: rule.kind.clone(),
                        interval_minutes: mins,
                        next_fire_ms,
                        last_fired_key: None,
                    }
                });

                // 若用户修改了规则类型或计时分钟数，重新计算倒计时
                if rt.kind != rule.kind || rt.interval_minutes != mins {
                    rt.kind = rule.kind.clone();
                    rt.interval_minutes = mins;
                    rt.next_fire_ms =
                        if matches!(rule.kind.as_str(), "timer_once" | "timer_interval") {
                            Some(now_ms + (mins as i64) * 60_000)
                        } else {
                            None
                        };
                }

                match rule.kind.as_str() {
                    "timer_once" => {
                        if let Some(fire_ms) = rt.next_fire_ms {
                            if now_ms >= fire_ms {
                                rt.next_fire_ms = None;
                                to_fire.push(rule.clone());
                                outcome.auto_disable_rule_ids.push(rule.id.clone());
                            }
                        }
                    }
                    "timer_interval" => {
                        if let Some(fire_ms) = rt.next_fire_ms {
                            if now_ms >= fire_ms {
                                rt.next_fire_ms = Some(now_ms + (mins as i64) * 60_000);
                                to_fire.push(rule.clone());
                            }
                        }
                    }
                    "schedule_daily" => {
                        if now.hour() as u8 == rule.hour
                            && now.minute() as u8 == rule.minute
                            && rt.last_fired_key.as_deref() != Some(minute_key.as_str())
                        {
                            rt.last_fired_key = Some(minute_key.clone());
                            to_fire.push(rule.clone());
                        }
                    }
                    "schedule_once" => {
                        let date_matches = match rule.once_date.as_deref() {
                            Some(d) if !d.trim().is_empty() => d.trim() == date_str,
                            _ => true,
                        };
                        if date_matches
                            && now.hour() as u8 == rule.hour
                            && now.minute() as u8 == rule.minute
                            && rt.last_fired_key.as_deref() != Some(minute_key.as_str())
                        {
                            rt.last_fired_key = Some(minute_key.clone());
                            to_fire.push(rule.clone());
                            outcome.auto_disable_rule_ids.push(rule.id.clone());
                        }
                    }
                    "hourly" => {
                        let cur_h = now.hour() as u8;
                        let in_range = if rule.hourly_start_hour <= rule.hourly_end_hour {
                            cur_h >= rule.hourly_start_hour && cur_h <= rule.hourly_end_hour
                        } else {
                            cur_h >= rule.hourly_start_hour || cur_h <= rule.hourly_end_hour
                        };
                        if now.minute() == 0
                            && in_range
                            && rt.last_fired_key.as_deref() != Some(hour_key.as_str())
                        {
                            rt.last_fired_key = Some(hour_key.clone());
                            to_fire.push(rule.clone());
                        }
                    }
                    _ => {}
                }
            }
        }

        if device_connected {
            for rule in to_fire {
                self.trigger_reminder_now(cfg, device, supports_buzzer, &rule, false);
            }
        }

        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_builtin_aliases_and_custom_presets_within_15s() {
        let (rep, steps) = resolve_buzzer_sound("done", Some(3), &[]).expect("builtin done");
        assert_eq!(rep, 3);
        assert_eq!(steps.len(), 3);

        // 兼容旧预设名
        let (rep_alias, _) = resolve_buzzer_sound("double_beep", None, &[]).expect("alias alert");
        assert_eq!(rep_alias, 2);

        // 空或 none 返回 None（支持无声视觉提醒）
        assert!(resolve_buzzer_sound("none", Some(2), &[]).is_none());
        assert!(resolve_buzzer_sound("", Some(2), &[]).is_none());

        // 自定义预设超 15 秒时自动压缩 repeat
        let custom = vec![CustomBuzzerPreset {
            id: "custom-long".into(),
            name: "长提示".into(),
            repeat: 5,
            steps: vec![BuzzerStepConfig {
                start_hz: 1000,
                end_hz: 1000,
                duty_permille: 300,
                duration_ms: 4000,
            }],
        }];
        let (clamped_rep, _) =
            resolve_buzzer_sound("custom-long", Some(5), &custom).expect("custom preset");
        assert_eq!(clamped_rep, 3); // 3 * 4000 = 12000 <= 15000, 4 * 4000 = 16000 > 15000
    }
}
