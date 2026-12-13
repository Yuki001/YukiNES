//! NES 2.0 mapper 528: 831128C.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, pow2_ceil, ChrPage, PageTable, PrgPage,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper528 {
    pages: PageTable,
    reg: [u8; 5],
    creg: [u8; 8],
    game_sel: u8,
    irq: bool,
    irq_prescaler: i16,
    irq_vrc_count: u8,
    irq_vrc_latch: u8,
    irq_vrc_a: bool,
    irq_vrc_d: bool,
    irq_vrc_m: bool,
}

impl Mapper528 {
    pub fn new(cart: &mut CartData) -> Mapper528 {
        let mut pages = PageTable::new(cart);
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        let mut board = Mapper528 {
            pages,
            reg: [0; 5],
            creg: [0; 8],
            game_sel: 0,
            irq: false,
            irq_prescaler: 0,
            irq_vrc_count: 0,
            irq_vrc_latch: 0,
            irq_vrc_a: false,
            irq_vrc_d: false,
            irq_vrc_m: false,
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let mask = (self.game_sel << 4) | 0x0F;
        if self.reg[3] == 1 {
            self.pages.set_prg_ram(0x6000, 0, 8192);
        } else {
            self.pages.set_prg8(
                0x6000,
                i32::from((self.reg[3] & mask).wrapping_add(self.game_sel)),
            );
        }
        self.pages.set_prg8(
            0x8000,
            i32::from((self.reg[0] & mask).wrapping_add(self.game_sel << 4)),
        );
        self.pages.set_prg8(
            0xA000,
            i32::from((self.reg[1] & mask).wrapping_add(self.game_sel << 4)),
        );
        self.pages.set_prg8(
            0xC000,
            i32::from((!1u8 & mask).wrapping_add(self.game_sel << 4)),
        );
        self.pages.set_prg8(
            0xE000,
            i32::from(mask.wrapping_add(self.game_sel << 4)),
        );
        for index in 0..8 {
            self.pages.set_chr1(
                (index as u16) << 10,
                i32::from(self.creg[index]) + (i32::from(self.game_sel) << 8),
            );
        }
        let mirror = match self.reg[4] & 3 {
            0 => 1,
            1 => 0,
            2 => 2,
            _ => 3,
        };
        self.pages.set_mirror_code(mirror);
        self.pages.apply_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0x0F {
            0x0..=0x7 => self.creg[usize::from(addr & 7)] = value,
            0x8 => self.reg[3] = value,
            0x9 => self.reg[0] = value,
            0xA => self.reg[1] = value,
            0xB => {}
            0xC => self.reg[4] = value & 3,
            0xD => self.vrc_control(value),
            0xE => self.vrc_acknowledge(),
            _ => self.irq_vrc_latch = value,
        }
        self.game_sel = ((addr & 0x4000) >> 14) as u8;
        self.sync(cart);
    }

    fn vrc_control(&mut self, value: u8) {
        self.irq_vrc_d = value & 0x01 != 0;
        self.irq_vrc_a = value & 0x02 != 0;
        self.irq_vrc_m = value & 0x04 != 0;
        self.irq_prescaler = 341;
        if self.irq_vrc_a {
            self.irq_vrc_count = self.irq_vrc_latch;
        }
        self.irq = false;
    }

    fn vrc_acknowledge(&mut self) {
        self.irq_vrc_a = self.irq_vrc_d;
        self.irq = false;
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        cart.chr
            .get(page.base + usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0xFF)
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.writable {
            let index = page.base + usize::from(addr & 0x3FF);
            if let Some(cell) = cart.chr.get_mut(index) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper528 {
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
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.reg = [0, 1, 0, 0, 0];
        for (index, value) in self.creg.iter_mut().enumerate() {
            *value = index as u8;
        }
        self.game_sel = 0;
        self.irq = false;
        self.irq_prescaler = 0;
        self.irq_vrc_count = 0;
        self.irq_vrc_latch = 0;
        self.irq_vrc_a = false;
        self.irq_vrc_d = false;
        self.irq_vrc_m = false;
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x6000 {
            self.pages.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x6000..0x8000).contains(&addr) {
            self.pages.write_prg_wram(cart, addr, value);
        } else if (0xA000..=0xAFFF).contains(&addr) || (0xC000..=0xCFFF).contains(&addr) {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if !self.irq_vrc_a {
            return;
        }
        // In CPU mode the counter bypasses the scanline divider.
        if !self.irq_vrc_m {
            self.irq_prescaler -= 3;
            if self.irq_prescaler >= 0 {
                return;
            }
            self.irq_prescaler += 341;
        }
        if self.irq_vrc_count == 0xFF {
            self.irq = true;
            self.irq_vrc_count = self.irq_vrc_latch;
        } else {
            self.irq_vrc_count += 1;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.creg);
        w.write_u8(self.game_sel);
        w.write_bool(self.irq);
        w.write_i16(self.irq_prescaler);
        w.write_u8(self.irq_vrc_count);
        w.write_u8(self.irq_vrc_latch);
        w.write_bool(self.irq_vrc_a);
        w.write_bool(self.irq_vrc_d);
        w.write_bool(self.irq_vrc_m);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.creg)?;
        self.game_sel = r.read_u8()?;
        self.irq = r.read_bool()?;
        self.irq_prescaler = r.read_i16()?;
        self.irq_vrc_count = r.read_u8()?;
        self.irq_vrc_latch = r.read_u8()?;
        self.irq_vrc_a = r.read_bool()?;
        self.irq_vrc_d = r.read_bool()?;
        self.irq_vrc_m = r.read_bool()?;
        Ok(())
    }
}
