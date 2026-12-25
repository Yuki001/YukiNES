//! VT369-only address decoding, clock dividers and DMA.

use std::collections::VecDeque;
use std::sync::Arc;

use super::Bus;
use crate::error::{EmuError, EmuResult};
use crate::machine::Machine;
use crate::mappers::CpuBusCtx;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::vt::vt32_apu::Alu;
use crate::vt::vt369_spu::{Vt369Spu, BIOS_SIZE};
use crate::vt::{vt369_outer8k, Vt369SoundMode};

#[derive(Clone, Copy)]
struct Dma {
    source: u16,
    target: u16,
    remaining: u16,
    vram: bool,
}

#[derive(Default)]
pub(super) struct Clock {
    ppu_phase: u8,
    apu_phase: u8,
    // Number of SPU oscillator clocks per main CPU cycle in the current mode.
    quantum: u8,
}

#[derive(Default)]
pub(crate) struct Vt369Bus {
    pub(super) bios: Option<Arc<[u8; BIOS_SIZE]>>,
    pub(super) spu: Vt369Spu,
    clock: Clock,
    alu: Alu,
    pub(super) dma_low: u8,
    dma_target: u16,
    dma: VecDeque<Dma>,
}

impl Vt369Bus {
    pub(super) fn bios<'a>(&'a self, cart: &'a CartData) -> Option<&'a [u8; BIOS_SIZE]> {
        cart.vt369_embedded_rom()
            .and_then(|bytes| bytes.try_into().ok())
            .or(self.bios.as_deref())
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.clock.ppu_phase);
        w.write_u8(self.clock.apu_phase);
        w.write_u8(self.clock.quantum);
        w.write_u8(self.dma_low);
        w.write_u16(self.dma_target);
        w.write_u32(self.dma.len() as u32);
        for dma in &self.dma {
            w.write_u16(dma.source);
            w.write_u16(dma.target);
            w.write_u16(dma.remaining);
            w.write_bool(dma.vram);
        }
        self.alu.save(w);
        self.spu.save(w);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.clock.ppu_phase = r.read_u8()?;
        self.clock.apu_phase = r.read_u8()?;
        self.clock.quantum = r.read_u8()?;
        self.dma_low = r.read_u8()?;
        self.dma_target = r.read_u16()?;
        let count = r.read_u32()? as usize;
        if self.clock.ppu_phase >= 30
            || self.clock.apu_phase >= 6
            || !matches!(self.clock.quantum, 0..=3 | 6)
            || self.dma_target >= 0x4000
            || count > r.remaining() / 7
        {
            return Err(EmuError::corrupt_state("Invalid VT369 clock or DMA queue."));
        }
        self.dma.clear();
        for _ in 0..count {
            let dma = Dma {
                source: r.read_u16()?,
                target: r.read_u16()?,
                remaining: r.read_u16()?,
                vram: r.read_bool()?,
            };
            if dma.target >= 0x4000 || !(1..=256).contains(&dma.remaining) {
                return Err(EmuError::corrupt_state("Invalid VT369 DMA transfer."));
            }
            self.dma.push_back(dma);
        }
        self.alu.load(r)?;
        self.spu.load(r)
    }
}

impl Bus {
    pub(crate) fn is_vt369(&self) -> bool {
        self.cart.data.console_kind == crate::rom::ConsoleKind::Vt369
    }

    fn vt369(&self) -> Option<&Vt369Bus> {
        self.vt_regs.as_deref()?.vt369.as_deref()
    }

    fn vt369_mut(&mut self) -> Option<&mut Vt369Bus> {
        self.vt_regs.as_deref_mut()?.vt369.as_deref_mut()
    }

    pub(crate) fn configure_vt369(
        &mut self,
        bios: Option<Arc<[u8; BIOS_SIZE]>>,
        mode: Vt369SoundMode,
    ) {
        let Some(regs) = self.vt_regs.as_deref_mut() else {
            return;
        };
        if let Some(vt) = regs.vt369.as_deref_mut() {
            vt.bios = bios;
            if vt.spu.mode != mode {
                vt.spu.mode = mode;
                if regs.reg4100[0x62] == 0x0D {
                    vt.spu.start();
                }
            }
        }
    }

    pub(crate) fn set_vt369_bios(&mut self, bios: Option<Arc<[u8; BIOS_SIZE]>>) {
        if let Some(vt) = self.vt369_mut() {
            vt.bios = bios;
        }
    }

    pub(crate) fn vt369_sound_mode(&self) -> Option<Vt369SoundMode> {
        self.vt369().map(|vt| vt.spu.mode)
    }

    pub(super) fn reset_vt369(&mut self) {
        if let Some(vt) = self.vt369_mut() {
            vt.clock = Clock::default();
            vt.dma.clear();
            vt.dma_low = 0;
            vt.dma_target = 0;
            vt.alu = Alu::default();
            vt.spu.start();
            self.apu.enable_vt369();
        }
    }

    pub(crate) fn tick_vt369_ppu(&mut self) {
        let regs = self.vt_regs.as_deref_mut().unwrap();
        let vt = regs.vt369.as_deref_mut().unwrap();
        // Six oscillator ticks per base CPU/APU cycle. The divider retains
        // fractional progress across writes to either speed bit.
        let mut quantum = if regs.reg4100[0x1C] & 0x80 != 0 { 2 } else { 6 };
        if regs.reg4100[0x1F] & 1 != 0 {
            quantum /= 2;
        }
        vt.clock.quantum = quantum;
        let ratio = if self.machine == Machine::Pal { 16 } else { 15 };
        let phase = vt.clock.ppu_phase + quantum * ratio;
        vt.clock.ppu_phase = phase % 30;
        let before = self.ppu.frame_count;
        for _ in 0..phase / 30 {
            self.ppu
                .tick_vt(&mut self.cart, self.game_genie.as_ref(), regs);
        }
        if self.ppu.frame_count != before && !self.vs.secondary {
            self.input.finish_frame();
        }
    }

    pub(crate) fn tick_vt369_apu(&mut self) {
        self.apu.suppress_audio_output = self.ppu.is_overclock_scanline();
        self.input.tick_peripherals(self.machine);
        let regs = self.vt_regs.as_deref_mut().unwrap();
        let offset = (usize::from(regs.relative8k)
            | vt369_outer8k(self.cart.data.mapper_number, regs))
            << 13;
        let vt = regs.vt369.as_deref_mut().unwrap();
        let cycles = vt.clock.quantum;
        if cycles == 0 {
            return;
        }
        if regs.reg4100[0x62] == 0x0D {
            let data = &self.cart.data;
            let bios = data
                .vt369_embedded_rom()
                .and_then(|bytes| bytes.try_into().ok())
                .or(vt.bios.as_deref());
            vt.spu.clock(&data.prg, bios, offset, cycles);
        }
        vt.clock.apu_phase += cycles;
        if vt.clock.apu_phase >= 6 {
            vt.clock.apu_phase -= 6;
            vt.alu.busy = vt.alu.busy.saturating_sub(1);
            self.apu.tick_vt369(
                &mut self.input,
                &mut self.cart,
                self.machine,
                vt.spu.dac(),
                regs.reg2000[0x1E] & 0x10 != 0,
            );
        }
    }

    pub(crate) fn dma_put_cycle(&self, cycle: i64) -> bool {
        if self.is_vt369() {
            cycle & 1 != 0
        } else {
            self.apu.put_cycle
        }
    }

    pub(crate) fn oam_dma_low(&self, control: u8) -> u8 {
        self.vt369().map_or(control & 0xF0, |vt| vt.dma_low)
    }

    pub(crate) fn step_vt369_dma(&mut self, cycle: i64) -> bool {
        let Some(mut dma) = self.vt369_mut().and_then(|vt| vt.dma.pop_front()) else {
            return false;
        };
        let pins = (self.cpu_address_bus, self.open_bus, self.internal_bus);
        let value = self.dma_cpu_read_inner::<true>(dma.source, cycle);
        (self.cpu_address_bus, self.open_bus, self.internal_bus) = pins;
        let regs = self.vt_regs.as_deref().unwrap();
        if dma.vram {
            dma.target = self.ppu.vt369_dma_vram(
                dma.target,
                value,
                &mut self.cart,
                self.game_genie.as_ref(),
            );
        } else {
            self.ppu.vt369_write_register(
                0x2004,
                value,
                &mut self.cart,
                self.game_genie.as_ref(),
                regs,
            );
        }
        dma.source = dma.source.wrapping_add(1);
        dma.remaining -= 1;
        if dma.remaining != 0 {
            self.vt369_mut().unwrap().dma.push_front(dma);
        }
        true
    }

    pub(super) fn read_vt369(&self, addr: u16) -> Option<u8> {
        let vt = self.vt369()?;
        match addr {
            0x1000..=0x1FFF => Some(
                vt.bios(&self.cart.data)
                    .map_or(self.open_bus, |rom| rom[usize::from(addr & 0xFFF)]),
            ),
            0x3000..=0x3FFF => Some(self.peek_nametable(addr)),
            0x4119 => Some(0),
            0x4800..=0x4FFF => Some(vt.spu.ram[0x1800 | usize::from(addr & 0x7FF)]),
            _ => vt.alu.read(addr),
        }
    }

    pub(super) fn write_vt369(&mut self, addr: u16, mut value: u8, ctx: &CpuBusCtx) -> bool {
        let regs = self.vt_regs.as_deref_mut().unwrap();
        let vt = regs.vt369.as_deref_mut().unwrap();
        let enhanced = regs.reg2000[0x1E] != 0;
        match addr {
            0x1000..=0x1FFF => {}
            0x2000..=0x2008 => {
                if addr == 0x2006 {
                    vt.dma_target = self.ppu.vt369_dma_address(vt.dma_target, value);
                }
                self.ppu.vt369_write_register(
                    addr,
                    value,
                    &mut self.cart,
                    self.game_genie.as_ref(),
                    regs,
                );
            }
            0x2010 | 0x201E => {
                if value != 0 {
                    self.apu.stop_vt369_dmc();
                }
                self.write_vt(addr, value, ctx);
            }
            0x3000..=0x3FFF => {
                self.ppu
                    .poke_nametable(&mut self.cart, self.game_genie.as_ref(), addr, value)
            }
            0x4010 | 0x4015 if enhanced || regs.reg2000[0x10] != 0 => {
                if addr == 0x4015 {
                    value &= !0x10;
                    self.apu.write_register(addr, value);
                }
            }
            0x4014 if regs.reg4100[0x1C] & 0x80 != 0 => {
                let control = self.vt_dma_control.unwrap();
                let shift = (control >> 1) & 7;
                let len = if shift == 0 { 256 } else { 1 << shift };
                vt.dma.push_back(Dma {
                    source: u16::from_le_bytes([vt.dma_low, value]),
                    target: vt.dma_target,
                    remaining: len,
                    vram: control & 1 != 0,
                });
                vt.dma_target = (vt.dma_target + len) & 0x3FFF;
            }
            0x4024 => {
                if enhanced {
                    vt.dma_low = value;
                }
            }
            0x4034 => {
                if regs.reg2000[0x1D] & 1 == 0 {
                    vt.dma_low = value & 0xF0;
                }
                self.vt_dma_control = Some(value);
            }
            0x412D if value == 0 => {
                vt.dma_low = 0;
                self.write_vt(addr, value, ctx);
            }
            0x4130..=0x4137 => vt.alu.write(addr, value),
            0x4162 => {
                if value == 0x0D
                    && (vt.spu.mode == Vt369SoundMode::Lle || regs.reg4100[0x62] != 0x0D)
                {
                    vt.spu.start();
                }
                self.write_vt(addr, value, ctx);
            }
            0x4201 => {
                let start = usize::from(value) << 8;
                let video = self.ppu.vt369_video_mut().unwrap();
                for (i, dest) in video.hires_oam.iter_mut().enumerate() {
                    *dest = self.ram[(start + i) & 0xFFF];
                }
            }
            0x4800..=0x4FFF => vt.spu.ram[0x1800 | usize::from(addr & 0x7FF)] = value,
            0x5000..=0x5FFF => self.ppu.vt369_write_palette(addr, value, enhanced),
            0x6000..=0x7FFF if regs.reg4100[0x1C] & 0x40 != 0 => {}
            _ => return false,
        }
        true
    }

    pub(crate) fn save_vt369_state(&self, w: &mut StateWriter) {
        self.vt369().unwrap().save(w);
        self.ppu.vt369_video().unwrap().save(w);
        self.apu.save_vt369_audio(w);
        if let Some(mouse) = self.input.vt_mouse {
            w.write_bytes(&mouse);
        }
        self.cart.mapper.save_vt369_state(w);
    }

    pub(crate) fn load_vt369_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.vt369_mut().unwrap().load(r)?;
        self.ppu.vt369_video_mut().unwrap().load(r)?;
        self.apu.load_vt369_audio(r)?;
        if let Some(mouse) = &mut self.input.vt_mouse {
            r.read_into(mouse)?;
        }
        self.cart.mapper.load_vt369_state(r)
    }
}
