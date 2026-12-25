//! Transient desktop feedback. Only the latest action matters, even while paused.
use std::time::{Duration, Instant};

struct Tip {
    message: String,
    error: bool,
    expires: Instant,
}

#[derive(Default)]
pub struct Tips {
    current: Option<Tip>,
}

impl Tips {
    pub fn show(&mut self, message: String) {
        self.replace(message, false, Duration::from_secs(2));
    }

    pub fn error(&mut self, message: String) {
        self.replace(message, true, Duration::from_secs(3));
    }

    fn replace(&mut self, message: String, error: bool, duration: Duration) {
        self.current = Some(Tip {
            message,
            error,
            expires: Instant::now() + duration,
        });
    }

    pub fn clear(&mut self) {
        self.current = None;
    }

    /// Expire on the UI clock, independent of emulation speed, pause and rewind.
    pub fn current(&mut self, now: Instant) -> Option<(&str, bool)> {
        if self.current.as_ref()?.expires <= now {
            self.clear();
            return None;
        }
        self.current.as_ref().map(|tip| (tip.message.as_str(), tip.error))
    }
}
