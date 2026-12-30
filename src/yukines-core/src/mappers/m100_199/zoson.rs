//! Zoson VCD-G2002 host. The BIOS uses a fixed top bank, switches in the
//! player and font banks below it, and runs the DRAM probe from local RAM.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const LOCAL: usize = 8192;
const DRAM: usize = LOCAL + 4096;

#[derive(Default)]
pub(crate) struct Zoson {
    mode: u8,
    top: u8,
    slot: u8,
    page: u8,
    video: u8,
    pattern: u8,
    band: u8,
}

impl Zoson {
    pub(crate) fn new(cart: &mut CartData) -> Self {
        // Keep $6000-$7FFF, both 2 KiB scratch areas, and the 512 KiB
        // configuration of the paged expansion RAM independent.
        cart.prg_ram_size = DRAM + 512 * 1024;
        cart.resize_wram_from_header(cart.prg_ram_size);
        cart.chr_ram_size = 16384;
        cart.chr.resize(cart.chr_ram_size, 0);
        Self {
            top: 31,
            ..Self::default()
        }
    }

    fn local(addr: u16) -> usize {
        LOCAL + usize::from((addr & 0x1000) >> 1 | (addr & 0x7ff))
    }

    fn dram(&self, addr: u16) -> Option<usize> {
        (self.mode & 0xf0 == 0x50)
            .then_some(DRAM + usize::from(self.page & 15) * 32768 + usize::from(addr & 0x7fff))
    }
}

impl Mapper for Zoson {
    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::default();
        self.top = 31;
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        match addr {
            0x4800..=0x4fff | 0x5800..=0x5fff => cart.wram[Self::local(addr)],
            0x560c => 0xff, // Idle disk data line, no medium.
            _ => 0,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x4800..=0x4fff | 0x5800..=0x5fff => cart.wram[Self::local(addr)] = value,
            0x5000 => self.mode = value,
            0x5080 => self.slot = value,
            0x5100 => self.top = value,
            0x5180 => self.video = value,
            0x5388 => self.pattern = value & 3,
            0x5400 => self.page = value,
            _ => {}
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        if self.slot & 3 != 0 || self.mode & 0xf0 == 0x30 {
            return 0xff;
        }
        if addr >= 0xf000 {
            return cart.read_prg_bank(i32::from(self.top & 31), 4096, usize::from(addr & 0xfff));
        }
        if let Some(index) = self.dram(addr) {
            return cart.wram[index];
        }
        let bank = if addr < 0xc000 { self.mode & 7 } else { 7 };
        cart.read_prg_bank(i32::from(bank), 16384, usize::from(addr & 0x3fff))
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if let Some(index) = self.dram(addr) {
            cart.wram[index] = value;
        }
    }

    fn begin_nt_read(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        if addr & 0x3ff < 0x3c0 {
            self.band = (addr >> 8) as u8 & 3;
        }
        self.ciram_index(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if self.video & 1 == 0 {
            return cart.read_chr_bank(0, 8192, usize::from(addr & 0x1fff));
        }
        let page = if ctx.bg_fetch {
            self.band
        } else {
            self.pattern
        };
        cart.read_chr_bank(i32::from(page), 4096, usize::from(addr & 0xfff))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        if self.video & 1 == 0 {
            cart.write_chr_bank(0, 8192, usize::from(addr & 0x1fff), value);
        } else {
            cart.write_chr_bank(
                i32::from(self.pattern),
                4096,
                usize::from(addr & 0xfff),
                value,
            );
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&[
            self.mode,
            self.slot,
            self.page,
            self.video,
            self.pattern,
            self.band,
            self.top,
        ]);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        self.mode = r.read_u8()?;
        self.slot = r.read_u8()?;
        self.page = r.read_u8()?;
        self.video = r.read_u8()?;
        self.pattern = r.read_u8()? & 3;
        self.band = r.read_u8()? & 3;
        self.top = r.read_u8()?;
        Ok(())
    }
}
