//! NES 2.0 Mapper 666 (RC666). The CPU, pattern fetches and nametable
//! generator share one 8 KiB dual-port RAM.

mod audio;
mod math;
mod video;

use audio::Audio;
use math::Math;
use video::Video;

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::{StateReader, StateWriter};

#[derive(Default)]
struct Registers {
    mode: u8,
    // Windows start on a 4 KiB boundary. The two low slots precede the
    // eight high slots in both halves of the register file.
    high: [u8; 10],
    low: [u8; 10],
    staged: u8,
    fpga_bank: u8,
    port_addr: u16,
    port_ctrl: u8,
    fill: u8,
    line: u8,
    offset: u8,
    irq_enabled: bool,
    pending: bool,
    irq_age: u8,
    parity: bool,
    scanline: u8,
    status: u8,
}

enum Window {
    Open,
    Rom(usize),
    Work(usize),
    Fpga(usize),
}

impl Registers {
    fn new() -> Self {
        Self {
            low: [0, 1, 0, 0, 0, 0, 2, 0, 3, 0],
            offset: 0x87,
            ..Self::default()
        }
    }

    fn window(&self, cart: &CartData, addr: u16) -> Window {
        if addr < 0x6000 {
            return Window::Open;
        }
        let size = match (addr, self.mode & 7) {
            (..=0x7fff, _) if self.mode & 0x80 != 0 => 0x1000,
            (..=0x7fff, _) => 0x2000,
            (_, 0) => 0x8000,
            (_, 1) | (..=0xbfff, 2) => 0x4000,
            (_, 2 | 3) => 0x2000,
            _ => 0x1000,
        };
        let a = usize::from(addr);
        let i = ((a & !(size - 1)) - 0x6000) >> 12;
        let hi = self.high[i];
        let bank = usize::from(u16::from_be_bytes([hi & 0x3f, self.low[i]]));
        let offset = a & (size - 1);
        // ROM sizes need not be powers of two or whole 32 KiB banks.
        match hi >> 6 {
            2 => {
                let banks = (cart.wram.len() / size).max(1);
                Window::Work((bank % banks * size + offset) % cart.wram.len().max(1))
            }
            3 => Window::Fpga((bank * size + offset) & 0x1fff),
            _ => Window::Rom((bank * size + offset) % cart.prg.len().max(1)),
        }
    }

    fn fpga_index(&self, addr: u16) -> usize {
        match addr {
            0x4800..=0x4fff => 0x1800 | usize::from(addr & 0x7ff),
            _ => (usize::from(self.fpga_bank) << 12) | usize::from(addr & 0xfff),
        }
    }

    fn advance(&mut self) {
        let step = if self.port_ctrl & 0x40 != 0 { 32 } else { 1 };
        self.port_addr = (self.port_addr + step) & 0x1fff;
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.mode);
        w.write_bytes(&self.high);
        w.write_bytes(&self.low);
        w.write_u8(self.staged);
        w.write_u8(self.fpga_bank);
        w.write_u16(self.port_addr);
        w.write_u8(self.port_ctrl);
        w.write_u8(self.fill);
        w.write_u8(self.line);
        w.write_u8(self.offset);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.pending);
        w.write_u8(self.irq_age);
        w.write_bool(self.parity);
        w.write_u8(self.scanline);
        w.write_u8(self.status);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.mode = r.read_u8()?;
        r.read_into(&mut self.high)?;
        r.read_into(&mut self.low)?;
        self.staged = r.read_u8()?;
        self.fpga_bank = r.read_u8()? & 1;
        self.port_addr = r.read_u16()? & 0x1fff;
        self.port_ctrl = r.read_u8()? & 0xc0;
        self.fill = r.read_u8()?;
        self.line = r.read_u8()?;
        self.offset = r.read_u8()?.clamp(1, 170);
        self.irq_enabled = r.read_bool()?;
        self.pending = r.read_bool()?;
        self.irq_age = r.read_u8()?;
        self.parity = r.read_bool()?;
        self.scanline = r.read_u8()?;
        self.status = r.read_u8()? & 0xc0;
        Ok(())
    }
}

pub struct Mapper666 {
    regs: Registers,
    math: Math,
    video: Video,
    audio: Audio,
}

impl Mapper666 {
    pub fn new(cart: &CartData) -> Self {
        Self {
            regs: Registers::new(),
            math: Math::default(),
            video: Video::new(cart),
            audio: Audio::default(),
        }
    }

    fn restart(&mut self, cart: &CartData, hard: bool) {
        self.regs = Registers::new();
        self.math = Math::default();
        self.video.reset(cart, hard);
        self.audio = Audio::default();
    }

    fn write_memory(&mut self, cart: &mut CartData, addr: u16, val: u8) {
        match self.regs.window(cart, addr) {
            Window::Work(i) => {
                if let Some(byte) = cart.wram.get_mut(i) {
                    *byte = val;
                }
            }
            Window::Fpga(i) => self.video.fpga[i] = val,
            Window::Rom(_) | Window::Open => {}
        }
    }
}

impl Mapper for Mapper666 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.restart(cart, true);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.restart(cart, false);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        self.write_memory(cart, addr, val);
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match self.regs.window(cart, addr) {
            Window::Open => ctx.open_bus,
            Window::Rom(i) => cart.prg.get(i).copied().unwrap_or(ctx.open_bus),
            Window::Work(i) => cart.wram.get(i).copied().unwrap_or(ctx.open_bus),
            Window::Fpga(i) => self.video.fpga[i],
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if matches!(addr, 0xfffa | 0xfffb) {
            self.clear_irq_line();
        }
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        if !self.audio.write(cart, addr, val, self.regs.low[2]) {
            self.write_memory(cart, addr, val);
        }
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let regs = &self.regs;
        match addr {
            0x4100 => regs.mode,
            0x4110 => regs.port_addr as u8,
            0x4111 => regs.port_ctrl | (regs.port_addr >> 8) as u8,
            0x4112 => self.video.fpga[usize::from(regs.port_addr)],
            0x4113 => regs.fill,
            0x4114 => 0,
            0x4120..=0x414f | 0x4170..=0x4178 => self.video.read(addr).unwrap_or(ctx.open_bus),
            0x4150 => regs.scanline,
            0x4151 => regs.status,
            0x4154 => regs.irq_age,
            // The write immediately after OAM DMA marks PUT. Report that
            // phase as negative so BMI +0 aligns controller reads to GET,
            // away from DMC reload halts. Keep the saved counter unchanged.
            0x4157 => u8::from(!regs.parity) << 7,
            0x4160 => 0x66,
            0x4161 => u8::from(regs.pending) << 7,
            0x4162 => 0xff,
            0x4164..=0x416f => self.math.peek(addr),
            0x4800..=0x5fff => self.video.fpga[regs.fpga_index(addr)],
            _ => self
                .audio
                .peek(cart, addr, ctx.open_bus)
                .unwrap_or(ctx.open_bus),
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if matches!(addr, 0x4040..=0x4097 | 0x4180..=0x41fe) {
            return self
                .audio
                .read(cart, addr, ctx.open_bus)
                .unwrap_or(ctx.open_bus);
        }
        let val = self.peek_cpu_exp(cart, addr, ctx);
        match addr {
            0x4112 if self.regs.port_ctrl & 0x80 != 0 => self.regs.advance(),
            0x4151 => self.clear_irq_line(),
            0x416c => self.math.advance_random(),
            _ => {}
        }
        val
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        let regs = &mut self.regs;
        match addr {
            0x4100 => regs.mode = val,
            0x4106..=0x410f => regs.high[usize::from(addr - 0x4106)] = val,
            0x4110 => regs.port_addr = (regs.port_addr & 0x1f00) | u16::from(val),
            0x4111 => {
                regs.port_ctrl = val & 0xc0;
                regs.port_addr = (regs.port_addr & 0xff) | (u16::from(val & 0x1f) << 8);
            }
            0x4112 => {
                self.video.fpga[usize::from(regs.port_addr)] = val;
                if regs.port_ctrl & 0x80 != 0 {
                    regs.advance();
                }
            }
            0x4113 => regs.fill = val,
            0x4114 => {
                // Block fill always advances the pointer, even in manual mode.
                let count = if val == 0 { 1024 } else { usize::from(val) * 4 };
                for _ in 0..count {
                    self.video.fpga[usize::from(regs.port_addr)] = regs.fill;
                    regs.advance();
                }
            }
            0x4115 => regs.fpga_bank = val & 1,
            0x4116..=0x411f => regs.low[usize::from(addr - 0x4116)] = val,
            0x4120..=0x414f | 0x4170..=0x4178 => self.video.write(addr, val),
            0x4150 => regs.line = val,
            0x4151 => regs.irq_enabled = true,
            0x4152 => {
                regs.irq_enabled = false;
                regs.pending = false;
            }
            0x4153 => regs.offset = val.clamp(1, 170),
            0x4157 => regs.parity = false,
            0x4158 => regs.staged = val,
            0x4159 => {
                regs.high[8] = regs.staged;
                regs.low[8] = val;
            }
            0x4164..=0x416f => self.math.write(addr, val),
            0x4800..=0x5fff => self.video.fpga[regs.fpga_index(addr)] = val,
            0x4023 | 0x4040..=0x408a | 0x4180..=0x41ec | 0x41fe => {
                self.audio.write(cart, addr, val, regs.low[2]);
            }
            _ => {}
        }
    }

    fn irq_line(&self) -> bool {
        self.regs.pending
    }

    fn clear_irq_line(&mut self) {
        self.regs.pending = false;
    }

    fn ppu_clock(&mut self, _: &mut CartData, _: u16, ctx: &PpuBusCtx) {
        let regs = &mut self.regs;
        let visible = (0..240).contains(&ctx.scanline);
        regs.scanline = if visible { ctx.scanline as u8 } else { 0 };
        regs.status = if !visible || !ctx.render_enabled {
            0
        } else if ctx.dot >= 256 {
            0xc0
        } else {
            0x40
        };
        if regs.irq_enabled
            && regs.status != 0
            && regs.line != 0
            && regs.line == regs.scanline
            && ctx.dot == (2 * i32::from(regs.offset) - 1).min(320)
        {
            regs.pending = true;
            regs.irq_age = 0;
        }
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn ciram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        self.video.ciram_index(cart, addr)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        self.video.peek_nt(cart, addr, ctx)
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, val: u8) {
        self.video.write_nt(cart, addr, val);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        self.video.ppu_read(cart, addr, ctx)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, ctx: &PpuBusCtx) {
        self.video.ppu_write(cart, addr, val, ctx);
    }

    fn background_tile(
        &self,
        cart: &CartData,
        ciram: &[u8],
        v: u16,
        pattern_base: u16,
        ctx: &PpuBusCtx,
    ) -> Option<[u8; 3]> {
        self.video
            .background_tile(cart, ciram, v, pattern_base, ctx)
    }

    fn private_chr_ram_is_auxiliary(&self) -> bool {
        true
    }

    fn private_chr_ram(&self) -> Option<&[u8]> {
        (!self.video.chr_ram.is_empty()).then_some(self.video.chr_ram.as_slice())
    }

    fn private_chr_ram_mut(&mut self) -> Option<&mut [u8]> {
        (!self.video.chr_ram.is_empty()).then_some(self.video.chr_ram.as_mut_slice())
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, cart: &mut CartData, ctx: &CpuBusCtx) {
        self.regs.irq_age = self.regs.irq_age.wrapping_add(1);
        self.regs.parity = !self.regs.parity;
        self.audio.tick(cart, ctx.machine);
    }

    fn expansion_audio_level(&self, _: &CartData) -> f32 {
        self.audio.mix(&[])
    }

    fn mix_expansion_audio(&self, _: &CartData, gains: &[f32]) -> f32 {
        self.audio.mix(gains)
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.regs.save(w);
        self.math.save(w);
        self.video.save(w);
        self.audio.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        self.regs.load(r)?;
        self.math.load(r)?;
        self.video.load(r)?;
        self.audio.load(cart, r)
    }
}
