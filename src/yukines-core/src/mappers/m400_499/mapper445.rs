//! Mapper 445 — DG574B (`boards/445.c`).
//!
//! One MMC3 core plus a VRC4 core and a discrete NROM/UNROM/CNROM latch,
//! selected by the two outer registers written through `$5000-$5FFF`:
//! `EXPREGS[2]` bits 3-5 pick the latch overlays, `EXPREGS[3]` bit 4 the VRC4
//! and its address-line wiring, everything else stays on the MMC3. The board's
//! WRAM chip is not populated, so `$6000-$7FFF` only returns the open-bus
//! latch value that the personality decoder produces.

use crate::error::EmuResult;
use crate::mappers::common::asic::{Asic, AsicMmC3, Latch, Vrc24};
use crate::mappers::common::nes2_mmc3::{mirror_code, mirror_from_code};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 445.
pub struct Mapper445 {
    /// `EXPREGS[0..8]`: `$5000-$5FFF` register file.
    exp: [u8; 8],
    /// `pad`: DIP value, incremented by the reset button (`+0x40`).
    pad: u8,
    /// Personality that currently owns `$8000-$FFFF`.
    active: Asic,
    /// `boards/asic_mmc3.c` register file.
    mmc3: AsicMmC3,
    /// `boards/asic_vrc2and4.c` in VRC4 mode.
    vrc24: Vrc24,
    /// `boards/asic_latch.c` (NROM/UNROM/CNROM).
    latch: Latch,
    /// Four 8 KiB PRG windows.
    prg8: [i32; 4],
    /// Eight 1 KiB CHR windows (this board has no private CHR RAM).
    chr1k: [i32; 8],
    /// Cached mirroring state.
    mirror: Mirroring,
}

impl Mapper445 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper445 {
        let mut board = Mapper445 {
            exp: [0; 8],
            pad: 0,
            active: Asic::Mmc3Asic,
            mmc3: AsicMmC3::new(),
            vrc24: Vrc24::new(),
            latch: Latch::new(),
            prg8: [0; 4],
            chr1k: [0; 8],
            mirror: Mirroring::Horizontal,
        };
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.mmc3.clear();
        self.latch.clear();
        self.vrc24.clear();
        self.exp = [0; 8];
        self.pad = 0;
        self.active = Asic::Mmc3Asic;
        self.sync(cart);
    }

    fn clear_irqs(&mut self) {
        self.mmc3.irq_asserted = false;
        self.vrc24.irq_asserted = false;
    }

    /// `445.c` `applyMode`: picks the personality from `EXPREGS[2]`/`[3]`.
    fn apply_mode(&mut self, cart: &mut CartData, clear: bool) {
        if ((self.exp[2] >> 3) & 7) >= 5 {
            self.active = Asic::Latch;
            if clear {
                self.latch.clear();
            }
        } else if (self.exp[3] & 0x10) != 0 {
            self.active = Asic::Vrc4;
            let (a0, a1) = if (self.exp[3] & 0x01) != 0 {
                (0x0A, 0x05)
            } else {
                (0x05, 0x0A)
            };
            self.vrc24.configure(true, a0, a1, true);
            if clear {
                self.vrc24.clear();
            }
        } else {
            self.active = Asic::Mmc3Asic;
            if clear {
                self.mmc3.clear();
            }
        }
        self.sync(cart);
    }

    /// `445.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let prg_and = (0x7F >> (self.exp[2] & 7)) & 0x1F;
        let chr_and = (0x3FF >> ((self.exp[2] >> 3) & 7)) & 0xFF;
        let prg_or = i32::from(self.exp[0]) & !prg_and;
        let chr_or = (i32::from(self.exp[1]) << 3) & !chr_and;
        if (prg_and & 0x04) != 0 {
            if (self.exp[3] & 0x10) != 0 {
                self.vrc24_sync_prg(prg_and, prg_or);
            } else {
                self.mmc3_sync_prg(prg_and, prg_or);
            }
        } else {
            for slot in 0..4u8 {
                self.prg8[usize::from(slot)] = (i32::from(slot) & prg_and) | prg_or;
            }
        }
        if (chr_and & 0x20) != 0 {
            if (self.exp[3] & 0x10) != 0 {
                self.vrc24_sync_chr(chr_and, chr_or);
            } else {
                self.mmc3_sync_chr(chr_and, chr_or);
            }
        } else {
            let and = chr_and >> 3;
            let or = chr_or >> 3;
            self.sc8((i32::from(self.latch.data) & and) | or);
        }
        let code = if (self.exp[3] & 0x10) != 0 {
            self.vrc24.mirroring_code()
        } else if (self.mmc3.mirroring & 1) != 0 {
            0
        } else {
            1
        };
        self.set_mirror_code(cart, code);
    }

    fn mmc3_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.mmc3.prg_bank(slot) & and) | or;
        }
    }

    fn mmc3_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] = (self.mmc3.chr_bank(slot) & and) | or;
        }
    }

    fn vrc24_sync_prg(&mut self, and: i32, or: i32) {
        for slot in 0..4u8 {
            self.prg8[usize::from(slot)] = (self.vrc24.prg_bank(slot) & and) | or;
        }
    }

    fn vrc24_sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            self.chr1k[usize::from(slot)] =
                (i32::from(self.vrc24.chr[usize::from(slot)]) & and) | or;
        }
    }

    /// `setchr8`.
    fn sc8(&mut self, bank: i32) {
        for (offset, slot) in self.chr1k.iter_mut().enumerate() {
            *slot = bank * 8 + offset as i32;
        }
    }

    fn set_mirror(&mut self, cart: &mut CartData, mirror: Mirroring) {
        self.mirror = mirror;
        cart.mirroring = mirror;
    }

    fn set_mirror_code(&mut self, cart: &mut CartData, code: u8) {
        self.set_mirror(cart, mirror_from_code(code));
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 13) & 3) as usize;
        cart.read_prg_bank(self.prg8[slot], 8192, usize::from(addr & 0x1FFF))
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = ((addr >> 10) & 7) as usize;
        cart.read_chr_bank(self.chr1k[slot], 1024, usize::from(addr & 0x3FF))
    }

    fn write_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let slot = ((addr >> 10) & 7) as usize;
        cart.write_chr_bank(self.chr1k[slot], 1024, usize::from(addr & 0x3FF), value);
    }

    /// `$6000-$7FFF` of the active personality. The board WRAM chip is absent,
    /// so every branch resolves to the (empty) WRAM window.
    fn read_low(&self, addr: u16) -> u8 {
        match self.active {
            Asic::Mmc3Asic => {
                if (self.mmc3.wram & 0x80) != 0 {
                    0
                } else {
                    (addr >> 8) as u8
                }
            }
            Asic::Vrc4 => (addr >> 8) as u8,
            _ => 0,
        }
    }

    /// `$8000-$FFFF` read of the active personality.
    fn read_rom(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (self.exp[0] & 0xC0) != 0 && (self.exp[0] & 0xC0) == self.pad {
            ctx.open_bus
        } else {
            self.read_prg(cart, addr)
        }
    }

    /// `MMC3_writeReg` of `asic_mmc3.c` without the trailing sync.
    fn mmc3_reg_state(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.mmc3.index = value,
            0x8001 => self.mmc3.regs[(self.mmc3.index & 7) as usize] = value,
            0xA000 => self.mmc3.mirroring = value,
            0xA001 => self.mmc3.wram = value,
            0xC000 => self.mmc3.reload_value = value,
            0xC001 => {
                self.mmc3.reload_request = true;
                self.mmc3.counter = 0;
            }
            0xE000 => {
                self.mmc3.irq_asserted = false;
                self.mmc3.irq_enable = false;
            }
            0xE001 => self.mmc3.irq_enable = true,
            _ => {}
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match self.active {
            Asic::Latch => {
                self.latch.address = addr;
                self.latch.data = value;
                if (self.exp[3] & 0x10) != 0 {
                    self.vrc24.write(addr, value);
                } else {
                    self.mmc3_reg_state(addr, value);
                }
                self.sync(cart);
            }
            Asic::Vrc4 => {
                self.vrc24.write(addr, value);
                self.sync(cart);
            }
            _ => {
                self.mmc3_reg_state(addr, value);
                if addr < 0xC000 {
                    self.sync(cart);
                }
            }
        }
    }

    /// `$5000-$5FFF`: `EXPREGS[A & 3] = V`, with `EXPREGS[3]` re-applying the
    /// personality and `EXPREGS[3]` bit 5 locking the register file.
    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x5000..0x6000).contains(&addr) && (self.exp[3] & 0x20) == 0 {
            self.exp[(addr & 3) as usize] = value;
            if (addr & 3) == 3 {
                self.apply_mode(cart, true);
            }
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper445 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted || self.vrc24.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.clear_irqs();
        self.exp = [0; 8];
        self.pad = self.pad.wrapping_add(0x40);
        self.apply_mode(cart, true);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.clear_irqs();
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(addr);
        }
        self.read_rom(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(addr);
        }
        self.read_rom(cart, addr, ctx)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
            return;
        }
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, val);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.active == Asic::Vrc4 {
            self.vrc24.tick();
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        if self.active == Asic::Mmc3Asic {
            self.mmc3.clock(true);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.exp);
        w.write_u8(self.pad);
        w.write_u8(asic_code(self.active));
        w.write_u8(self.mmc3.index);
        w.write_bytes(&self.mmc3.regs);
        w.write_u8(self.mmc3.mirroring);
        w.write_u8(self.mmc3.wram);
        w.write_u8(self.mmc3.reload_value);
        w.write_bool(self.mmc3.reload_request);
        w.write_bool(self.mmc3.irq_enable);
        w.write_u8(self.mmc3.counter);
        w.write_bool(self.mmc3.irq_asserted);
        w.write_u16(self.latch.address);
        w.write_u8(self.latch.data);
        w.write_bytes(&self.vrc24.prg);
        for bank in self.vrc24.chr {
            w.write_u16(bank);
        }
        w.write_u8(self.vrc24.mirroring);
        w.write_u8(self.vrc24.misc);
        w.write_bool(self.vrc24.is_vrc4);
        w.write_u16(self.vrc24.pin_a0);
        w.write_u16(self.vrc24.pin_a1);
        w.write_bool(self.vrc24.use_repeat);
        w.write_u8(self.vrc24.latch);
        w.write_u8(self.vrc24.mode);
        w.write_u8(self.vrc24.count);
        w.write_i16(self.vrc24.cycles);
        w.write_u8(self.vrc24.pins);
        w.write_bool(self.vrc24.irq_asserted);
        for bank in self.prg8 {
            w.write_i32(bank);
        }
        for bank in self.chr1k {
            w.write_i32(bank);
        }
        w.write_u8(mirror_code(self.mirror));
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        self.pad = r.read_u8()?;
        self.active = asic_from(r.read_u8()?);
        self.mmc3.index = r.read_u8()?;
        r.read_into(&mut self.mmc3.regs)?;
        self.mmc3.mirroring = r.read_u8()?;
        self.mmc3.wram = r.read_u8()?;
        self.mmc3.reload_value = r.read_u8()?;
        self.mmc3.reload_request = r.read_bool()?;
        self.mmc3.irq_enable = r.read_bool()?;
        self.mmc3.counter = r.read_u8()?;
        self.mmc3.irq_asserted = r.read_bool()?;
        self.latch.address = r.read_u16()?;
        self.latch.data = r.read_u8()?;
        r.read_into(&mut self.vrc24.prg)?;
        for bank in &mut self.vrc24.chr {
            *bank = r.read_u16()?;
        }
        self.vrc24.mirroring = r.read_u8()?;
        self.vrc24.misc = r.read_u8()?;
        self.vrc24.is_vrc4 = r.read_bool()?;
        self.vrc24.pin_a0 = r.read_u16()?;
        self.vrc24.pin_a1 = r.read_u16()?;
        self.vrc24.use_repeat = r.read_bool()?;
        self.vrc24.latch = r.read_u8()?;
        self.vrc24.mode = r.read_u8()?;
        self.vrc24.count = r.read_u8()?;
        self.vrc24.cycles = r.read_i16()?;
        self.vrc24.pins = r.read_u8()?;
        self.vrc24.irq_asserted = r.read_bool()?;
        for bank in &mut self.prg8 {
            *bank = r.read_i32()?;
        }
        for bank in &mut self.chr1k {
            *bank = r.read_i32()?;
        }
        self.mirror = mirror_from_code(r.read_u8()?);
        cart.mirroring = self.mirror;
        Ok(())
    }
}

fn asic_code(asic: Asic) -> u8 {
    match asic {
        Asic::Latch => 3,
        Asic::Vrc4 => 5,
        _ => 1,
    }
}

fn asic_from(code: u8) -> Asic {
    match code {
        3 => Asic::Latch,
        5 => Asic::Vrc4,
        _ => Asic::Mmc3Asic,
    }
}
