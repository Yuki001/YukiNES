//! Mapper 416 — 4-in-1 / N-32 SMB2J multicart (`416.c`).
//!
//! Mapper 416 implementation. The board keeps standard
//! `MapIRQHook`-style CPU-cycle counter (increment to 4096, then latch the IRQ
//! and disable the enable bit), pokes `$163` in CPU RAM on reset, decodes
//! `$4020`/`$4120` in the expansion area and maps PRG bank 7 into `$6000`.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 416.
pub struct Mapper416 {
    pages: PageTable,
    /// `reg[0]` (mode / CHR / mirroring) and `reg[1]` (`$C000` bank).
    reg: [u8; 2],
    /// IRQ enable bit.
    irq_a: u8,
    /// CPU-cycle counter: latches the IRQ once it passes 4096.
    irq_count: u16,
    /// Latched IRQ line.
    irq: bool,
}

impl Mapper416 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper416 {
        let mut board = Mapper416 {
            pages: PageTable::new(cart),
            reg: [0; 2],
            irq_a: 0,
            irq_count: 0,
            irq: false,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file, the IRQ counter and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 2];
        self.irq_a = 0;
        self.irq_count = 0;
        self.irq = false;
    }

    /// `Mapper416_Init` / `Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.reg[0];
        if (reg & 8) != 0 {
            let prg = ((reg >> 5) & 1) | ((reg >> 6) & 2) | ((reg >> 1) & 4);
            match (reg >> 6) & 3 {
                0 => {
                    for at in [0x8000u16, 0xA000, 0xC000, 0xE000] {
                        self.pages.set_prg8(at, i32::from(prg) << 1);
                    }
                }
                1 => {
                    self.pages.set_prg16(0x8000, i32::from(prg));
                    self.pages.set_prg16(0xC000, i32::from(prg));
                }
                _ => self.pages.set_prg32(0x8000, i32::from(prg >> 1)),
            }
        } else {
            self.pages.set_prg8(0x8000, 0);
            self.pages.set_prg8(0xA000, 1);
            self.pages.set_prg8(0xC000, i32::from(self.reg[1]));
            self.pages.set_prg8(0xE000, 3);
        }
        self.pages.set_prg8(0x6000, 7);
        self.pages.set_chr8(i32::from((reg >> 1) & 3));
        self.pages.set_mirror_code(((reg >> 2) & 1) ^ 1);
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper416 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.reg = [0; 2];
        self.irq_a = 0;
        self.irq_count = 0;
        self.sync(cart);
    }

    fn reset_cpu_ram_pokes(&self) -> &'static [u16] {
        &[0x163]
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr == 0x8000 {
            self.reg[0] = val;
            self.sync(cart);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        match addr & 0xD160 {
            0x4120 => {
                self.irq_a = val & 1;
                if self.irq_a == 0 {
                    self.irq_count = 0;
                }
                self.irq = false;
            }
            0x4020 => {
                self.reg[1] = ((val & 1) << 2) | ((val & 6) >> 1);
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_a != 0 {
            if self.irq_count < 4096 {
                self.irq_count = self.irq_count.wrapping_add(1);
            } else {
                self.irq_a = 0;
                self.irq = true;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_u8(self.irq_a);
        w.write_u16(self.irq_count);
        w.write_bool(self.irq);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        self.irq = r.read_bool()?;
        Ok(())
    }
}
