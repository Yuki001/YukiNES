//! Pace the simulation thread independently of AppKit event tracking.
use sdl3_sys::{
    thread::{SDL_SetCurrentThreadPriority, SDL_ThreadPriority},
    timer::SDL_DelayPrecise,
};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub enum WaitBackend {
    SdlPrecise,
}

/// The UI only needs to know that a newer publication is available.
pub struct VideoSignal(mpsc::SyncSender<()>);
pub struct VideoWaiter(mpsc::Receiver<()>);

impl VideoSignal {
    pub fn notify(&self) {
        let _ = self.0.try_send(());
    }
}

impl VideoWaiter {
    pub fn channel() -> (VideoSignal, Self) {
        let (tx, rx) = mpsc::sync_channel(1);
        (VideoSignal(tx), Self(rx))
    }

    pub fn wait(&mut self, delay: Duration) -> Option<bool> {
        match self.0.recv_timeout(delay) {
            Ok(()) => Some(true),
            Err(mpsc::RecvTimeoutError::Timeout) => Some(false),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }
}

#[derive(Default)]
pub struct FrameDeadlineWaiter {
    active: bool,
    raised: bool,
    // Restore the priority on the same thread that requested it.
    _thread_affinity: PhantomData<Rc<()>>,
}

impl FrameDeadlineWaiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_active(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.raised = unsafe { SDL_SetCurrentThreadPriority(SDL_ThreadPriority::HIGH) };
        } else if self.raised {
            unsafe { SDL_SetCurrentThreadPriority(SDL_ThreadPriority::NORMAL) };
            self.raised = false;
        }
    }

    pub fn scheduling(&self) -> &'static str {
        if self.raised {
            "SDL high"
        } else {
            "default"
        }
    }

    pub fn backend(&self) -> WaitBackend {
        WaitBackend::SdlPrecise
    }

    pub fn wait_until(&mut self, deadline: Instant, _wake: &crate::PauseWakeHandle) {
        // The bound thread's unpark permit also covers a wake just before parking.
        let remaining = deadline.saturating_duration_since(Instant::now());
        const TAIL: Duration = Duration::from_millis(1);
        if remaining > TAIL {
            std::thread::park_timeout(remaining - TAIL);
            if deadline.saturating_duration_since(Instant::now()) > TAIL {
                return;
            }
        }
        // SDL measures sleep overshoot and compensates for it. Reserve a
        // short final margin for variability in the last kernel wakeup.
        const MARGIN: Duration = Duration::from_micros(350);
        let delay = deadline
            .saturating_duration_since(Instant::now())
            .saturating_sub(MARGIN);
        if !delay.is_zero() {
            unsafe { SDL_DelayPrecise(delay.as_nanos().min(u128::from(u64::MAX)) as u64) };
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }
}

impl Drop for FrameDeadlineWaiter {
    fn drop(&mut self) {
        self.set_active(false);
    }
}
