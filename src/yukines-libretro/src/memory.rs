//! Memory windows retained by the frontend for the lifetime of a loaded game.
use crate::core::LibretroCore;
use crate::sys::*;
use crate::with_core;
use std::ffi::c_void;

impl LibretroCore {
    /// Bank changes must not invalidate an address already cached by the host.
    pub fn refresh_banked_ram(&mut self) {
        if self.banked_ram.is_empty() {
            return;
        }
        let bank = self.session.banked_work_ram().unwrap_or_default();
        let len = bank.len().min(self.banked_ram.len());
        self.banked_ram[..len].copy_from_slice(&bank[..len]);
        self.banked_ram[len..].fill(0);
    }

    fn descriptors(&mut self) -> Vec<retro_memory_descriptor> {
        let mut out = Vec::new();
        let ram = self.session.system_ram_slice_mut();
        describe(&mut out, ram, 0, 0);
        let battery = self.session.cart_info().is_some_and(|info| info.battery);
        if let Some((start, ram)) = self.session.extra_cpu_ram_mut() {
            let saved = if battery && start >= 0x6000 {
                ram.len()
            } else {
                0
            };
            describe(&mut out, ram, usize::from(start), saved);
        }
        if !self.banked_ram.is_empty() {
            let saved = if battery { self.banked_ram.len() } else { 0 };
            describe(&mut out, &mut self.banked_ram, 0x6000, saved);
        } else if let Some((ram, saved)) = self.session.work_ram_window_mut() {
            describe(&mut out, ram, 0x6000, saved);
        }
        out
    }
}

/// With select=0, each span must be a power of two and correctly aligned.
/// In particular, the FDS RAM adapter starts at $6000 and ends at $DFFF.
fn describe(out: &mut Vec<retro_memory_descriptor>, ram: &mut [u8], base: usize, saved: usize) {
    let ptr = ram.as_mut_ptr().cast();
    let mut offset = 0;
    for (end, flags) in [
        (saved, RETRO_MEMDESC_SAVE_RAM),
        (ram.len(), RETRO_MEMDESC_SYSTEM_RAM),
    ] {
        while offset < end {
            let start = base + offset;
            let shift = (end - offset).ilog2().min(start.trailing_zeros());
            let len = 1usize << shift;
            out.push(retro_memory_descriptor {
                flags,
                ptr,
                offset,
                start,
                select: 0,
                disconnect: 0,
                len,
                addrspace: std::ptr::null(),
            });
            offset += len;
        }
    }
}

pub fn publish() {
    // A frontend can query retro_get_memory_data from the callback. Release
    // the core lock first. The frontend copies descriptors during the call.
    let Some((environment, descriptors)) = with_core(None, |core| {
        let env = core.callbacks.environment?;
        core.loaded.then(|| (env, core.descriptors()))
    }) else {
        return;
    };
    let mut map = retro_memory_map {
        descriptors: descriptors.as_ptr(),
        num_descriptors: descriptors.len() as u32,
    };
    unsafe {
        environment(
            RETRO_ENVIRONMENT_SET_MEMORY_MAPS,
            (&mut map as *mut retro_memory_map).cast::<c_void>(),
        );
    }
}
