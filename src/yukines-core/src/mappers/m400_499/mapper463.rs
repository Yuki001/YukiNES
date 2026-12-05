//! Mapper 463 — YH810X1 (`463.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. `$5000-$5FFF` writes only latch when
//! the address hits the bit the solder pad selects (`0x10 << (dip & 7)`); the
//! registers hold the PRG mode/mirroring, the PRG bank and the CHR bank, and
//! the reset button rotates the solder pad.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, ChrPage, PageTable, PrgPage};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 463.
pub struct Mapper463 {
    pages: PageTable,
    /// `reg[0]` (PRG mode / mirroring), `reg[1]` (PRG bank), `reg[2]` (CHR
    /// bank) and `reg[3]` (latched from `$5003`, unused).
    reg: [u8; 4],
    /// Solder-pad value used to pick the `$5000` address bit.
    dip: u8,
    /// Host DIP value the board reports back (saved for round-trip parity).
    dip_switch: u8,
}

impl Mapper463 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper463 {
        let mut board = Mapper463 {
            pages: PageTable::new(cart),
            reg: [0; 4],
            dip: 0,
            dip_switch: 0,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 4];
        self.dip = 0;
    }

    /// `Mapper463_Init` / `Mapper463_Sync`.
    fn sync(&mut self, cart: &mut CartData) {
        if (self.reg[0] & 4) != 0 {
            self.pages.set_prg16(0x8000, i32::from(self.reg[1]));
            self.pages.set_prg16(0xC000, i32::from(self.reg[1]));
        } else {
            self.pages.set_prg32(0x8000, i32::from(self.reg[1] >> 1));
        }
        self.pages.set_chr8(i32::from(self.reg[2]));
        self.pages
            .set_mirror_code(if (self.reg[0] & 1) != 0 { 0 } else { 1 });
        self.pages.apply_mirror(cart);
    }
}

impl Mapper for Mapper463 {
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
        self.dip = (self.dip + 1) & 7;
        self.reg = [0; 4];
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.dip = value & 7;
        self.dip_switch = value;
        self.sync(cart);
        true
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

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    // `463.c` installs no `$8000-$FFFF` write handler.
    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &CpuBusCtx) {}

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let select = 0x10u16 << (self.dip & 7);
        if (0x5000..0x6000).contains(&addr) && (addr & select) != 0 {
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
        w.write_u8(self.dip);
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
        self.dip = r.read_u8()?;
        self.dip_switch = r.read_u8()?;
        Ok(())
    }
}
