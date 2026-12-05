//! Mapper 545 — ST-80 (`545.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the `$F000-$FFFF` A5/A8 outer decode, the
//! `$4000` PRG redirect of bit 4, the WRAM window and the save-state round-trip
//! are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{LowMap, Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 545.
pub struct Mapper545 {
    core: Nes2Mmc3Core,
    /// `reg` — value of the last `$F000-$FFFF` write with A5 and A8 set.
    reg: u8,
    /// Board WRAM (`WRAM_init(info, 8)`).
    wram: Vec<u8>,
    /// The Kick Master scanline hack is active for the current PRG mapping.
    kick_master: bool,
}

impl Mapper545 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper545 {
        let bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let mut board = Mapper545 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            reg: 0,
            wram: vec![0u8; bytes],
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `Power`: the outer latch is *not* cleared (`reg` = 0 from construction).
    fn power(&mut self, cart: &mut CartData) {
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `Reset`.
    fn reset_board(&mut self, cart: &mut CartData) {
        self.reg = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    /// `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.map_wram();
        self.sync_prg(cart, 0x7F, 0);
        let chr_or = (i32::from(self.reg) << 7)
            | (if (self.reg & 0x04) == 0 { 0x40 } else { 0 });
        self.core.sync_chr(0x7F, chr_or);
        self.core.sync_mirror(cart);
    }

    /// `getPRGBank`: D3 redirects low bank halves to `$4000` while bit 4 is clear.
    fn prg_bank(&self, slot: u8) -> i32 {
        let result = self.core.prg_bank(slot);
        if (self.reg & 0x08) != 0 && (result & 0x10) == 0 {
            0x40 | (result & 0x0F)
        } else {
            ((i32::from(self.reg) << 4) & 0x30) | (result & 0x0F)
        }
    }

    /// `MMC3_syncPRG` plus the Kick Master detection.
    fn sync_prg(&mut self, cart: &mut CartData, and: i32, or: i32) {
        for slot in 0..4u8 {
            let bank = (self.prg_bank(slot) & and) | or;
            self.core.prg8[usize::from(slot)] = bank;
        }
        self.kick_master = kick_master_signature(&self.core, cart);
    }

    /// `MMC3_syncWRAM(0)`: the WRAM window is issued unconditionally.
    fn map_wram(&mut self) {
        if !self.wram.is_empty() {
            self.core.low = LowMap::Wram(0);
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

    /// `MMC3_readWRAM`.
    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        let allowed =
            (self.core.a001b & 0x80) != 0 || self.core.mmc3_type == MMC3_TYPE_AX5202P;
        if !allowed {
            return (addr >> 8) as u8;
        }
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            LowMap::Wram(page) => self.wram_read(page, addr),
            LowMap::Nothing => 0,
        }
    }

    /// `MMC3_writeWRAM`: this board has no outer-register callback.
    fn write_low(&mut self, addr: u16, value: u8) {
        let gate = ((self.core.a001b & 0x80) != 0
            || self.core.mmc3_type == MMC3_TYPE_AX5202P)
            && (self.core.a001b & 0x40) == 0;
        if !gate {
            return;
        }
        if let LowMap::Wram(page) = self.core.low {
            self.wram_write(page, addr, value);
        }
    }

    /// `writeReg`: A5 and A8 decode the outer latch, everything else is MMC3.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0xF000 && (addr & 0x020) != 0 && (addr & 0x100) != 0 {
            self.reg = value;
            self.sync(cart);
        } else if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bool(self.kick_master);
        w.write_sized_bytes(&self.wram);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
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

impl Mapper for Mapper545 {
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
        self.reset_board(cart);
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
            return;
        }
        if addr < 0x8000 {
            self.write_low(addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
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
