//! Mapper 330 — Sangokushi II bootleg (`330.c`).
//!
//! Split out of `mappers/nes2_w6a.rs`; the three PRG latches, the eight CHR
//! latches, the four nametables with their own physical pages
//! (`handles_nametables`), the CPU-cycle 15-bit IRQ counter and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::PageTable;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 330.
pub struct Mapper330 {
    pages: PageTable,
    has_wram: bool,
    prg_latch: [u8; 3],
    chr_latch: [u8; 8],
    irq: bool,
    irq_a: u8,
    irq_count: u16,
}

impl Mapper330 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper330 {
        let mut pages = PageTable::new(cart);
        // Reads past the padded CHR tail stay `$FF`; the reference read path
        // never wraps inside a smaller CHR RAM chip.
        pages.chr_chip_ram = false;
        Mapper330 {
            pages,
            has_wram: cart.battery || cart.prg_ram_size != 0 || cart.prg_ram_save_size != 0,
            prg_latch: [0; 3],
            chr_latch: [0; 8],
            irq: false,
            irq_a: 0,
            irq_count: 0,
        }
    }

    /// `setchr1r(0, A, V)`; writes stay gated by the CHR chip type.
    fn map_chr1(&mut self, at: u16, bank: i32) {
        self.pages.set_chr_with_writable(at, bank, 1024, true);
        self.pages.chr_writable = self.pages.chr_units == 0;
    }

    /// `330.c`'s `SyncPRG()`.
    fn sync_prg(&mut self) {
        self.pages.set_prg8(0x8000, i32::from(self.prg_latch[0]));
        self.pages.set_prg8(0xA000, i32::from(self.prg_latch[1]));
        self.pages.set_prg8(0xC000, i32::from(self.prg_latch[2]));
        self.pages.set_prg8(0xE000, !0);
    }

    /// `330.c`'s `Sync()` plus the CHR and nametable fix-ups.
    fn sync(&mut self, cart: &mut CartData) {
        self.sync_prg();
        for slot in 0..8u16 {
            let bank = i32::from(self.chr_latch[usize::from(slot)]);
            self.map_chr1(slot << 10, bank);
        }
        let pages = self.pages.nt_page;
        self.pages.set_mirror_pages(pages);
        self.pages.apply_mirror(cart);
    }

    /// `PPUCHR` write; the chip drops writes past its own unpadded tail.
    fn store_chr(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.base + usize::from(addr & 0x3FF) >= cart.chr.len() {
            return;
        }
        self.pages.write_chr(cart, addr, value);
    }
}

impl Mapper for Mapper330 {
    fn handles_nametables(&self) -> bool {
        true
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        self.has_wram
    }

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages.nt_ram.fill(0);
        self.prg_latch = [0; 3];
        for (slot, value) in self.chr_latch.iter_mut().enumerate() {
            *value = slot as u8;
        }
        self.irq = false;
        self.irq_a = 0;
        self.irq_count = 0;
        // `setmirrorw(1, 1, 1, 1)` after power-up.
        self.pages.set_mirror_pages([0xFF; 4]);
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        // `$6000-$7FFF` reads the page table (`CartBR`).
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        // A10 selects the register group. A0 through A9 are not decoded.
        let addr = addr & 0xFC00;
        if (addr & 0x400) == 0 {
            if (0x8000..=0xB800).contains(&addr) {
                let slot = usize::from((addr - 0x8000) >> 11);
                self.chr_latch[slot] = value;
                self.map_chr1((slot as u16) << 10, i32::from(value));
            } else if (0xC000..=0xD800).contains(&addr) {
                let page = usize::from((addr - 0xC000) >> 11);
                let mut pages = self.pages.nt_page;
                pages[page] = value & 1;
                self.pages.set_mirror_pages(pages);
                self.pages.apply_mirror(cart);
            } else if (0xE000..=0xF000).contains(&addr) {
                let slot = usize::from((addr - 0xE000) >> 11);
                self.prg_latch[slot] = value;
                self.sync_prg();
            }
        } else if addr < 0xC000 && (addr & 0x4000) == 0 {
            if (addr & 0x2000) != 0 {
                self.irq_count = (self.irq_count & 0x00FF) | (u16::from(value & 0x7F) << 8);
                self.irq_a = value & 0x80;
                self.irq = false;
            } else {
                self.irq_count = (self.irq_count & 0xFF00) | u16::from(value);
            }
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a != 0 {
            self.irq_count = self.irq_count.wrapping_add(1);
            if self.irq_count > 0x7FFF {
                self.irq = true;
                self.irq_a = 0;
                self.irq_count = 0;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.store_chr(cart, addr, value);
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_nt(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.pages.write_nt(addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, true);
        w.write_bytes(&self.prg_latch);
        w.write_bytes(&self.chr_latch);
        w.write_bool(self.irq);
        w.write_u8(self.irq_a);
        w.write_u16(self.irq_count);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, true)?;
        r.read_into(&mut self.prg_latch)?;
        r.read_into(&mut self.chr_latch)?;
        self.irq = r.read_bool()?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        Ok(())
    }
}
