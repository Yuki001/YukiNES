//! Rainbow v1.3 prototype. PRG banking uses paired high and low registers,
//! with a fixed 8 KiB CHR RAM window and vertical CIRAM wiring.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy, Default)]
struct Page {
    number: u32,
    ram: bool,
}

impl Page {
    fn offset(self, addr: u16) -> usize {
        (self.number as usize) << 12 | usize::from(addr & 0xFFF)
    }
}

#[derive(Default)]
pub struct Mapper3872 {
    regs: [u8; 32],
    pages: [Page; 8],
}

impl Mapper3872 {
    pub fn new(cart: &mut CartData) -> Self {
        let mut board = Self::default();
        board.reset(cart);
        board
    }

    fn sync(&mut self) {
        let mode = self.regs[0] & 7;
        for (slot, page) in self.pages.iter_mut().enumerate() {
            // Each window takes its bank from its first 4 KiB slot.
            // In mode 2 the last selector drives $C000, leaving $E000 latched.
            let (reg, width) = match mode {
                0 => (0, 8),
                1 => (slot & 4, 4),
                2 if slot < 4 => (0, 4),
                2 if slot < 6 => (6, 2),
                2 => break,
                3 => (slot & 6, 2),
                _ => (slot, 1),
            };
            let bank = u16::from_be_bytes([self.regs[8 + reg], self.regs[0x18 + reg]]);
            page.ram = match mode {
                1 => false,
                2 if slot < 4 => true,
                _ => bank & 0x8000 != 0,
            };
            page.number = u32::from(bank & 0x7FFF) * width + slot as u32 % width;
        }
    }

    fn page(&self, addr: u16) -> Page {
        self.pages[usize::from(addr >> 12) & 7]
    }

    fn ram_offset(cart: &CartData, offset: usize) -> Option<usize> {
        let size = (cart.prg_ram_size + cart.prg_ram_save_size).min(cart.wram.len());
        offset.checked_rem(size)
    }
}

impl Mapper for Mapper3872 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs.fill(0);
        self.regs[0x18] = 0xFF;
        self.regs[0x1C] = 0xFF;
        cart.mirroring = Mirroring::Vertical;
        self.sync();
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr & 0xF100 != 0x4100 {
            return;
        }
        let index = if addr == 0x4120 { 0x18 } else { addr as u8 };
        if let Some(reg) = self.regs.get_mut(usize::from(index)) {
            *reg = val;
            self.sync();
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let page = self.page(addr);
        if page.ram {
            Self::ram_offset(cart, page.offset(addr)).map_or(ctx.open_bus, |i| cart.wram[i])
        } else {
            cart.read_prg_bank(page.number as i32, 4096, usize::from(addr))
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let page = self.page(addr);
        if page.ram {
            if let Some(i) = Self::ram_offset(cart, page.offset(addr)) {
                cart.wram[i] = val;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(0, 8192, usize::from(addr))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        cart.write_chr_bank(0, 8192, usize::from(addr), val);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        // Mode 2 retains these pages independently of the current registers.
        for page in &self.pages[6..] {
            w.write_u32(page.number);
            w.write_bool(page.ram);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.regs.copy_from_slice(r.read_bytes(32)?);
        for page in &mut self.pages[6..] {
            page.number = r.read_u32()? & 0x3FFFF;
            page.ram = r.read_bool()?;
        }
        cart.mirroring = Mirroring::Vertical;
        self.sync();
        Ok(())
    }
}
