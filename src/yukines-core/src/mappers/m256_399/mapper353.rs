//! Mapper 353 — Super Mario Family (`353.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`. The board owns its CIRAM
//! (`nt_ram`/`nt_pages`), carries 8 KiB of WRAM plus 8 KiB of board-private CHR
//! RAM, and decodes the FDS sound wave RAM (`$4040-$407F`, master control at
//! `$4089`) alongside the MMC3 register file.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 353 — Super Mario Family.
pub struct Mapper353 {
    core: Nes2Mmc3Core,
    /// `EXPREGS[0]`: `(addr >> 13) & 3` of the last `$8080`-style write.
    exp0: u8,
    /// `FDSWaveWrite`/`FDSWaveRead` wave RAM.
    fds_wave: [u8; 0x40],
    /// `FDSSReg8` master control (`WAVE_WRITE_MODE` in bit 7).
    fds_master: u8,
    /// Per-CHR-slot CIRAM select (`M353PPU`).
    tk_smir: [u8; 8],
    /// Addressed CHR page of the current PPU cycle.
    ppu_latch0: u8,
    /// `$6000-$7FFF` WRAM.
    wram: Vec<u8>,
    /// Board-private CHR RAM (`setchr1r(0x10, ...)`).
    chr_ram: Vec<u8>,
    /// One-chip CIRAM.
    nt_ram: Vec<u8>,
    /// Per-quadrant CIRAM pages.
    nt_pages: [u8; 4],
}

impl Mapper353 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper353 {
        let mut board = Mapper353 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            exp0: 0,
            fds_wave: [0; 0x40],
            fds_master: 0,
            tk_smir: [0; 8],
            ppu_latch0: 0,
            wram: vec![0u8; 8192],
            chr_ram: vec![0u8; 8192],
            nt_ram: vec![0u8; 4096],
            nt_pages: [0, 1, 0, 1],
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn set_chr_chip(&mut self, slot: usize, bank: i32) {
        self.core.chr1k[slot & 7] = ChrSrc::Chip(bank);
    }

    fn set_chr_ram(&mut self, slot: usize, bank: i32) {
        self.core.chr1k[slot & 7] = ChrSrc::Ram(bank);
    }

    /// `M353PPU`: CIRAM page from the currently addressed CHR bank.
    fn ciram_from_chr(&self) -> Mirroring {
        let page = usize::from(self.ppu_latch0) & 7;
        if self.tk_smir[page] != 0 {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        }
    }

    /// `353.c`'s `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        for slot in 0..8u8 {
            let index = usize::from(slot);
            let value = self.core.chr_bank(slot);
            if exp0 == 2 && (self.core.regs[0] & 0x80) != 0 {
                self.set_chr_ram(index, i32::from(slot));
            } else {
                self.set_chr_chip(index, (value & 0x7F) | (i32::from(exp0) << 7));
            }
            self.tk_smir[index] = (value >> 7) as u8;
        }
        for slot in 0..4u8 {
            let index = usize::from(slot);
            let value = self.core.prg_bank(slot);
            let bank = if exp0 == 2 {
                (value & 0x0F)
                    | ((i32::from(self.core.regs[0] & 0x80) >> 3) & 0x10)
                    | (i32::from(exp0) << 5)
            } else if exp0 == 3 && (self.core.regs[0] & 0x80) == 0 {
                // `M353PW`: the NROM-64 window keeps `V` untouched, the upper
                // two windows come from the MMC3 free-bank registers.
                if slot >= 2 {
                    i32::from(self.core.regs[6 + usize::from(slot & 1)]) | 0x70
                } else {
                    value
                }
            } else {
                (value & 0x1F) | (i32::from(exp0) << 5)
            };
            self.core.prg8[index] = bank;
        }
        if exp0 == 0 {
            let mirroring = self.ciram_from_chr();
            self.core.set_mirror(cart, mirroring);
            self.nt_pages = pages_from_mirroring(mirroring);
        } else {
            let mirroring = mirror_from_a000(self.core.a000b);
            self.core.set_mirror(cart, mirroring);
        }
    }

    fn wram_page_read(&self, addr: u16) -> u8 {
        let size = self.wram.len();
        if size == 0 {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) & (size - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_page_write(&mut self, addr: u16, value: u8) {
        let size = self.wram.len();
        if size == 0 {
            return;
        }
        let index = usize::from(addr & 0x1FFF) & (size - 1).min(0x1FFF);
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    fn write_exp(&mut self, addr: u16, value: u8) {
        if (0x4040..0x4080).contains(&addr) {
            if (self.fds_master & 0x80) != 0 {
                self.fds_wave[usize::from(addr & 0x3F)] = value & 0x3F;
            }
        } else if addr == 0x4089 {
            self.fds_master = value;
        }
    }

    fn read_exp(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // `FDSWaveRead`: the wave RAM, with the open bus in bits 6-7.
        if (0x4040..0x4080).contains(&addr) {
            let index = if (self.fds_master & 0x80) != 0 {
                usize::from(addr & 0x3F)
            } else {
                0
            };
            let wave = self.fds_wave.get(index).copied().unwrap_or(0);
            return wave | (ctx.open_bus & 0xC0);
        }
        if addr == 0x4090 || addr == 0x4092 {
            return ctx.open_bus & 0xC0;
        }
        ctx.open_bus
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0x80) != 0 {
            self.exp0 = ((addr >> 13) & 3) as u8;
            self.sync(cart);
        } else if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.core.write_irq(addr, value);
        }
    }

    fn nt_read_page(&self, addr: u16) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        self.nt_ram.get(index).copied().unwrap_or(0)
    }

    fn nt_write_page(&mut self, addr: u16, value: u8) {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        if let Some(cell) = self.nt_ram.get_mut(index) {
            *cell = value;
        }
    }
}

impl Mapper for Mapper353 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp0 = 0;
        self.fds_wave = [0; 0x40];
        self.fds_master = 0;
        self.tk_smir = [0; 8];
        self.ppu_latch0 = 0;
        self.nt_pages = [0, 1, 0, 1];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        // `M353Reset` runs `FDSSoundReset`, which zeroes the wave RAM and the
        // master-control latch.
        self.fds_wave = [0; 0x40];
        self.fds_master = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.wram_page_read(addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.wram_page_read(addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(addr, value);
        } else if addr < 0x8000 {
            self.wram_page_write(addr, value);
        } else {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_exp(addr, val);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_page_read(addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.wram_page_write(addr, val);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        let page = usize::from((addr_bus & 0x1FFF) >> 10);
        self.ppu_latch0 = (page & 7) as u8;
        if self.exp0 == 0 {
            let mirroring = self.ciram_from_chr();
            self.core.set_mirror(cart, mirroring);
            self.nt_pages = pages_from_mirroring(mirroring);
        }
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read_page(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read_page(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.nt_write_page(addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_u8(self.exp0);
        w.write_bytes(&self.fds_wave);
        w.write_u8(self.fds_master);
        w.write_bytes(&self.tk_smir);
        w.write_u8(self.ppu_latch0);
        w.write_sized_bytes(&self.wram);
        w.write_sized_bytes(&self.chr_ram);
        w.write_sized_bytes(&self.nt_ram);
        w.write_bytes(&self.nt_pages);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.exp0 = r.read_u8()?;
        r.read_into(&mut self.fds_wave)?;
        self.fds_master = r.read_u8()?;
        r.read_into(&mut self.tk_smir)?;
        self.ppu_latch0 = r.read_u8()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        let nt_ram = r.read_sized_bytes()?.to_vec();
        if !self.nt_ram.is_empty() {
            self.nt_ram = nt_ram;
        }
        r.read_into(&mut self.nt_pages)?;
        self.sync(cart);
        Ok(())
    }
}

/// CIRAM pages selected by a [`Mirroring`] value.
fn pages_from_mirroring(mirroring: Mirroring) -> [u8; 4] {
    match mirroring {
        Mirroring::Horizontal => [0, 0, 1, 1],
        Mirroring::Vertical => [0, 1, 0, 1],
        Mirroring::SingleLow => [0, 0, 0, 0],
        Mirroring::SingleHigh => [1, 1, 1, 1],
        Mirroring::FourScreen => [0, 1, 2, 3],
    }
}
