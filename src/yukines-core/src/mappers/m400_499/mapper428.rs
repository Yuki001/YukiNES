//! Mapper 428 — AB-G1L / WELL-NO-DG450 (`428.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `$6000-$7FFF` reads return the
//! solder-pad byte (`hrd_flag`) and `$6001`/`$6002` latch PRG/CHR registers
//! there; `$8000-$FFFF` writes set the first register. The reset button
//! rotates the solder pad (0-3) and clears the register file.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 428.
pub struct Mapper428 {
    pages: PageTable,
    /// `reg[0..3]`: `$8000` (CHR half), `$6001` and `$6002` latches.
    reg: [u8; 3],
    /// `hrd_flag`: solder pad read back at `$6000-$7FFF`.
    hrd_flag: u8,
    /// Host DIP value the board reports back (saved for round-trip parity).
    dip_switch: u8,
}

impl Mapper428 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper428 {
        let mut board = Mapper428 {
            pages: PageTable::new(cart),
            reg: [0; 3],
            hrd_flag: 0,
            dip_switch: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 3];
        self.hrd_flag = 0;
    }

    /// `Mapper428_Init` / `Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let mask = self.reg[2] >> 6;
        if (self.reg[1] & 0x10) != 0 {
            self.pages
                .set_prg32(0x8000, i32::from((self.reg[1] & 0xC0) >> 6));
        } else {
            let bank = i32::from((self.reg[1] & 0xE0) >> 5);
            self.pages.set_prg16(0x8000, bank);
            self.pages.set_prg16(0xC000, bank);
        }
        self.pages.set_chr8(i32::from(
            ((self.reg[1] & 0x07) & !mask) | (self.reg[0] & mask),
        ));
        self.pages
            .set_mirror_code(if (self.reg[1] & 8) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper428 {
    // `$6000-$7FFF` reads return the solder pad, so the board owns the window.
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
        self.hrd_flag = (self.hrd_flag + 1) & 3;
        self.reg = [0; 3];
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.hrd_flag = value;
        self.dip_switch = value;
        self.sync(cart);
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.hrd_flag;
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.hrd_flag;
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            // `WriteLo` at `$6001-$6002`.
            if addr == 0x6001 || addr == 0x6002 {
                self.reg[usize::from(addr & 3)] = val;
                self.sync(cart);
            }
            return;
        }
        self.reg[0] = val;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.hrd_flag
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr == 0x6001 || addr == 0x6002 {
            self.reg[usize::from(addr & 3)] = val;
            self.sync(cart);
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
        w.write_u8(self.hrd_flag);
        w.write_u8(self.dip_switch);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.hrd_flag = r.read_u8()?;
        self.dip_switch = r.read_u8()?;
        Ok(())
    }
}
