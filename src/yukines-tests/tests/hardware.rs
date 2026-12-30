//! Input, expansion devices and console variants.

mod input_controller_shift;
mod input_devices;
mod input_expansion;
mod input_fourscore_overclock;
mod input_zapper_arkanoid;
mod learning_computers;
mod pc95_ce_basic;
mod peripherals_stage1;
mod peripherals_stage2;
mod peripherals_stage3;
mod retro_hardware;
mod um6578;
mod vt_m0;
mod vt_m1;
mod vt_m2;
mod vt_m3;
mod vt_m4;
mod vt_m5;
mod yuxing;

// The two peripheral layout tests temporarily replace the shared catalogs.
// Restore the default before releasing the lock, including during unwinding.
struct LocaleGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl LocaleGuard {
    fn acquire() -> Self {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        Self {
            _lock: LOCK.lock().unwrap_or_else(|e| e.into_inner()),
        }
    }
}

impl Drop for LocaleGuard {
    fn drop(&mut self) {
        yukines_desktop::i18n::set_locales_dir(None);
        let _ = yukines_desktop::i18n::set_language("en");
    }
}
