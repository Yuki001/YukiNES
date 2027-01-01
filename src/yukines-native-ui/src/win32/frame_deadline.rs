use std::hint::spin_loop;
use std::marker::PhantomData;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, NonNull};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
use windows_sys::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    CreateWaitableTimerExW, GetCurrentThread, GetThreadPriority, SetEvent, SetThreadPriority,
    SetWaitableTimer, WaitForMultipleObjects, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
    THREAD_PRIORITY_ABOVE_NORMAL, TIMER_MODIFY_STATE,
};

const SPIN_TAIL: Duration = Duration::from_millis(2);
const GAMES_TASK: [u16; 6] = [
    b'G' as u16,
    b'a' as u16,
    b'm' as u16,
    b'e' as u16,
    b's' as u16,
    0,
];

#[derive(Clone, Copy, Debug)]
pub enum WaitBackend {
    HighResolutionTimer,
    OneMillisecondSleep,
    SystemSleep,
}

// An auto-reset event retains a wake sent between checking commands and waiting.
pub(crate) struct WakeEvent(Option<OwnedHandle>);

impl Default for WakeEvent {
    fn default() -> Self {
        let handle = unsafe { CreateEventW(null(), 0, 0, null()) };
        Self((!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) }))
    }
}

impl WakeEvent {
    pub(crate) fn signal(&self) {
        if let Some(event) = &self.0 {
            unsafe { SetEvent(event.as_raw_handle()) };
        }
    }
}

fn high_resolution_timer() -> Option<OwnedHandle> {
    let handle = unsafe {
        CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            SYNCHRONIZE | TIMER_MODIFY_STATE,
        )
    };
    (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

// The auto-reset event comes first so a simultaneous timeout never consumes
// a notification without reporting it. Neither handle is shared with the
// other thread's timer.
fn wait_for_event(timer: &OwnedHandle, event: &OwnedHandle, delay: Duration) -> Option<bool> {
    let ticks = delay.as_nanos().div_ceil(100).min(i64::MAX as u128) as i64;
    let timeout = delay
        .as_millis()
        .saturating_add(50)
        .min(u32::MAX as u128 - 1);
    let handle = timer.as_raw_handle();
    if unsafe { SetWaitableTimer(handle, &(-ticks), 0, None, null(), 0) } == 0 {
        return None;
    }
    let handles = [event.as_raw_handle(), handle];
    match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout as u32) } {
        WAIT_OBJECT_0 => Some(true),
        result if result == WAIT_OBJECT_0 + 1 => Some(false),
        _ => None,
    }
}

/// Coalescing notification for the UI thread. No video data is queued.
pub struct VideoSignal(Arc<WakeEvent>);

pub struct VideoWaiter {
    ready: Arc<WakeEvent>,
    timer: Option<OwnedHandle>,
}

impl VideoSignal {
    pub fn notify(&self) {
        self.0.signal();
    }
}

impl VideoWaiter {
    pub fn channel() -> (VideoSignal, Self) {
        let ready = Arc::new(WakeEvent::default());
        let timer = high_resolution_timer();
        (VideoSignal(Arc::clone(&ready)), Self { ready, timer })
    }

    /// Some(true) on publication, Some(false) on timeout. Fall back to the
    /// normal UI delay if a high-resolution wait is unavailable.
    pub fn wait(&mut self, delay: Duration) -> Option<bool> {
        let result = wait_for_event(self.timer.as_ref()?, self.ready.0.as_ref()?, delay);
        if result.is_none() {
            self.timer = None;
        }
        result
    }
}

enum Scheduling {
    Default,
    Multimedia(NonNull<core::ffi::c_void>),
    AboveNormal(i32),
}

/// Waits against the simulation's monotonic deadline using a private Win32 timer.
pub struct FrameDeadlineWaiter {
    timer: Option<OwnedHandle>,
    active: bool,
    resolution_requested: bool,
    scheduling: Scheduling,
    _thread_affinity: PhantomData<Rc<()>>,
}

impl FrameDeadlineWaiter {
    pub fn new() -> Self {
        Self {
            timer: high_resolution_timer(),
            active: false,
            resolution_requested: false,
            scheduling: Scheduling::Default,
            _thread_affinity: PhantomData,
        }
    }

    /// Keep the timer-resolution request and priority bump scoped to paced emulation.
    pub fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        self.active = active;
        unsafe {
            let thread = GetCurrentThread();
            if active {
                // This also covers muted sessions, where no audio device requests a finer clock.
                self.resolution_requested = timeBeginPeriod(1) == 0;
                // Register the game thread so it can run promptly after the timer signals.
                let mut task_index = 0;
                if let Some(handle) = NonNull::new(AvSetMmThreadCharacteristicsW(
                    GAMES_TASK.as_ptr(),
                    &mut task_index,
                )) {
                    self.scheduling = Scheduling::Multimedia(handle);
                } else {
                    let priority = GetThreadPriority(thread);
                    if priority < THREAD_PRIORITY_ABOVE_NORMAL
                        && SetThreadPriority(thread, THREAD_PRIORITY_ABOVE_NORMAL) != 0
                    {
                        self.scheduling = Scheduling::AboveNormal(priority);
                    }
                }
            } else {
                match std::mem::replace(&mut self.scheduling, Scheduling::Default) {
                    Scheduling::Multimedia(handle) => {
                        AvRevertMmThreadCharacteristics(handle.as_ptr());
                    }
                    Scheduling::AboveNormal(priority) => {
                        SetThreadPriority(thread, priority);
                    }
                    Scheduling::Default => {}
                }
                if self.resolution_requested {
                    timeEndPeriod(1);
                    self.resolution_requested = false;
                }
            }
        }
    }

    pub fn scheduling(&self) -> &'static str {
        match self.scheduling {
            Scheduling::Default => "default",
            Scheduling::Multimedia(_) => "MMCSS Games",
            Scheduling::AboveNormal(_) => "above normal",
        }
    }

    pub fn backend(&self) -> WaitBackend {
        if self.timer.is_some() {
            WaitBackend::HighResolutionTimer
        } else if self.resolution_requested {
            WaitBackend::OneMillisecondSleep
        } else {
            WaitBackend::SystemSleep
        }
    }

    pub fn wait_until(&mut self, deadline: Instant, wake: &crate::PauseWakeHandle) {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            if let (Some(timer), Some(event)) = (&self.timer, &wake.deadline_event.0) {
                if remaining > SPIN_TAIL {
                    match wait_for_event(timer, event, remaining - SPIN_TAIL) {
                        Some(true) => return,
                        Some(false) => continue,
                        None => self.timer = None,
                    }
                    continue;
                }
            } else if remaining > Duration::from_millis(2) {
                let sleep_ms = remaining.as_millis() as u64 - 1;
                std::thread::park_timeout(Duration::from_millis(sleep_ms));
                return;
            }
            spin_loop();
        }
    }
}

impl Default for FrameDeadlineWaiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FrameDeadlineWaiter {
    fn drop(&mut self) {
        self.set_active(false);
    }
}
