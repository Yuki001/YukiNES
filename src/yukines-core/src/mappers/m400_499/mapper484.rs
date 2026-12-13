//! Mapper 484 — ESTIQUE (`484.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the legacy `boards/mmc3.c` register file
//! with its two separate `$8000-$BFFF`/`$C000-$FFFF` handlers, the `$5000` PRG
//! block lock, the `$6000-$7FFF` WRAM handlers that never consult `$A001`, and
//! the save-state round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, LowMap, Nes2Mmc3Core, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 484.
pub struct Mapper484 {
    core: Nes2Mmc3Core,
    /// `EXPREGS[0]`: `$5000-$5FFF` PRG block latch (D7 locks it until power-on).
    exp0: u8,
    /// Board WRAM (`GenMMC3_Init`'s `wram` parameter).
    wram: Vec<u8>,
    /// `UNIFchrrama`: the cartridge CHR is RAM and is seeded with bank 0.
    chr_ram_cart: bool,
    /// Battery-backed WRAM is not cleared at power-on.
    battery: bool,
    /// The Kick Master scanline hack is active for the current PRG mapping.
    kick_master: bool,
}

impl Mapper484 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper484 {
        let bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let mut board = Mapper484 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            exp0: 0,
            wram: vec![0u8; (bytes / 1024) * 1024],
            chr_ram_cart: cart.chr_is_ram,
            battery: cart.battery,
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `Power`: the `$5000` latch resets, then `GenMMC3Power` runs.
    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        if self.chr_ram_cart {
            self.core.set_chr8(0);
        }
        self.core.a001b = 0;
        self.core.a000b = 0;
        self.core.set_mirror(cart, Mirroring::Vertical);
        if !self.wram.is_empty() {
            self.core.low = LowMap::Wram(0);
            if !self.battery {
                self.wram.fill(0);
            }
        }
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

    /// `PRGWrap`: `$5000` D7 selects the 256/512 KiB PRG address width.
    fn pwrap(&mut self, addr: u16, value: u8) {
        let and = if (self.exp0 & 0x80) != 0 { 0x1F } else { 0x3F };
        let or = (i32::from(self.exp0) << 5) & 0x20;
        self.core
            .set_prg8(addr, (i32::from(value) & and) | (or & !and));
    }

    /// `GENCWRAP`.
    fn cwrap(&mut self, addr: u16, value: u8) {
        self.core.set_chr1(addr, i32::from(value));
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

    /// `MMC3_IRQWrite`.
    fn irq_write(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0xC000 => self.core.irq_latch = value,
            0xC001 => self.core.irq_reload = true,
            0xE000 => {
                self.core.irq_asserted = false;
                self.core.irq_enabled = false;
            }
            0xE001 => self.core.irq_enabled = true,
            _ => {}
        }
    }

    /// `$5000-$5FFF`: the PRG block latch, locked while D7 is set.
    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x5000..0x6000).contains(&addr) && (self.exp0 & 0x80) == 0 {
            self.exp0 = value;
            let cmd = self.core.cmd;
            self.fix_prg(cart, cmd);
        }
    }

    fn wram_read(&self, page: i32, addr: u16) -> u8 {
        let banks = (self.wram.len() / 8192).max(1) as i32;
        let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_write(&mut self, page: i32, addr: u16, value: u8) {
        let banks = (self.wram.len() / 8192).max(1) as i32;
        let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    /// The legacy `CartBR` handler: never consults `$A001`.
    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            LowMap::Wram(page) => self.wram_read(page, addr),
            LowMap::Nothing => 0,
        }
    }

    /// The legacy `CartBW` handler: never consults `$A001`.
    fn write_low(&mut self, addr: u16, value: u8) {
        if let LowMap::Wram(page) = self.core.low {
            self.wram_write(page, addr, value);
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
            self.cmd_write(cart, addr, value);
        } else {
            self.irq_write(addr, value);
        }
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.exp0);
        w.write_bool(self.kick_master);
        w.write_sized_bytes(&self.wram);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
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

impl Mapper for Mapper484 {
    crate::mappers::private_ram!(wram);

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
            return self.read_low(cart, addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
            return;
        }
        if addr < 0x8000 {
            self.write_low(addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(addr, value);
    }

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
