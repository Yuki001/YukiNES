//! Mapper 370 — Golden Mario Party II (`370.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`. The board owns its CIRAM
//! (`nt_ram`/`nt_pages`), mirrors a solder pad over `$5000-$5FFF` (the write
//! latches `addr & $FF` as the outer mode, the read returns the DIP bit in D7)
//! and keeps 8 KiB of WRAM at `$6000-$7FFF`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 370 — Golden Mario Party II.
pub struct Mapper370 {
    core: Nes2Mmc3Core,
    /// `EXPREGS[0]`: `addr & $FF` of the last `$5000-$5FFF` write.
    exp0: u8,
    /// `EXPREGS[1]`: solder pad / DIP value (0 or 1).
    pad: u8,
    /// Per-CHR-slot CIRAM select.
    tk_smir: [u8; 8],
    /// Addressed CHR page of the current PPU cycle.
    ppu_latch0: u8,
    /// `$6000-$7FFF` WRAM.
    wram: Vec<u8>,
    /// One-chip CIRAM.
    nt_ram: Vec<u8>,
    /// Per-quadrant CIRAM pages.
    nt_pages: [u8; 4],
}

impl Mapper370 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper370 {
        let mut board = Mapper370 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            exp0: 0,
            pad: 0,
            tk_smir: [0; 8],
            ppu_latch0: 0,
            wram: vec![0u8; 8192],
            nt_ram: vec![0u8; 4096],
            nt_pages: [0, 1, 0, 1],
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `M370PPU`: CIRAM page from the currently addressed CHR bank.
    fn ciram_from_chr(&self) -> Mirroring {
        let page = usize::from(self.ppu_latch0) & 7;
        if self.tk_smir[page] != 0 {
            Mirroring::SingleHigh
        } else {
            Mirroring::SingleLow
        }
    }

    /// `370.c`'s `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let mode = exp0 & 7;
        for slot in 0..8u8 {
            let index = usize::from(slot);
            let value = self.core.chr_bank(slot);
            let mut mask = if (exp0 & 4) != 0 { 0x7F } else { 0xFF };
            if mode == 6 && (value & 0x80) != 0 {
                mask = 0xFF;
            }
            self.tk_smir[index] = (value >> 7) as u8;
            self.core.chr1k[index] = ChrSrc::Chip((value & mask) | (i32::from(mode) << 7));
        }
        for slot in 0..4u8 {
            let index = usize::from(slot);
            let mask = if (exp0 & 0x20) != 0 { 0x0F } else { 0x1F };
            let bank = (self.core.prg_bank(slot) & mask) | ((i32::from(exp0) & 0x38) << 1);
            self.core.prg8[index] = bank;
        }
        let mirroring = if mode == 1 {
            self.ciram_from_chr()
        } else {
            mirror_from_a000(self.core.a000b)
        };
        self.core.set_mirror(cart, mirroring);
        if mode == 1 {
            self.nt_pages = pages_from_mirroring(mirroring);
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

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, _value: u8) {
        if (0x5000..0x6000).contains(&addr) {
            self.exp0 = (addr & 0xFF) as u8;
            self.sync(cart);
        }
    }

    fn read_exp(&self, _ctx: &CpuBusCtx) -> u8 {
        self.pad << 7
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if addr < 0xC000 {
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

impl Mapper for Mapper370 {
    crate::mappers::private_ram!(wram);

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
        self.nt_ram.fill(0);
        self.core.reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp0 = 0;
        self.pad = 1;
        self.tk_smir = [0; 8];
        self.ppu_latch0 = 0;
        self.nt_pages = [0, 1, 0, 1];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.pad ^= 1;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value & 1;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(ctx);
        }
        if addr < 0x8000 {
            return self.wram_page_read(addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(ctx);
        }
        if addr < 0x8000 {
            return self.wram_page_read(addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
        } else if addr < 0x8000 {
            self.wram_page_write(addr, value);
        } else {
            self.write_rom(cart, addr, value);
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(ctx)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, val);
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_page_read(addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.wram_page_write(addr, val);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        let page = usize::from((addr_bus & 0x1FFF) >> 10);
        self.ppu_latch0 = (page & 7) as u8;
        if (self.exp0 & 7) == 1 {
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
        w.write_u8(self.pad);
        w.write_bytes(&self.tk_smir);
        w.write_u8(self.ppu_latch0);
        w.write_sized_bytes(&self.wram);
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
        self.pad = r.read_u8()?;
        r.read_into(&mut self.tk_smir)?;
        self.ppu_latch0 = r.read_u8()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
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
