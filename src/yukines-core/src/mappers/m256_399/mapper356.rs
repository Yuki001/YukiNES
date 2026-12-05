//! Mapper 356 (`TC3294`) — Kaiser TC3294 board: a legacy MMC3 (`AX5202P`) plus
//! four extension registers and an 8 KiB CHR-RAM chip.
//!
//! With the
//! MMC3 core shared with the other W2 boards (`common::jy_core::W2Mmc3Core`).
//!
//! `$8000-$BFFF` goes to the MMC3 register file, `$C000-$FFFF` only to its IRQ
//! half, and the extension registers arrive through the MMC3 WRAM-write hook at
//! `$6000-$7FFF` (enabled while `$A001` bit 6 is clear). `ext[2]` bit 5 selects
//! the CHR-RAM chip, bit 6 moves the nametables onto the low 4 KiB of that
//! chip, and `ext[3]` provides the PRG AND/OR masks.

use crate::error::EmuResult;
use crate::mappers::common::jy_core::W2Mmc3Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 356 — Kaiser TC3294 board.
pub struct MapperW2Tc3294 {
    mmc3: W2Mmc3Core,
    ext: [u8; 4],
    ext_index: u8,
    chr_ram: Vec<u8>,
    nt_from_chr_ram: bool,
    prg8: [u32; 4],
    chr1k: [u32; 8],
    chr_use_ram: bool,
    mirroring: Mirroring,
    last_scanline: i32,
}

impl MapperW2Tc3294 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> MapperW2Tc3294 {
        let mut board = MapperW2Tc3294 {
            mmc3: W2Mmc3Core::new(),
            ext: [0, 0, 0x0F, 0],
            ext_index: 0,
            chr_ram: vec![0u8; 8192],
            nt_from_chr_ram: false,
            prg8: [0; 4],
            chr1k: [0; 8],
            chr_use_ram: false,
            mirroring: cart.mirroring,
            last_scanline: -2,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        // `TC3294_syncPRG(0xFF, 0)`.
        let prg_and = i32::from(!self.ext[3] & 0x3F);
        let prg_or = i32::from(self.ext[1]) | (i32::from(self.ext[2]) << 2 & 0x300);
        let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
        for slot in 0..4u8 {
            let bank = (self.mmc3.get_prg_bank(slot) & prg_and & 0xFF) | (prg_or & !prg_and & 0xFF);
            self.prg8[usize::from(slot)] = bank.rem_euclid(banks) as u32;
        }
        // CHR.
        if self.ext[2] & 0x20 != 0 {
            let chr_and = 0xFF >> (!self.ext[2] & 0x0F);
            let chr_or = i32::from(self.ext[0]) | (i32::from(self.ext[2]) << 4 & 0xF00);
            let and = chr_and & 0x1FF;
            let or = chr_or & !chr_and & 0x1FF;
            let chr_banks = i32::max(1, cart.chr_bank_count(1024) as i32);
            for slot in 0..8u8 {
                let bank = (self.mmc3.get_chr_bank(slot) & and) | or;
                self.chr1k[usize::from(slot)] = bank.rem_euclid(chr_banks) as u32;
            }
            self.chr_use_ram = false;
        } else {
            self.chr_use_ram = true;
        }
        // Nametables.
        self.nt_from_chr_ram = self.ext[2] & 0x40 != 0;
        self.mirroring = if self.nt_from_chr_ram {
            Mirroring::FourScreen
        } else if self.mmc3.mirroring & 1 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        cart.mirroring = self.mirroring;
    }

    fn prg_read(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let page = self.prg8[usize::from((addr >> 13) - 4)] as usize;
        cart.prg
            .get(page * 8192 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }
}

impl Mapper for MapperW2Tc3294 {
    fn irq_line(&self) -> bool {
        self.mmc3.asserted
    }

    fn handles_nametables(&self) -> bool {
        self.nt_from_chr_ram
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.asserted = false;
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3.reset();
        self.ext = [0, 0, 0x0F, 0];
        self.ext_index = 0;
        self.chr_ram = vec![0u8; 8192];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.ext = [0, 0, 0x0F, 0];
        self.ext_index = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x8000..=0xBFFF => {
                self.mmc3.write(addr, value);
                self.sync(cart);
            }
            0xC000..=0xFFFF => self.mmc3.write(addr, value),
            _ => {}
        }
    }

    /// MMC3 `GameHBIRQHook`: one clock per rendered scanline.
    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.scanline != self.last_scanline {
            self.last_scanline = ctx.scanline;
            if ctx.scanline >= 0 && ctx.scanline < 240 {
                self.mmc3.clock();
            }
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // Type AX5202P with no `MMC3_syncWRAM` call: the page table keeps the
        // power-on zero page at `$6000-$7FFF`.
        0
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // `TC3294_writeReg` is installed as the MMC3 WRAM-write callback: with
        // type AX5202P writes are enabled while `$A001` bit 6 is clear.
        if self.mmc3.wram_control & 0x40 != 0 {
            return;
        }
        if self.ext[3] & 0x40 != 0 {
            return;
        }
        let index = usize::from(self.ext_index & 3);
        self.ext[index] = value;
        self.ext_index = self.ext_index.wrapping_add(1);
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if self.chr_use_ram {
            return self.chr_ram[usize::from(addr & 0x1FFF)];
        }
        if cart.chr.is_empty() {
            return 0;
        }
        let addr = addr & 0x1FFF;
        let page = self.chr1k[usize::from(addr >> 10)] as usize;
        cart.chr
            .get(page * 1024 + usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if self.chr_use_ram {
            self.chr_ram[usize::from(addr & 0x1FFF)] = value;
            return;
        }
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let addr = addr & 0x1FFF;
        let page = self.chr1k[usize::from(addr >> 10)] as usize;
        let index = page * 1024 + usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.chr_ram[usize::from(addr & 0x0FFF)]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.chr_ram[usize::from(addr & 0x0FFF)]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.chr_ram[usize::from(addr & 0x0FFF)] = value;
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_bytes(&self.ext);
        w.write_u8(self.ext_index);
        w.write_sized_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(r)?;
        r.read_into(&mut self.ext)?;
        self.ext_index = r.read_u8()?;
        self.chr_ram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
