//! Mapper 516 — Brilliant Com Cocoma Pack (`516.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the A4 outer decode, the `$8000-$FFFF`
//! write override that replaces the legacy IRQ handler, the `$A001`-blind WRAM
//! handlers and the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 516.
pub struct Mapper516 {
    core: Nes2Mmc3Core,
    /// `EXPREGS[0]`: A0-A3 of the last `$x010-$x01F` write.
    exp0: u8,
    /// `UNIFchrrama`: the cartridge CHR is RAM and is seeded with bank 0.
    chr_ram_cart: bool,
    /// The Kick Master scanline hack is active for the current PRG mapping.
    kick_master: bool,
}

impl Mapper516 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper516 {
        let mut board = Mapper516 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            exp0: 0,
            chr_ram_cart: cart.chr_is_ram,
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `M516Power`.
    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        if self.chr_ram_cart {
            self.core.set_chr8(0);
        }
        self.core.a001b = 0;
        self.core.a000b = 0;
        self.core.set_mirror(cart, Mirroring::Vertical);
        self.reg_reset(cart);
    }

    /// `MMC3RegReset`: `$A000`/`$A001` survive a soft reset.
    fn reg_reset(&mut self, cart: &mut CartData) {
        self.core.irq_count = 0;
        self.core.irq_latch = 0;
        self.core.irq_enabled = false;
        self.core.cmd = 0;
        self.core.regs = [0, 2, 4, 5, 6, 7, 0, 1];
        self.fix_prg(cart, 0);
        self.fix_chr(cart, 0);
    }

    /// `M516PW`.
    fn pwrap(&mut self, addr: u16, value: u8) {
        self.core.set_prg8(
            addr,
            (i32::from(value) & 0x0F) | ((i32::from(self.exp0) << 4) & 0x30),
        );
    }

    /// `M516CW`.
    fn cwrap(&mut self, addr: u16, value: u8) {
        self.core.set_chr1(
            addr,
            (i32::from(value) & 0x7F) | ((i32::from(self.exp0) << 5) & 0x180),
        );
    }

    /// `GENMWRAP`: latch `$A000` and re-derive the mirroring.
    fn gen_mwrap(&mut self, cart: &mut CartData, value: u8) {
        self.core.a000b = value;
        let mirror = mirror_from_a000(value);
        self.core.set_mirror(cart, mirror);
    }

    /// `FixMMC3PRG`.
    fn fix_prg(&mut self, cart: &mut CartData, value: u8) {
        let regs = self.core.regs;
        if (value & 0x40) != 0 {
            self.pwrap(0xC000, regs[6]);
            self.pwrap(0x8000, 0xFE);
        } else {
            self.pwrap(0x8000, regs[6]);
            self.pwrap(0xC000, 0xFE);
        }
        self.pwrap(0xA000, regs[7]);
        self.pwrap(0xE000, 0xFF);
        self.kick_master = kick_master_signature(&self.core, cart);
    }

    /// `FixMMC3CHR`.
    fn fix_chr(&mut self, cart: &mut CartData, value: u8) {
        let cbase: u16 = if (value & 0x80) != 0 { 0x1000 } else { 0 };
        let regs = self.core.regs;
        self.cwrap(cbase, regs[0] & !1);
        self.cwrap(cbase ^ 0x0400, regs[0] | 1);
        self.cwrap(cbase ^ 0x0800, regs[1] & !1);
        self.cwrap(cbase ^ 0x0C00, regs[1] | 1);
        self.cwrap(cbase ^ 0x1000, regs[2]);
        self.cwrap(cbase ^ 0x1400, regs[3]);
        self.cwrap(cbase ^ 0x1800, regs[4]);
        self.cwrap(cbase ^ 0x1C00, regs[5]);
        let a000b = self.core.a000b;
        self.gen_mwrap(cart, a000b);
    }

    /// `MMC3_CMDWrite`.
    fn cmd_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => {
                if (value & 0x40) != (self.core.cmd & 0x40) {
                    self.fix_prg(cart, value);
                }
                if (value & 0x80) != (self.core.cmd & 0x80) {
                    self.fix_chr(cart, value);
                }
                self.core.cmd = value;
            }
            0x8001 => {
                let cbase: u16 = if (self.core.cmd & 0x80) != 0 { 0x1000 } else { 0 };
                let reg = usize::from(self.core.cmd & 7);
                self.core.regs[reg] = value;
                match self.core.cmd & 7 {
                    0 => {
                        self.cwrap(cbase, value & !1);
                        self.cwrap(cbase ^ 0x0400, value | 1);
                    }
                    1 => {
                        self.cwrap(cbase ^ 0x0800, value & !1);
                        self.cwrap(cbase ^ 0x0C00, value | 1);
                    }
                    2 => self.cwrap(cbase ^ 0x1000, value),
                    3 => self.cwrap(cbase ^ 0x1400, value),
                    4 => self.cwrap(cbase ^ 0x1800, value),
                    5 => self.cwrap(cbase ^ 0x1C00, value),
                    6 => {
                        if (self.core.cmd & 0x40) != 0 {
                            self.pwrap(0xC000, value);
                        } else {
                            self.pwrap(0x8000, value);
                        }
                    }
                    7 => self.pwrap(0xA000, value),
                    _ => {}
                }
            }
            0xA000 => self.gen_mwrap(cart, value),
            0xA001 => self.core.a001b = value,
            _ => {}
        }
    }

    /// `M516Write`: A4 decodes the outer latch, then the MMC3 handler runs.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0x10) != 0 {
            self.exp0 = (addr & 0xF) as u8;
            let cmd = self.core.cmd;
            self.fix_prg(cart, cmd);
            self.fix_chr(cart, cmd);
        }
        self.cmd_write(cart, addr, value);
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.exp0);
        w.write_bool(self.kick_master);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        Ok(())
    }
}

/// The Kick Master / Shougi Meikan multicart scanline signature, tested in the
/// visible PRG mapping after every PRG re-sync.
fn kick_master_signature(core: &Nes2Mmc3Core, cart: &CartData) -> bool {
    core.read_prg(cart, 0xF885) == 0xA2
        && core.read_prg(cart, 0xF886) == 0x08
        && core.read_prg(cart, 0xF887) == 0xCA
        && core.read_prg(cart, 0xF888) == 0xD0
        && core.read_prg(cart, 0xF894) == 0x20
        && core.read_prg(cart, 0xF895) == 0xA7
        && core.read_prg(cart, 0xF896) == 0xFA
        && core.read_prg(cart, 0xF897) == 0xAD
}

impl Mapper for Mapper516 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg_reset(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return 0;
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        if self.kick_master && ctx.scanline == 238 {
            self.core.clock_irq_counter();
        }
        self.core.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.load(cart, r)
    }
}
