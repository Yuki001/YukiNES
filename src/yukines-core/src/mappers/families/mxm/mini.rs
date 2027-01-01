//! MXM-0 minimapper. The compact board packs two palettes and the pattern
//! page in one byte. The large board drives the attribute bus directly.
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

const COLORS: [[u8; 16]; 2] = [
    [
        0x0f, 0x11, 0x2c, 0x3a, 0x0f, 0x18, 0x28, 0x39, 0x0f, 0x16, 0x28, 0x37, 0x0f, 0x00, 0x26,
        0x37,
    ],
    [
        0x0f, 0x11, 0x2c, 0x3b, 0x0f, 0x19, 0x29, 0x38, 0x0f, 0x17, 0x27, 0x39, 0x0f, 0x17, 0x10,
        0x39,
    ],
];

pub struct Mxm0 {
    expanded: bool,
    phase: bool,
    dim: bool,
    tile: u16,
    page: u8,
    fine_y: u8,
    reads: u8,
    rendering: bool,
}

impl Mxm0 {
    pub fn new(cart: &CartData) -> Result<Self, EmuError> {
        if cart.prg.len() != 0x8000
            || cart.chr_is_ram
            || !matches!(cart.chr.len(), 0x6000 | 0x80000)
        {
            return Err(EmuError::invalid_rom("Unsupported MXM-0 memory layout."));
        }
        Ok(Self {
            expanded: cart.chr.len() == 0x80000,
            phase: false,
            dim: true,
            tile: 0,
            page: 0,
            fine_y: 0,
            reads: 0,
            rendering: false,
        })
    }

    fn clock(&mut self) {
        self.reads += 1;
        if self.reads == 170 {
            self.reads = 0;
            self.fine_y = (self.fine_y + 1) & 7;
        }
    }

    fn attribute(&self, cart: &CartData, addr: u16) -> u8 {
        let tile = self.tile as usize;
        if self.expanded {
            // A10..13 select the tile within the 4x4 attribute cell.
            let sub = (tile & 3) | ((tile >> 3) & 12);
            let bank = ((self.phase as usize) << 7) | (usize::from(self.fine_y) << 4) | sub;
            cart.chr[0x40000 | (bank << 10) | usize::from(addr & 0x3ff)]
        } else {
            cart.chr[0x4000 | (usize::from(self.fine_y) << 10) | tile]
        }
    }
}

impl Mapper for Mxm0 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart).expect("validated MXM-0");
    }
    fn observes_ppu_bus(&self) -> bool {
        false
    }
    fn wram_enabled(&self) -> bool {
        false
    }
    fn observes_ppu_writes(&self) -> bool {
        true
    }
    fn on_ppu_reg_write(&mut self, addr: u16, _: u8) {
        if addr & 7 == 5 {
            self.fine_y = 7;
            self.reads = 0;
        }
    }
    fn cpu_read(&mut self, c: &CartData, a: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(c, a, ctx)
    }
    fn peek_cpu(&self, c: &CartData, a: u16, _: &CpuBusCtx) -> u8 {
        c.prg[usize::from(a & 0x7fff)]
    }
    fn cpu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &CpuBusCtx) {}
    fn peek_cpu_wram(&self, _: &CartData, a: u16, ctx: &CpuBusCtx) -> u8 {
        match a {
            0x6011 if !self.phase && self.dim => 0x1c,
            0x6010..=0x601f => COLORS[self.phase as usize][usize::from(a & 15)],
            _ => ctx.open_bus,
        }
    }
    fn cpu_write_wram(&mut self, _: &mut CartData, a: u16, v: u8, _: &CpuBusCtx) {
        let bit = v & 1 != 0;
        match a {
            0x6000 => self.phase = bit,
            0x6002 if !self.expanded => self.dim = bit,
            0x6003 if self.expanded => self.page = v & 3,
            0x6005 if self.expanded => self.rendering = bit,
            0x6006 if self.expanded => self.dim = bit,
            _ => {}
        }
    }
    fn ciram_index(&self, _: &CartData, a: u16) -> Option<usize> {
        (a & 0x3c0 != 0x3c0).then_some(usize::from(a & 0x7ff))
    }
    fn begin_nt_read(&mut self, c: &CartData, a: u16) -> Option<usize> {
        let index = self.ciram_index(c, a);
        if index.is_some() {
            self.tile = a & 0x3ff;
            self.clock();
        }
        index
    }
    fn read_nt(&mut self, c: &CartData, a: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            if !self.expanded {
                self.page = self.attribute(c, a) & 3;
            } else if self.rendering {
                self.page = (self.tile >> 8) as u8;
            }
            self.clock();
        }
        self.peek_nt(c, a, ctx)
    }
    fn peek_nt(&self, c: &CartData, a: u16, _: &PpuBusCtx) -> u8 {
        let value = self.attribute(c, a);
        if self.expanded {
            value
        } else {
            ((value >> if self.phase { 4 } else { 6 }) & 3) * 0x55
        }
    }
    fn ppu_read(&mut self, c: &CartData, a: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            self.clock();
        }
        c.chr[(usize::from(self.page) << 12) | usize::from(a & 0xfff)]
    }
    fn ppu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &PpuBusCtx) {}
    fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(self.phase);
        w.write_bool(self.dim);
        w.write_u16(self.tile);
        w.write_bytes(&[self.page, self.fine_y, self.reads]);
        w.write_bool(self.rendering);
    }
    fn load_state(
        &mut self,
        _: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> Result<(), EmuError> {
        self.phase = r.read_bool()?;
        self.dim = r.read_bool()?;
        self.tile = r.read_u16()? & 0x3ff;
        self.page = r.read_u8()? & 3;
        self.fine_y = r.read_u8()? & 7;
        self.reads = r.read_u8()? % 170;
        self.rendering = r.read_bool()?;
        Ok(())
    }
}
