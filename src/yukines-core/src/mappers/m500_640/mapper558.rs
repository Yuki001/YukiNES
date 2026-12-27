//! NES 2.0 mapper 558: Yancheng YC-03-09 with optional 93Cx6 EEPROM.

use crate::error::EmuResult;
use crate::mappers::common::chr_latch::NametableLatch;
use crate::mappers::common::eeprom::Eeprom93c6;
use crate::mappers::common::page_table::{pow2_ceil, PageTable};
use crate::mappers::families::yancheng;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper558 {
    pages: PageTable,
    reg: [u8; 4],
    latch: NametableLatch,
    eeprom: Eeprom93c6,
    have_eeprom: bool,
}

impl Mapper558 {
    pub fn new(cart: &mut CartData) -> Mapper558 {
        let mut mapper = Mapper558 {
            pages: Self::new_pages(cart),
            reg: [0; 4],
            latch: NametableLatch::default(),
            eeprom: Eeprom93c6::c66(),
            have_eeprom: cart.prg_ram_save_size & 0x200 != 0,
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn sync(&mut self, cart: &mut CartData) {
        let mut prg = i32::from(self.reg[1]) << 4 | i32::from(self.reg[0] & 0x0F);
        if self.reg[3] & 0x04 == 0 {
            prg |= 0x03;
        }
        self.pages.set_prg32(0x8000, prg);
        self.pages.set_chr8(0);
        if self.have_eeprom {
            let control = self.reg[2];
            self.eeprom.write(
                control & 0x04 != 0,
                control & 0x02 != 0,
                control & 0x01 != 0,
            );
        }
        self.pages.apply_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from((addr >> 8) & 3);
        // Register 3 always sees the crossed pins. Its D1 compensates for
        // the wiring on the other three registers, including the serial port.
        self.reg[index] = if index == 3 || self.reg[3] & 0x02 == 0 {
            (value & !0x03) | (value >> 1 & 0x01) | (value << 1 & 0x02)
        } else {
            value
        };
        self.sync(cart);
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if !(0x5000..=0x57FF).contains(&addr) {
            return open_bus;
        }
        if self.have_eeprom {
            if self.eeprom.read() {
                0x04
            } else {
                0x00
            }
        } else {
            self.reg[2] & 0x04
        }
    }
}

impl Mapper for Mapper558 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.reg = [0; 4];
        self.latch = NametableLatch::default();
        if self.have_eeprom {
            self.eeprom.power_on();
        }
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 4];
        self.latch = NametableLatch::default();
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr, ctx.open_bus),
            0x6000..=0x7FFF => yancheng::read_ram(cart, addr, ctx.open_bus),
            0x8000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x5000..=0x57FF => self.write_reg(cart, addr, value),
            0x6000..=0x7FFF => yancheng::write_ram(cart, addr, value),
            _ => {}
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..=0x57FF).contains(&addr) {
            self.write_reg(cart, addr, value);
        }
    }

    fn load_trainer(&mut self, cart: &mut CartData, trainer: &[u8]) {
        yancheng::load_trainer(cart, trainer);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        yancheng::read_ram(cart, addr, ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        yancheng::write_ram(cart, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr: u16, ctx: &PpuBusCtx) {
        if !ctx.display_only {
            self.latch.clock(addr);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, mut addr: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            self.latch.clock(addr);
        }
        if self.reg[0] & 0x80 != 0 {
            addr = self.latch.pattern(addr, 0x1000);
        }
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.latch.clock(addr);
        self.pages.write_chr(cart, addr, value);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.have_eeprom {
            vec![self.eeprom.storage().to_vec()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if self.have_eeprom {
            if let Some(block) = blocks.first() {
                self.eeprom.set_storage(block);
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u32(self.pages.prg_size as u32);
        w.write_u32(self.pages.prg_units);
        w.write_bytes(&self.reg);
        w.write_bool(self.have_eeprom);
        self.eeprom.save_558(w);
        if self.have_eeprom {
            w.write_bytes(b"558E");
            w.write_bytes(self.eeprom.storage());
        }
        self.latch.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.pages.prg_size = r.read_u32()? as usize;
        self.pages.prg_units = r.read_u32()?;
        r.read_into(&mut self.reg)?;
        self.have_eeprom = r.read_bool()?;
        self.eeprom.load_558(r)?;
        // Snapshots without the extension only saved the serial port.
        if self.have_eeprom && r.consume_prefix(b"558E") {
            self.eeprom.set_storage(r.read_bytes(512)?);
        }
        // Old snapshots encoded the selected half in the pattern pages.
        self.latch.load(r, self.pages.chr[0].base == 0x1000)?;
        self.pages.set_chr8(0);
        Ok(())
    }
}
