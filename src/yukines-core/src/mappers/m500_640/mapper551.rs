//! NES 2.0 mapper 551: DSOUNDV1/FL-TR8MA (`178.c` subset).
//!
//! Compared to mapper 178 the mirroring is hard-wired to the header and the
//! internal CHR-RAM is unused (CHR-ROM banks come from `$4800-$4FFF`). The
//! Each active `$5800` write sends a decoded ADPCM sample to the APU DAC.
//! Reads expose the busy bit until the sample timer expires.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{code_from_mirroring, pow2_ceil, ChrSrc, PageTable};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// ADPCM step sizes (`step_size` in `178.c`).
const PCM_STEP_SIZE: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];
/// Step adjustment (`step_adj` in `178.c`).
const PCM_STEP_ADJ: [i32; 16] = [-1, -1, -1, -1, 2, 5, 7, 9, -1, -1, -1, -1, 2, 5, 7, 9];

pub struct Mapper551 {
    pages: PageTable,
    reg: [u8; 4],
    /// Header mirroring, which this board hard-wires.
    header_mirror: Mirroring,
    pcm_enable: bool,
    pcm_latch: i16,
    pcm_clock: i16,
    pcm_sample: Option<u8>,
    pcm_acc: i32,
    pcm_step: i32,
}

impl Mapper551 {
    pub fn new(cart: &mut CartData) -> Mapper551 {
        let mut mapper = Mapper551 {
            pages: Self::new_pages(cart),
            reg: [0; 4],
            header_mirror: cart.mirroring,
            pcm_enable: false,
            pcm_latch: 0x3F6,
            pcm_clock: 0x3F6,
            pcm_sample: None,
            pcm_acc: 0,
            pcm_step: 0,
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn sync(&mut self, cart: &mut CartData) {
        let sbank = i32::from(self.reg[1] & 0x07);
        let bbank = i32::from(self.reg[2]);
        if self.reg[0] & 0x02 != 0 {
            self.pages.set_prg16(0x8000, (bbank << 3) | sbank);
            if self.reg[0] & 0x04 != 0 {
                self.pages
                    .set_prg16(0xC000, (bbank << 3) | 6 | i32::from(self.reg[1] & 0x01));
            } else {
                self.pages.set_prg16(0xC000, (bbank << 3) | 7);
            }
        } else {
            let bank = (bbank << 3) | sbank;
            if self.reg[0] & 0x04 != 0 {
                self.pages.set_prg16(0x8000, bank);
                self.pages.set_prg16(0xC000, bank);
            } else {
                self.pages.set_prg32(0x8000, bank >> 1);
            }
        }
        self.pages.set_prg_ram(0x6000, 0, 8192);
        self.pages.set_chr8(i32::from(self.reg[3]));
        self.pages.mirror = self.header_mirror;
        self.pages.mirror_code = code_from_mirroring(self.header_mirror);
        self.pages.apply_mirror(cart);
    }

    /// `decode`: one ADPCM nibble into the accumulator.
    fn decode_pcm(&mut self, code: u8) {
        let step = (self.pcm_step / 16) as usize;
        let nibble = usize::from(code & 0x0F);
        let scale = PCM_STEP_SIZE[step.min(48)];
        let value = (2 * (nibble & 0x07) as i32 + 1) * scale / 8;
        self.pcm_acc += if nibble & 0x08 != 0 { -value } else { value };
        if self.pcm_acc & !0x7FF != 0 {
            self.pcm_acc |= !0xFFF;
        } else {
            self.pcm_acc &= 0xFFF;
        }
        self.pcm_step += PCM_STEP_ADJ[nibble & 7] * 16;
        self.pcm_step = self.pcm_step.clamp(0, 48 * 16);
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        match page.src {
            ChrSrc::Cart => cart
                .chr
                .get(page.base + usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0xFF),
            ChrSrc::Zero => 0,
        }
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.src == ChrSrc::Cart && page.writable {
            if let Some(cell) = cart.chr.get_mut(page.base + usize::from(addr & 0x3FF)) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper551 {
    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pages = Self::new_pages(cart);
        self.pcm_sample = None;
        self.reg = [0; 4];
        self.header_mirror = cart.mirroring;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pcm_sample = None;
        self.reg = [0; 4];
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr, ctx.open_bus),
            0x6000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr, ctx.open_bus),
            0x6000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4020..=0x5FFF => self.write_exp(cart, addr, value),
            0x6000..=0x7FFF => self.pages.write_prg_wram(cart, addr, value),
            _ => {}
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.pages.write_prg_wram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.pcm_enable {
            self.pcm_latch -= 1;
            if self.pcm_latch <= 0 {
                self.pcm_latch += self.pcm_clock;
                self.pcm_enable = false;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn has_bus_engine(&self) -> bool {
        true
    }

    fn take_pcm_sample(&mut self) -> Option<u8> {
        self.pcm_sample.take()
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_bool(self.pcm_enable);
        w.write_i16(self.pcm_latch);
        w.write_i16(self.pcm_clock);
        w.write_i32(self.pcm_acc);
        w.write_i32(self.pcm_step);
        if let Some(sample) = self.pcm_sample {
            w.write_bytes(b"PCM5");
            w.write_u8(sample);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.pcm_enable = r.read_bool()?;
        self.pcm_latch = r.read_i16()?;
        self.pcm_clock = r.read_i16()?;
        self.pcm_acc = r.read_i32()?;
        self.pcm_step = r.read_i32()?;
        self.pcm_sample = if r.consume_prefix(b"PCM5") {
            Some(r.read_u8()?)
        } else {
            None
        };
        Ok(())
    }
}

impl Mapper551 {
    /// `M178ReadSnd`.
    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if addr == 0x5800 {
            (open_bus & 0xBF) | if self.pcm_enable { 0 } else { 0x40 }
        } else {
            open_bus
        }
    }

    /// `M551Write` / `M178WriteSnd`.
    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x4800..=0x4FFF).contains(&addr) {
            self.reg[usize::from(addr & 3)] = value;
            self.sync(cart);
        } else if addr == 0x5800 {
            if value & 0xF0 != 0 {
                self.pcm_enable = true;
                self.decode_pcm(value & 0x0F);
                self.pcm_sample = Some((self.pcm_acc >> 8) as u8);
            } else {
                self.pcm_enable = false;
            }
        }
    }
}
