//! Persistent configuration policy for the built-in racing timer.
//!
//! All values live in the existing `Config` key/value store under `RtaTimer*`
//! keys; no second configuration system is introduced.

use crate::config::Config;
use super::timer_commands::TimingMethod;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerStyle {
    Classic,
    Compact,
    Frame,
    Advanced,
}

impl TimerStyle {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Compact,
            2 => Self::Frame,
            3 => Self::Advanced,
            _ => Self::Classic,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Classic => 0,
            Self::Compact => 1,
            Self::Frame => 2,
            Self::Advanced => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerFormat {
    HhMmSsMmm,
    HhMmSsCc,
    HhMmSs,
    MmSsMmm,
    MmSsCc,
    Frames,
}

impl TimerFormat {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::HhMmSsCc,
            2 => Self::HhMmSs,
            3 => Self::MmSsMmm,
            4 => Self::MmSsCc,
            5 => Self::Frames,
            _ => Self::HhMmSsMmm,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::HhMmSsMmm => 0,
            Self::HhMmSsCc => 1,
            Self::HhMmSs => 2,
            Self::MmSsMmm => 3,
            Self::MmSsCc => 4,
            Self::Frames => 5,
        }
    }
}

/// 3x3 HUD anchor grid, independent of the Phase 1 RTA info column position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerPosition {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl TimerPosition {
    pub fn from_index(index: i32) -> Self {
        match index.clamp(0, 8) {
            0 => Self::TopLeft,
            1 => Self::TopCenter,
            2 => Self::TopRight,
            3 => Self::MiddleLeft,
            4 => Self::Center,
            5 => Self::MiddleRight,
            6 => Self::BottomLeft,
            7 => Self::BottomCenter,
            _ => Self::BottomRight,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::TopLeft => 0,
            Self::TopCenter => 1,
            Self::TopRight => 2,
            Self::MiddleLeft => 3,
            Self::Center => 4,
            Self::MiddleRight => 5,
            Self::BottomLeft => 6,
            Self::BottomCenter => 7,
            Self::BottomRight => 8,
        }
    }

    pub fn horizontal(self) -> i32 {
        match self {
            Self::TopLeft | Self::MiddleLeft | Self::BottomLeft => 0,
            Self::TopCenter | Self::Center | Self::BottomCenter => 1,
            Self::TopRight | Self::MiddleRight | Self::BottomRight => 2,
        }
    }

    pub fn vertical(self) -> i32 {
        match self {
            Self::TopLeft | Self::TopCenter | Self::TopRight => 0,
            Self::MiddleLeft | Self::Center | Self::MiddleRight => 1,
            Self::BottomLeft | Self::BottomCenter | Self::BottomRight => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoStartMode {
    Manual,
    OnRomLoaded,
    OnPowerOn,
    OnReset,
    OnFirstInput,
}

impl AutoStartMode {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::OnRomLoaded,
            2 => Self::OnPowerOn,
            3 => Self::OnReset,
            4 => Self::OnFirstInput,
            _ => Self::Manual,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Manual => 0,
            Self::OnRomLoaded => 1,
            Self::OnPowerOn => 2,
            Self::OnReset => 3,
            Self::OnFirstInput => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetProtection {
    Immediate,
    LongPress,
    Confirm,
}

impl ResetProtection {
    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::LongPress,
            2 => Self::Confirm,
            _ => Self::Immediate,
        }
    }

    pub fn index(self) -> i32 {
        match self {
            Self::Immediate => 0,
            Self::LongPress => 1,
            Self::Confirm => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerColors {
    pub idle: [u8; 4],
    pub countdown: [u8; 4],
    pub running: [u8; 4],
    pub paused: [u8; 4],
    pub finished: [u8; 4],
    pub warning: [u8; 4],
    pub personal_best: [u8; 4],
}

impl Default for TimerColors {
    fn default() -> Self {
        Self {
            idle: [255, 255, 255, 255],
            countdown: [255, 170, 51, 255],
            running: [51, 255, 102, 255],
            paused: [255, 221, 68, 255],
            finished: [51, 221, 255, 255],
            warning: [255, 85, 85, 255],
            personal_best: [255, 215, 0, 255],
        }
    }
}

impl TimerColors {
    pub fn parse_hex(hex: &str) -> Option<[u8; 4]> {
        let hex = hex.trim().trim_start_matches('#');
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |start: usize| -> u8 {
            u8::from_str_radix(&hex[start..start + 2], 16).unwrap_or(0)
        };
        Some([channel(0), channel(2), channel(4), 255])
    }

    pub fn to_hex(rgba: [u8; 4]) -> String {
        format!("#{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerConfig {
    /// Independent of `RtaMode`: the timer can be used without the full RTA HUD.
    pub enabled: bool,
    pub style: TimerStyle,
    pub format: TimerFormat,
    pub timing_method: TimingMethod,
    pub position: TimerPosition,
    pub offset_x: i32,
    pub offset_y: i32,
    pub scale_percent: u32,
    pub background_opacity: u32,
    pub fixed_hours: bool,
    pub show_millis: bool,
    pub show_mode_name: bool,
    pub show_state: bool,
    pub show_background: bool,
    pub show_border: bool,
    pub show_shadow: bool,
    pub show_end_summary: bool,
    pub auto_start: AutoStartMode,
    pub reset_protection: ResetProtection,
    pub start_offset_ms: i64,
    pub colors: TimerColors,
}

impl Default for TimerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            style: TimerStyle::Classic,
            format: TimerFormat::HhMmSsMmm,
            timing_method: TimingMethod::RealTime,
            position: TimerPosition::TopRight,
            offset_x: 0,
            offset_y: 0,
            scale_percent: 100,
            background_opacity: 55,
            fixed_hours: false,
            show_millis: true,
            show_mode_name: false,
            show_state: false,
            show_background: false,
            show_border: false,
            show_shadow: true,
            show_end_summary: true,
            auto_start: AutoStartMode::Manual,
            reset_protection: ResetProtection::Immediate,
            start_offset_ms: 0,
            colors: TimerColors::default(),
        }
    }
}

impl TimerConfig {
    pub fn from_config(cfg: &Config) -> Self {
        let mut out = Self {
            enabled: cfg.flag("RtaTimerEnabled", false),
            style: TimerStyle::from_index(cfg.number("RtaTimerStyle", 0.0) as i32),
            format: TimerFormat::from_index(cfg.number("RtaTimerFormat", 0.0) as i32),
            timing_method: if cfg.flag("RtaTimerEmulationTime", false) {
                TimingMethod::EmulationTime
            } else {
                TimingMethod::RealTime
            },
            position: TimerPosition::from_index(cfg.number("RtaTimerPosition", 2.0) as i32),
            offset_x: cfg.number("RtaTimerOffsetX", 0.0) as i32,
            offset_y: cfg.number("RtaTimerOffsetY", 0.0) as i32,
            scale_percent: (cfg.number("RtaTimerScale", 100.0) as i32).clamp(50, 300) as u32,
            background_opacity: (cfg.number("RtaTimerBackgroundOpacity", 55.0) as i32)
                .clamp(0, 100) as u32,
            fixed_hours: cfg.flag("RtaTimerFixedHours", false),
            show_millis: cfg.flag("RtaTimerShowMillis", true),
            show_mode_name: cfg.flag("RtaTimerShowModeName", false),
            show_state: cfg.flag("RtaTimerShowState", false),
            show_background: cfg.flag("RtaTimerShowBackground", false),
            show_border: cfg.flag("RtaTimerShowBorder", false),
            show_shadow: cfg.flag("RtaTimerShowShadow", true),
            show_end_summary: cfg.flag("RtaTimerShowEndSummary", true),
            auto_start: AutoStartMode::from_index(cfg.number("RtaTimerAutoStart", 0.0) as i32),
            reset_protection: ResetProtection::from_index(
                cfg.number("RtaTimerResetProtection", 0.0) as i32,
            ),
            start_offset_ms: (cfg.number("RtaTimerStartOffsetMs", 0.0) as i64)
                .clamp(-600_000, 600_000),
            ..Self::default()
        };
        let defaults = TimerColors::default();
        out.colors.idle = color_or(cfg, "RtaTimerColorIdle", defaults.idle);
        out.colors.countdown = color_or(cfg, "RtaTimerColorCountdown", defaults.countdown);
        out.colors.running = color_or(cfg, "RtaTimerColorRunning", defaults.running);
        out.colors.paused = color_or(cfg, "RtaTimerColorPaused", defaults.paused);
        out.colors.finished = color_or(cfg, "RtaTimerColorFinished", defaults.finished);
        out.colors.warning = color_or(cfg, "RtaTimerColorWarning", defaults.warning);
        out.colors.personal_best = color_or(cfg, "RtaTimerColorPersonalBest", defaults.personal_best);
        out
    }

    pub fn write_to_config(&self, cfg: &mut Config) {
        cfg.set("RtaTimerEnabled", self.enabled);
        cfg.set("RtaTimerStyle", self.style.index());
        cfg.set("RtaTimerFormat", self.format.index());
        cfg.set("RtaTimerEmulationTime", self.timing_method == TimingMethod::EmulationTime);
        cfg.set("RtaTimerPosition", self.position.index());
        cfg.set("RtaTimerOffsetX", self.offset_x);
        cfg.set("RtaTimerOffsetY", self.offset_y);
        cfg.set("RtaTimerScale", self.scale_percent as i32);
        cfg.set("RtaTimerBackgroundOpacity", self.background_opacity as i32);
        cfg.set("RtaTimerFixedHours", self.fixed_hours);
        cfg.set("RtaTimerShowMillis", self.show_millis);
        cfg.set("RtaTimerShowModeName", self.show_mode_name);
        cfg.set("RtaTimerShowState", self.show_state);
        cfg.set("RtaTimerShowBackground", self.show_background);
        cfg.set("RtaTimerShowBorder", self.show_border);
        cfg.set("RtaTimerShowShadow", self.show_shadow);
        cfg.set("RtaTimerShowEndSummary", self.show_end_summary);
        cfg.set("RtaTimerAutoStart", self.auto_start.index());
        cfg.set("RtaTimerResetProtection", self.reset_protection.index());
        cfg.set("RtaTimerStartOffsetMs", self.start_offset_ms);
        cfg.set("RtaTimerColorIdle", TimerColors::to_hex(self.colors.idle));
        cfg.set("RtaTimerColorCountdown", TimerColors::to_hex(self.colors.countdown));
        cfg.set("RtaTimerColorRunning", TimerColors::to_hex(self.colors.running));
        cfg.set("RtaTimerColorPaused", TimerColors::to_hex(self.colors.paused));
        cfg.set("RtaTimerColorFinished", TimerColors::to_hex(self.colors.finished));
        cfg.set("RtaTimerColorWarning", TimerColors::to_hex(self.colors.warning));
        cfg.set("RtaTimerColorPersonalBest", TimerColors::to_hex(self.colors.personal_best));
    }
}

fn color_or(cfg: &Config, key: &str, default: [u8; 4]) -> [u8; 4] {
    TimerColors::parse_hex(cfg.text(key, "")).unwrap_or(default)
}
