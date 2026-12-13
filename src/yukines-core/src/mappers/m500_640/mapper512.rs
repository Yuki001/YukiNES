//! Mapper 512 — Zhonggguo Daheng (`512.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the `$4020-$5FFF` outer latch, the
//! board-private 8 KiB CHR RAM that also supplies four extra nametables while
//! the latch reads 1, the WRAM window and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    ChrSrc, LowMap, Nes2Mmc3Core, MMC3_TYPE_AX5202P,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 512.
pub struct Mapper512 {
    core: Nes2Mmc3Core,
    /// `reg` — value of the last `$4x00`/`$5x00` write with A8 set.
    reg: u8,
    /// Board WRAM (`CartRAM_init`/WRAM page).
    wram: Vec<u8>,
    /// Board CHR RAM (`CartRAM_init(info, 8, 8)`): CHR pages or nametables.
    chr_ram: Vec<u8>,
    /// `CHRRAMSIZE / 1024 - 1`.
    chr_ram_mask: i32,
    /// The Kick Master scanline hack is active for the current PRG mapping.
    kick_master: bool,
}

impl Mapper512 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper512 {
        let wram_bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let chr_ram_bytes = if cart.chr_rom_size == 0 {
            0
        } else if cart.nes2 {
            cart.chr_ram_size
        } else {
            8192
        };
        let chr_ram = vec![0u8; chr_ram_bytes];
        let chr_ram_mask = if chr_ram.is_empty() {
            0
        } else {
            (chr_ram.len() / 1024) as i32 - 1
        };
        let mut board = Mapper512 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            reg: 0,
            wram: vec![0u8; wram_bytes],
            chr_ram,
            chr_ram_mask,
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.reg = 0;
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
        self.sync_prg(cart, 0x3F, 0);
        self.map_wram();
        if (self.reg & 0x02) != 0 {
            self.set_chr4r(0x0000, 0);
            self.set_chr4r(0x1000, 0);
        } else {
            self.core.sync_chr(0xFF, 0);
        }
        if self.reg == 1 {
            self.core.set_mirror(cart, Mirroring::FourScreen);
        } else {
            self.core.sync_mirror(cart);
        }
    }

    /// `MMC3_syncPRG` plus the Kick Master detection.
    fn sync_prg(&mut self, cart: &mut CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.kick_master = kick_master_signature(&self.core, cart);
    }

    /// `MMC3_syncWRAM(0)`: the WRAM window is issued unconditionally.
    fn map_wram(&mut self) {
        if !self.wram.is_empty() {
            self.core.low = LowMap::Wram(0);
        }
    }

    /// `setchr4r(0x10, A, V)`.
    fn set_chr4r(&mut self, addr: u16, bank: i32) {
        if self.chr_ram.is_empty() {
            return;
        }
        let mask4 = (self.chr_ram.len() / 4096) as i32 - 1;
        let base = (bank & mask4.max(0)) * 4;
        let slot = (((addr >> 10) & 7) as usize).min(4);
        for offset in 0..4usize {
            let page = (base + offset as i32) & self.chr_ram_mask;
            self.core.chr1k[slot + offset] = ChrSrc::Ram(page);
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

    /// `writeReg` at `$4020-$5FFF`: only A8 gated writes reach the latch.
    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0x100) != 0 {
            self.reg = value;
            self.sync(cart);
        }
    }

    /// `MMC3_writeReg`.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.reg);
        w.write_bool(self.kick_master);
        w.write_sized_bytes(&self.wram);
        w.write_sized_bytes(&self.chr_ram);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.reg = r.read_u8()?;
        self.kick_master = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.chr_ram = r.read_sized_bytes()?.to_vec();
        self.chr_ram_mask = if self.chr_ram.is_empty() {
            0
        } else {
            (self.chr_ram.len() / 1024) as i32 - 1
        };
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

impl Mapper for Mapper512 {
    crate::mappers::private_ram!(wram);
    crate::mappers::private_ram!(chr_ram);

    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn handles_nametables(&self) -> bool {
        self.reg == 1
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
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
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

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if self.reg == 1 {
            let page = 4 + ((addr >> 10) & 3) as usize;
            let index = page * 1024 + usize::from(addr & 0x3FF);
            return self.chr_ram.get(index).copied().unwrap_or(0);
        }
        0
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        if self.reg == 1 {
            let page = 4 + ((addr >> 10) & 3) as usize;
            let index = page * 1024 + usize::from(addr & 0x3FF);
            if let Some(cell) = self.chr_ram.get_mut(index) {
                *cell = value;
            }
        }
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
