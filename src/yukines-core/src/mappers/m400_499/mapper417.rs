//! Mapper 417 — nametable-wiring multicart (`417.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. This is the only W6B board that owns
//! the nametable RAM: `$8000` sets the four PRG banks (`$E000` is fixed to the
//! last one), `$A000`/`$B000` set the eight 1 KiB CHR banks and — for
//! sub-mapper 0 — the four `$2000` page wires, while `$9000` writes them for
//! sub-mapper 1 through bit 7. `$C000` resets the `IRQCount` counter and arms
//! it, `$D000` disarms it.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 417.
pub struct Mapper417 {
    pages: PageTable,
    /// `reg[4]`: `$8000`-window PRG banks (`$8003` is latched but unused).
    reg: [u8; 4],
    /// `creg[8]`: 1 KiB CHR banks.
    creg: [u8; 8],
    /// `nt[4]`: `$2000-$2FFF` page wires.
    nt_regs: [u8; 4],
    /// IRQ enable bit.
    irq_a: u8,
    /// `IRQCount`: free-running CPU-cycle counter, compared against 1024
    /// (sub-mapper 0) or 4096 (sub-mapper 1).
    irq_count: u16,
    /// Latched IRQ line.
    irq: bool,
    /// NES 2.0 sub-mapper (`1` moves the nametable write port to `$9000`).
    submapper: u8,
}

impl Mapper417 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper417 {
        let mut board = Mapper417 {
            pages: PageTable::new(cart),
            reg: [0; 4],
            creg: [0; 8],
            nt_regs: [0; 4],
            irq_a: 0,
            irq_count: 0,
            irq: false,
            submapper: cart.submapper,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file, the nametable RAM and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.nt_page = [0; 4];
        self.pages.nt_ram = [0; 2048];
        self.reg = [0; 4];
        self.creg = [0; 8];
        self.nt_regs = [0; 4];
        self.irq_a = 0;
        self.irq_count = 0;
        self.irq = false;
    }

    /// `Mapper417_Init` / `Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg8(0x8000, i32::from(self.reg[0]));
        self.pages.set_prg8(0xA000, i32::from(self.reg[1]));
        self.pages.set_prg8(0xC000, i32::from(self.reg[2]));
        self.pages.set_prg8(0xE000, -1);
        let creg = self.creg;
        for (index, value) in creg.iter().enumerate() {
            self.pages.set_chr1((index as u16) << 10, i32::from(*value));
        }
        self.pages.set_mirror_pages([
            self.nt_regs[0] & 1,
            self.nt_regs[1] & 1,
            self.nt_regs[2] & 1,
            self.nt_regs[3] & 1,
        ]);
        self.pages.apply_mirror(cart);
    }

    /// `M417Write`.
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from(addr & 3);
        match (addr >> 4) & 7 {
            0 => {
                self.reg[index] = value;
                self.sync(cart);
            }
            1 => {
                self.creg[index] = value;
                if self.submapper == 1 {
                    self.nt_regs[index] = value >> 7;
                }
                self.sync(cart);
            }
            2 => {
                self.creg[4 | index] = value;
                self.sync(cart);
            }
            3 => {
                self.irq_count = 0;
                self.irq_a = 1;
            }
            4 => {
                self.irq_a = 0;
                self.irq = false;
            }
            5 => {
                if self.submapper == 0 {
                    self.nt_regs[index] = value;
                    self.sync(cart);
                }
            }
            _ => {}
        }
    }
}

impl Mapper for Mapper417 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    // `$6000-$7FFF` is open bus.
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

    // `417.c` registers no `info->Reset`: every register survives.
    fn reset(&mut self, _cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_reg(cart, addr, val);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.irq_count = self.irq_count.wrapping_add(1);
        let threshold = if self.submapper == 1 { 4096 } else { 1024 };
        if self.irq_a != 0 && self.irq_count > threshold {
            self.irq = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_nt(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, val: u8) {
        self.pages.write_nt(addr, val);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, true);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.creg);
        w.write_bytes(&self.nt_regs);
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
        self.pages.load(cart, r, true)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.creg)?;
        r.read_into(&mut self.nt_regs)?;
        self.irq_a = r.read_u8()?;
        self.irq_count = r.read_u16()?;
        self.irq = r.read_bool()?;
        Ok(())
    }
}
