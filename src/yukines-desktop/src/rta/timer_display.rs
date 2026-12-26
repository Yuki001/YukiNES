//! Timer formatting and HUD text generation (Phase 3B).
//!
//! All time strings use a fixed number of digits so the timer never shifts
//! horizontally as digits change. Labels come from the localized locale files.

use super::timer::TimerSnapshot;
use super::timer_commands::TimerState;
use super::timer_config::{TimerConfig, TimerFormat, TimerStyle};
use crate::i18n::t;

/// Formats a signed millisecond duration. Hours are never wrapped at 24.
pub fn format_time(ms: i128, format: TimerFormat, fixed_hours: bool, show_millis: bool) -> String {
    let sign = if ms < 0 { "-" } else { "" };
    let abs = ms.unsigned_abs();
    let total_secs = abs / 1000;
    let millis = (abs % 1000) as u32;
    let centis = millis / 10;
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    match format {
        TimerFormat::Frames => format!("{sign}{abs} F"),
        TimerFormat::HhMmSsMmm | TimerFormat::HhMmSsCc | TimerFormat::HhMmSs => {
            let suffix = if format == TimerFormat::HhMmSsMmm && show_millis {
                format!(".{millis:03}")
            } else if format == TimerFormat::HhMmSsCc && show_millis {
                format!(".{centis:02}")
            } else {
                String::new()
            };
            format!("{sign}{hours:02}:{minutes:02}:{seconds:02}{suffix}")
        }
        TimerFormat::MmSsMmm | TimerFormat::MmSsCc => {
            let total_minutes = hours * 60 + minutes;
            let suffix = if format == TimerFormat::MmSsMmm && show_millis {
                format!(".{millis:03}")
            } else if format == TimerFormat::MmSsCc && show_millis {
                format!(".{centis:02}")
            } else {
                String::new()
            };
            let _ = fixed_hours;
            format!("{sign}{total_minutes:02}:{seconds:02}{suffix}")
        }
    }
}

/// Formats a frame count into the same fixed-width style used by the HUD.
pub fn format_frames(frames: u64) -> String {
    format!("{frames} F")
}

pub fn state_color(snapshot: &TimerSnapshot, cfg: &TimerConfig) -> [u8; 4] {
    match snapshot.state {
        TimerState::Idle => cfg.colors.idle,
        TimerState::Countdown => cfg.colors.countdown,
        TimerState::Running => {
            if snapshot.is_pb {
                cfg.colors.personal_best
            } else {
                cfg.colors.running
            }
        }
        TimerState::Paused => cfg.colors.paused,
        TimerState::Finished => {
            if snapshot.is_pb {
                cfg.colors.personal_best
            } else {
                cfg.colors.finished
            }
        }
    }
}

pub fn state_label(state: TimerState) -> String {
    match state {
        TimerState::Idle => t("rta.timer.state.idle"),
        TimerState::Countdown => t("rta.timer.state.countdown"),
        TimerState::Running => t("rta.timer.state.running"),
        TimerState::Paused => t("rta.timer.state.paused"),
        TimerState::Finished => t("rta.timer.state.finished"),
    }
}

pub fn method_label(method: super::timer_commands::TimingMethod) -> String {
    match method {
        super::timer_commands::TimingMethod::RealTime => t("rta.timer.method.real"),
        super::timer_commands::TimingMethod::EmulationTime => t("rta.timer.method.emulation"),
    }
}

/// Returns the rows to draw for the configured timer style.
pub fn timer_rows(snapshot: &TimerSnapshot, cfg: &TimerConfig) -> Vec<(String, [u8; 4])> {
    if !snapshot.visible {
        return Vec::new();
    }
    let color = state_color(snapshot, cfg);
    let primary_time = match snapshot.timing_method {
        super::timer_commands::TimingMethod::RealTime => snapshot.display_real_time_ms,
        super::timer_commands::TimingMethod::EmulationTime => snapshot.display_emulation_time_ms,
    };
    let formatted = || {
        if cfg.format == TimerFormat::Frames {
            format_frames(snapshot.display_total_frames)
        } else {
            format_time(primary_time, cfg.format, cfg.fixed_hours, cfg.show_millis)
        }
    };
    let mut rows: Vec<(String, [u8; 4])> = Vec::new();
    let main = match cfg.style {
        TimerStyle::Classic => formatted(),
        TimerStyle::Compact => {
            format_time(primary_time, TimerFormat::MmSsCc, false, true)
        }
        TimerStyle::Frame => format_frames(snapshot.display_total_frames),
        TimerStyle::Advanced => format!(
            "{} {}",
            method_label(snapshot.timing_method).to_uppercase(),
            formatted()
        ),
    };
    let prefix = if cfg.show_state {
        format!("{} ", state_label(snapshot.state))
    } else {
        String::new()
    };
    let mode_suffix = if cfg.show_mode_name && cfg.style != TimerStyle::Advanced {
        format!(" {}", method_label(snapshot.timing_method))
    } else {
        String::new()
    };
    rows.push((format!("{prefix}{main}{mode_suffix}"), color));

    if cfg.style == TimerStyle::Advanced {
        let secondary_time = match snapshot.timing_method {
            super::timer_commands::TimingMethod::RealTime => snapshot.display_emulation_time_ms,
            super::timer_commands::TimingMethod::EmulationTime => snapshot.display_real_time_ms,
        };
        rows.push((
            format!(
                "{} {}",
                method_label(snapshot.timing_method.next()).to_uppercase(),
                format_time(secondary_time, TimerFormat::HhMmSsMmm, true, true)
            ),
            color,
        ));
        rows.push((format!("FRAME {}", snapshot.display_total_frames), color));
        rows.push((format!("LAG {}", snapshot.display_lag_frames), color));
    }
    rows
}

/// End-of-run summary lines (PB delta, split count, anomaly summary).
pub fn finish_summary_rows(snapshot: &TimerSnapshot, anomaly_summary: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let result = snapshot.selected_time_ms();
    rows.push(format!(
        "{}: {}",
        t("rta.timer.summary.final"),
        format_time(result, TimerFormat::HhMmSsMmm, true, true)
    ));
    if snapshot.is_pb {
        rows.push(t("rta.timer.summary.pb"));
    }
    if let Some(pb) = snapshot.pb_ms {
        if !snapshot.is_pb {
            let delta = result - pb;
            rows.push(format!(
                "{}: {}{}",
                t("rta.timer.summary.delta"),
                if delta >= 0 { "+" } else { "-" },
                format_time(delta.abs(), TimerFormat::HhMmSsMmm, false, true)
            ));
        }
    }
    rows.push(format!(
        "{}: {}",
        t("rta.timer.summary.splits"),
        snapshot.completed_splits
    ));
    if !anomaly_summary.is_empty() {
        rows.push(format!(
            "{}: {anomaly_summary}",
            t("rta.timer.summary.anomalies")
        ));
    }
    rows
}
