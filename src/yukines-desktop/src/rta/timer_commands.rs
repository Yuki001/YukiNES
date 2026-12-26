//! Unified command and event vocabulary for the RTA timer.
//!
//! Every shortcut, menu entry, gamepad binding and (from Phase 4 onward)
//! automatic memory rule goes through `TimerCommand`, so there is a single
//! state machine and a single set of side effects.

use serde::{Deserialize, Serialize};

/// Commands accepted by the racing timer state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimerCommand {
    Start,
    StartOrSplit,
    Pause,
    Resume,
    TogglePause,
    Reset,
    Finish,
    Split,
    UndoSplit,
    SkipSplit,
    VisualPause,
    ToggleVisibility,
    CycleTimingMethod,
}

/// Where a timer command or race event originated. `Automatic` and `External`
/// are reserved for Phase 4 memory rules and Phase 5 external integrations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimerTriggerSource {
    Keyboard,
    Gamepad,
    Menu,
    Automatic,
    External,
    System,
}

impl TimerTriggerSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyboard => "Keyboard",
            Self::Gamepad => "Gamepad",
            Self::Menu => "Menu",
            Self::Automatic => "Automatic",
            Self::External => "External",
            Self::System => "System",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimerState {
    Idle,
    Countdown,
    Running,
    Paused,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimingMethod {
    RealTime,
    EmulationTime,
}

impl TimingMethod {
    pub fn next(self) -> Self {
        match self {
            Self::RealTime => Self::EmulationTime,
            Self::EmulationTime => Self::RealTime,
        }
    }
}

/// Lightweight, read-only state transitions emitted by the timer for history,
/// tips and future LiveSplit-style consumers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimerEvent {
    StateChanged {
        from: TimerState,
        to: TimerState,
        source: TimerTriggerSource,
    },
    SplitRecorded {
        index: usize,
        source: TimerTriggerSource,
    },
    SplitUndone {
        index: usize,
        source: TimerTriggerSource,
    },
    SplitSkipped {
        index: usize,
        source: TimerTriggerSource,
    },
    Finished {
        source: TimerTriggerSource,
    },
    Reset {
        source: TimerTriggerSource,
    },
    VisualPauseChanged {
        frozen: bool,
    },
    VisibilityChanged {
        visible: bool,
    },
    TimingMethodChanged {
        method: TimingMethod,
    },
}

/// Stable string identifier of a command, used by the shortcut settings UI.
pub fn command_from_action(action: &str) -> Option<TimerCommand> {
    match action {
        "TimerStart" => Some(TimerCommand::Start),
        "TimerStartOrSplit" => Some(TimerCommand::StartOrSplit),
        "TimerPause" => Some(TimerCommand::Pause),
        "TimerResume" => Some(TimerCommand::Resume),
        "TimerTogglePause" => Some(TimerCommand::TogglePause),
        "TimerReset" => Some(TimerCommand::Reset),
        "TimerFinish" => Some(TimerCommand::Finish),
        "TimerSplit" => Some(TimerCommand::Split),
        "TimerUndoSplit" => Some(TimerCommand::UndoSplit),
        "TimerSkipSplit" => Some(TimerCommand::SkipSplit),
        "TimerVisualPause" => Some(TimerCommand::VisualPause),
        "TimerToggleVisibility" => Some(TimerCommand::ToggleVisibility),
        "TimerCycleMode" => Some(TimerCommand::CycleTimingMethod),
        _ => None,
    }
}

pub fn action_for_command(command: TimerCommand) -> &'static str {
    match command {
        TimerCommand::Start => "TimerStart",
        TimerCommand::StartOrSplit => "TimerStartOrSplit",
        TimerCommand::Pause => "TimerPause",
        TimerCommand::Resume => "TimerResume",
        TimerCommand::TogglePause => "TimerTogglePause",
        TimerCommand::Reset => "TimerReset",
        TimerCommand::Finish => "TimerFinish",
        TimerCommand::Split => "TimerSplit",
        TimerCommand::UndoSplit => "TimerUndoSplit",
        TimerCommand::SkipSplit => "TimerSkipSplit",
        TimerCommand::VisualPause => "TimerVisualPause",
        TimerCommand::ToggleVisibility => "TimerToggleVisibility",
        TimerCommand::CycleTimingMethod => "TimerCycleMode",
    }
}
