//! Recovery of unfinished software copier transfers on a console reset.

use super::BOOTSTRAP;
use crate::error::EmuResult;
use crate::mappers::CpuBusCtx;
use crate::savestate::{StateReader, StateWriter};

/// The installed trampoline calls $7003 and then jumps through the game's
/// reset vector. Until that jump the copier may still be relocating code or
/// patching the very vector the CPU would use on RESET.
pub(crate) fn interrupted_trainer(core: &mut crate::machine_core::MachineCore) -> Option<u16> {
    let cart = &core.bus.cart.data;
    if !cart.trainer || cart.trainer_data.len() < 512 {
        return None;
    }
    let entry: u16 = match (cart.mapper_number, cart.submapper) {
        (6 | 8, _) | (12, 1) => 0x5000,
        (561 | 562, _) => 0x0500,
        // SMC boards jump to the trainer directly, without a JSR frame.
        // Preserve that entry only until the first opcode has run.
        (17, _) if core.cpu.cycle == 7 => {
            return core
                .bus
                .cart
                .mapper
                .hard_reset_pc(cart)
                .filter(|pc| *pc == core.cpu.pc);
        }
        _ => return None,
    };
    let pc = core.cpu.pc;
    let bus = &mut core.bus;
    let installed = (0..6u16).all(|n| bus.peek(entry + n) == BOOTSTRAP[usize::from(n)]);
    if pc == entry || pc == entry + 3 {
        return installed.then_some(pc);
    }
    if pc < 0x6000 {
        return None;
    }
    // Some initializers relocate to $6000-$7FFF or call a helper in PRG.
    // The saved return address must still be on the active stack.
    let stacked = u16::from_le_bytes([bus.ram[0x1FC], bus.ram[0x1FD]]);
    let booting = installed && core.cpu.s <= 0xFB && stacked == entry + 2;
    // A trainer can be overwritten by normal game RAM. A PC in that
    // region alone is not sufficient evidence of an interrupted transfer.
    let nmi = u16::from_le_bytes([bus.peek(0xFFFA), bus.peek(0xFFFB)]);
    let copying = (pc < 0x8000 || (nmi >= 0x8000 && bus.peek(nmi) == 0x4C && pc >> 9 == nmi >> 9))
        && copying_tiles(bus, pc);
    if copying && nmi >= 0x8000 {
        // The PRG-resident variant has a different guard address from
        // the dormant one in the trainer image. Check its live NMI path.
        let target =
            u16::from_le_bytes([bus.peek(nmi.wrapping_add(1)), bus.peek(nmi.wrapping_add(2))]);
        if bus.peek(nmi) == 0x4C && (0x8001..=0xFFFB).contains(&target) {
            let handler: [u8; 6] = std::array::from_fn(|i| bus.peek(target - 1 + i as u16));
            if let [0x40, 0x2C, lo, 0x70, 0x30, 0xFA] = handler {
                let addr = 0x7000 | u16::from(lo);
                if bus.peek(addr) == 0x80 {
                    let cart = &mut bus.cart;
                    cart.mapper
                        .cpu_write_wram(&mut cart.data, addr, 0, &CpuBusCtx::default());
                }
            }
        }
    }
    let cart = &mut bus.cart;
    let restart = cart
        .mapper
        .interrupt_trainer(&mut cart.data, booting, copying);
    restart.then_some(entry)
}

fn copying_tiles(bus: &crate::bus::Bus, pc: u16) -> bool {
    let code: [u8; 48] =
        std::array::from_fn(|n| bus.peek(pc.wrapping_sub(24).wrapping_add(n as u16)));
    code.windows(9).any(|w| {
        matches!(
            w,
            [0xB9, _, _, 0x8D, 7, 0x20, 0xC8, 0xD0, 0xF7]
                | [_, 0xB1, _, 0x8D, 7, 0x20, 0xC8, 0xD0, 0xF8]
        )
    })
}

/// PRG wiring at the one-shot handoff to the game. Later calls into the
/// trainer can temporarily map tile data in place of executable code.
#[derive(Clone, Copy, Default)]
pub(crate) struct CopierBoot {
    pub ready: bool,
    pub prg: [u8; 4],
    pub mc1: u8,
    pub mc2: u8,
    pub ext: u8,
    pub latch: u8,
}

impl CopierBoot {
    pub fn save(self, w: &mut StateWriter) {
        w.write_bytes(b"CPBK");
        w.write_bool(self.ready);
        w.write_bytes(&self.prg);
        w.write_bytes(&[self.mc1, self.mc2, self.ext, self.latch]);
    }

    pub fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        if !r.consume_prefix(b"CPBK") {
            return Ok(Self::default());
        }
        let mut boot = Self {
            ready: r.read_bool()?,
            ..Self::default()
        };
        r.read_into(&mut boot.prg)?;
        boot.mc1 = r.read_u8()?;
        boot.mc2 = r.read_u8()?;
        boot.ext = r.read_u8()?;
        boot.latch = r.read_u8()?;
        Ok(boot)
    }
}

/// Copier compatibility. The RAM trainer can suppress NMIs while it copies
/// CHR bytes through $2007. If RESET interrupts the copy, the CPU discards
/// the return address and the instruction releasing the guard never runs.
/// Recognise only a live guard in the installed trainer, leaving game RAM,
/// PRG patches and the one-shot bootstrap untouched.
pub(crate) fn release_copy_guard(trainer: &[u8], wram: &mut [u8]) {
    let Some(code) = trainer.get(..512) else {
        return;
    };
    // Some units relocate the NMI trampoline to another page of work RAM.
    let base = match code[..3] {
        [0x4C, _, hi @ 0x60..=0x6F] => u16::from(hi) << 8,
        _ => 0x7000,
    };
    let start = usize::from(base - 0x6000);
    let Some(live) = wram.get_mut(start..start + 512) else {
        return;
    };
    if base != 0x7000 && live[..3] != code[..3] {
        return;
    }
    for i in 0..code.len() {
        // Branch back to RTI, optionally restoring P or A first.
        let (lo, hi, len, nonzero) = match code[i..] {
            [0x40, 0x2C, lo, hi, 0x30, 0xFA, ..] => (lo, hi, 6, false),
            [0x40, 0x2C, 0, 1, 0x30, _, 0x2C, lo, hi, 0x30, 0xF5, ..] => (lo, hi, 11, false),
            [0x28, 0x40, 0x08, 0x2C, lo, hi, 0x30, 0xF8, ..] => (lo, hi, 8, false),
            [0x68, 0x40, 0x48, 0xAD, lo, hi, 0xD0, 0xF8, ..] => (lo, hi, 8, true),
            [0x68, 0x40, 0x48, 0x20, off, 0x71, 0xD0, 0xF8, ..] => {
                let sub = 0x100 + usize::from(off);
                let [0xA5, _, 0xF0, 4, 0xAD, lo, hi, 0x60, ..] = code[sub..] else {
                    continue;
                };
                if code[sub..sub + 8] != live[sub..sub + 8] {
                    continue;
                }
                (lo, hi, 8, true)
            }
            _ => continue,
        };
        let addr = u16::from_le_bytes([lo, hi]);
        if !(base..base + 512).contains(&addr) || code[i..i + len] != live[i..i + len] {
            continue;
        }
        let flag = usize::from(addr - base);
        // BIT/BMI guards use $00 or $7F as their idle value. LDA/BNE
        // guards require zero. Do not restore unrelated scratch bytes.
        if (nonzero && code[flag] == 0 && live[flag] != 0)
            || (!nonzero && matches!(code[flag], 0 | 0x7F) && live[flag] & 0x80 != 0)
        {
            live[flag] = code[flag];
        }
    }
}

/// The CHR cache is updated *before* the $2007 loop. Make the next
/// comparison miss if RESET interrupted the upload.
pub(crate) fn discard_partial_page(trainer: &[u8], wram: &mut [u8]) {
    // Some trainers compare a complete six-register CHR set before
    // uploading any tiles. Invalidate its first entry, just as at boot,
    // so the next NMI repeats the unfinished upload.
    let Some(live) = wram.get_mut(0x1000..0x1200) else {
        return;
    };
    for (i, init) in trainer.windows(11).enumerate() {
        if let [0xA2, 5, 0xA9, 0xFF, 0x9D, off, 0x71, 0xCA, 0x10, 0xFA, 0x60] = init {
            if live.get(i..i + 11) == Some(init) && live.windows(3).any(|w| w == [0xDD, *off, 0x71])
            {
                live[0x100 + usize::from(*off)] = 0xFF;
            }
        }
    }
    // The four-slot variant tracks both page -> slot and slot -> page.
    let [0x4C, entry, 0x70, ..] = trainer else {
        return;
    };
    let entry = usize::from(*entry);
    let Some([0x08, 0xCD, var, 0x70, 0xF0, 0x30, 0x8D, dst, 0x70]) = trainer.get(entry..entry + 9)
    else {
        return;
    };
    let base = usize::from(*var);
    if var != dst
        || live[entry..entry + 9] != trainer[entry..entry + 9]
        || trainer.get(base..base + 9) != Some(&[0xFF, 0xFF, 0xFF, 0, 0, 16, 16, 16, 16])
        || trainer.get(base + 9..base + 25) != Some(&[0x80; 16])
    {
        return;
    }
    let cache = &mut live[base..base + 25];
    let page = cache[0] & 15;
    let slot = cache[3];
    if slot < 4
        && cache[4] == slot
        && cache[5 + usize::from(slot)] == page
        && cache[9 + usize::from(page)] == slot
    {
        cache[0] = 0xFF;
        cache[4] = (slot + 1) & 3;
        cache[5 + usize::from(slot)] = 16;
        cache[9 + usize::from(page)] = 0x80;
    }
}
