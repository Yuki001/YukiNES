//! VS. DualSystem. The two CPU/PPU pairs share a single 2 KiB RAM chip.
//! OUT1 on each CPU drives the other CPU's active-low IRQ. Only the primary
//! OUT1 also controls the RAM chip selects.

use crate::error::EmuResult;
use crate::mappers::m000_099::mapper099::Mapper099;
use crate::ppu::{FB_HEIGHT, FB_WIDTH};
use crate::rom::CartData;
use crate::{Bus, Cartridge, Machine, MachineCore, StateReader, StateWriter};

#[derive(Default)]
pub(crate) struct VsPort {
    pub active: bool,
    pub secondary: bool,
    pub irq: bool,
    request: bool,
    // A secondary instruction may finish ahead of the primary CPU.
    polls: std::collections::VecDeque<i64>,
}

impl VsPort {
    pub fn record_poll(&mut self, cycle: i64) {
        self.polls.push_back(cycle);
    }

    pub fn merge_polls(
        &mut self,
        main: &mut Bus,
        cpu: &crate::cpu::Cpu6502,
        frame_before: i64,
        lag_before: u64,
    ) {
        if self.polls.is_empty() {
            return;
        }
        // PPU dots precede the CPU read. Count complete CPU cycles since
        // scanline 240, including the PAL fractional dot accumulator.
        let ppu = &main.ppu;
        let boundary = (frame_before != ppu.frame_count).then(|| {
            let dots = (i64::from(ppu.scanline) - 240) * 341 + i64::from(ppu.dot);
            let elapsed = if main.machine == Machine::Pal {
                (dots * 5 + i64::from(cpu.dot_accum())) / 16
            } else {
                dots / 3
            };
            cpu.cycle - elapsed
        });
        while let Some(&cycle) = self.polls.front().filter(|&&c| c <= cpu.cycle) {
            self.polls.pop_front();
            if boundary.is_some_and(|start| cycle < start) {
                // Correct the just-finished frame without losing a later main read.
                let (_, _, polled) = main.input.lag_state();
                main.input.set_lag_state((lag_before, false, polled));
            } else {
                main.input.mark_polled();
            }
        }
    }

    pub fn write(&mut self, value: u8) {
        if self.active {
            self.request = value & 2 == 0;
        }
    }

    pub fn ram_blocked(&self) -> bool {
        if self.secondary {
            !self.irq
        } else {
            self.request
        }
    }

    pub fn status(&self, value: u8) -> u8 {
        if self.secondary {
            (value & !0x20) | 0x80
        } else if self.active {
            value & !0x40
        } else {
            value
        }
    }
}

/// Cabinet controls are wired in pairs. The Start/Select lines stay with
/// their own player even on panels with the two joysticks exchanged.
pub(crate) fn cabinet_buttons(cart: &CartData, mut p1: u8, mut p2: u8) -> (u8, u8) {
    if cart.input_device == 5 {
        (p1, p2) = ((p1 & 0x0C) | (p2 & 0xF3), (p2 & 0x0C) | (p1 & 0xF3));
    } else if cart.input_device == 6 {
        (p1, p2) = ((p1 & !2) | ((p2 & 1) << 1), (p2 & !1) | ((p1 & 2) >> 1));
    }
    let swap = |buttons: u8| (buttons & !0x0C) | ((buttons & 4) << 1) | ((buttons & 8) >> 1);
    let protection = if matches!(cart.vs_hardware_type, 4 | 6) {
        8
    } else {
        0
    };
    (swap(p1) | protection, swap(p2) | protection)
}

impl MachineCore {
    pub(crate) fn start_vs_peer(&mut self) {
        let data = &self.bus.cart.data;
        if data.mapper_number != 99 || data.console_type != 1 {
            return;
        }
        let prg = match (data.vs_hardware_type, data.prg.len()) {
            // Mahjong has three 8 KiB sockets per side. The protection CPU
            // on Raid on Bungeling Bay has just the final socket populated.
            (5, 0xC000 | 0x10000) => data.prg[data.prg.len() / 2..].to_vec(),
            (6, 0xA000 | 0xC000) => data.prg[0x8000..0xA000].to_vec(),
            (6, 0x10000) => data.prg[0x8000..].to_vec(),
            _ => return,
        };
        let chr = if data.chr.len() > 0x4000 {
            data.chr[0x4000..].to_vec()
        } else {
            data.chr.clone()
        };
        let sub = CartData {
            prg,
            chr_rom_size: if data.chr_is_ram { 0 } else { chr.len() },
            chr_is_ram: data.chr_is_ram,
            chr,
            wram: Vec::new(),
            console_type: data.console_type,
            console_kind: data.console_kind,
            vs_hardware_type: data.vs_hardware_type,
            vs_ppu_model: data.vs_ppu_model,
            input_device: data.input_device,
            mapper_number: 99,
            rom_crc32: data.rom_crc32,
            mirroring: data.mirroring,
            nes2: data.nes2,
            ..CartData::default()
        };
        let cart = Cartridge::new(sub, Box::new(Mapper099::new()));
        let mut peer = Box::new(MachineCore::new(Bus::new(cart, None, self.bus.machine)));
        peer.bus.ram.copy_from_slice(&self.bus.ram);
        peer.bus.vs = VsPort {
            active: true,
            secondary: true,
            ..VsPort::default()
        };
        self.bus.vs = VsPort {
            active: true,
            ..VsPort::default()
        };
        peer.cpu.s = 0;
        peer.cpu.set_p(0x34);
        peer.cpu.reset(&mut peer.bus);
        peer.cpu.cycle = self.cpu.cycle;
        peer.configure_vs_peer(&self.bus);
        self.vs_peer = Some(peer);
        self.refresh_vs_frame();
    }

    pub(crate) fn configure_vs_peer(&mut self, main: &Bus) {
        let apu = &mut self.bus.apu;
        if apu.sample_rate() != main.apu.sample_rate() {
            apu.set_sample_rate(main.apu.sample_rate());
        }
        apu.stereo = main.apu.stereo;
        apu.stereo_delay_ms = main.apu.stereo_delay_ms;
        apu.swap_duty_cycles = main.apu.swap_duty_cycles;
        apu.reverse_dmc_bits = main.apu.reverse_dmc_bits;
        apu.reduce_dmc_popping = main.apu.reduce_dmc_popping;
        apu.silence_triangle_high_freq = main.apu.silence_triangle_high_freq;
        apu.expansion_gain = main.apu.expansion_gain;
        self.bus.cart.data.multiplex_n163 = main.cart.data.multiplex_n163;
        apu.enable_pulse1 = main.apu.enable_pulse1;
        apu.enable_pulse2 = main.apu.enable_pulse2;
        apu.enable_triangle = main.apu.enable_triangle;
        apu.enable_noise = main.apu.enable_noise;
        apu.enable_dmc = main.apu.enable_dmc;
        apu.channel_volumes = main.apu.channel_volumes;
        apu.channel_enabled = main.apu.channel_enabled;
        apu.channel_pans = main.apu.channel_pans;
        self.bus.ppu.hide_background = main.ppu.hide_background;
        self.bus.ppu.hide_sprites = main.ppu.hide_sprites;
        self.bus.ppu.unlimited_sprites = main.ppu.unlimited_sprites;
        self.bus.ppu.adaptive_sprite_limit = main.ppu.adaptive_sprite_limit;
        self.bus.ppu.overclock_before_nmi = main.ppu.overclock_before_nmi;
        self.bus.ppu.overclock_extra_lines = main.ppu.overclock_extra_lines;
        self.bus.ppu.set_palette(main.ppu.palette);
        self.bus.ppu.set_color_settings(main.ppu.color_settings());
    }

    /// Output the two CRTs side by side. The protection CPU has no display.
    pub(crate) fn refresh_vs_frame(&mut self) {
        let Some(peer) = &self.vs_peer else { return };
        if self.bus.cart.data.vs_hardware_type != 5 {
            return;
        }
        self.vs_frame.resize(2 * FB_WIDTH * FB_HEIGHT, 0);
        for ((row, l), r) in self
            .vs_frame
            .chunks_exact_mut(2 * FB_WIDTH)
            .zip(self.bus.ppu.framebuffer.chunks_exact(FB_WIDTH))
            .zip(peer.bus.ppu.framebuffer.chunks_exact(FB_WIDTH))
        {
            row[..FB_WIDTH].copy_from_slice(l);
            row[FB_WIDTH..].copy_from_slice(r);
        }
    }

    pub(crate) fn reset_vs_peer(&mut self) {
        if let Some(peer) = &mut self.vs_peer {
            peer.bus.vs.polls.clear();
            peer.bus.apu.soft_reset();
            peer.bus.ppu.soft_reset();
            peer.bus.cart.reset();
            peer.cpu.reset(&mut peer.bus);
        }
    }

    /// Catch up at instruction boundaries, including cycles spent on DMA.
    /// Keep the one physical RAM allocation on the main cartridge between
    /// steps, so battery files and snapshots never contain a stale copy.
    pub(crate) fn advance_vs(&mut self, main: &mut Bus, target: i64) {
        self.bus.vs.irq = main.vs.request;
        if self.cpu.cycle < target {
            let (p3, p4) = cabinet_buttons(
                &main.cart.data,
                main.input.controller3.live_state(),
                main.input.controller4.live_state(),
            );
            self.bus.input.controller1.set_buttons(p3);
            self.bus.input.controller2.set_buttons(p4);
            self.bus.input.vs_coin2 = main.input.vs_coin2;
            self.bus.input.vs_service = main.input.vs_service;
            if main.vs.request {
                std::mem::swap(&mut self.bus.cart.data.wram, &mut main.cart.data.wram);
            }
            let frame = self.bus.ppu.frame_count;
            while self.cpu.cycle < target {
                self.cpu.step(&mut self.bus);
            }
            if main.vs.request {
                std::mem::swap(&mut self.bus.cart.data.wram, &mut main.cart.data.wram);
            }
            if frame != self.bus.ppu.frame_count && main.cart.data.vs_hardware_type == 6 {
                self.bus.apu.discard_buffered_samples();
            }
        }
        main.vs.irq = self.bus.vs.request;
    }

    pub(crate) fn save_vs_peer(&self, w: &mut StateWriter, include_polls: bool) {
        if let Some(peer) = &self.vs_peer {
            w.write_bytes(b"VSDS");
            w.write_bool(self.bus.vs.request);
            w.write_bool(peer.bus.vs.request);
            peer.save_state(w);
            peer.bus.cart.save_state(w);
            peer.bus.ppu.save_bus_decay(w);
            peer.bus.ppu.save_overclock_latch(w);
            // The other PPU may still be drawing a scanline. Odd-frame
            // skips on one CRT let the two beams drift relative to each other.
            for &pixel in peer.bus.ppu.framebuffer.iter() {
                w.write_u32(pixel);
            }
            let polls = &peer.bus.vs.polls;
            if include_polls && !polls.is_empty() {
                w.write_bytes(b"VSPL");
                w.write_u16(polls.len() as u16);
                for &cycle in polls {
                    w.write_u16((cycle - self.cpu.cycle) as u16);
                }
            }
        }
    }

    pub(crate) fn load_vs_peer(&mut self, r: &mut StateReader<'_>, version: i32) -> EmuResult<()> {
        let Some(peer) = &mut self.vs_peer else {
            return Ok(());
        };
        if !r.consume_prefix(b"VSDS") {
            // Older snapshots only stored the primary CPU.
            self.start_vs_peer();
            return Ok(());
        }
        self.bus.vs.request = r.read_bool()?;
        peer.bus.vs.request = r.read_bool()?;
        peer.bus.vs.irq = self.bus.vs.request;
        self.bus.vs.irq = peer.bus.vs.request;
        peer.load_state(r, version)?;
        if peer.cpu.cycle.abs_diff(self.cpu.cycle) > 2048 {
            peer.cpu.cycle = self.cpu.cycle;
            return Err(crate::EmuError::corrupt_state("VS CPU clocks out of sync."));
        }
        if self.bus.machine == Machine::Pal {
            peer.cpu.set_dot_accum(peer.cpu.cycle.rem_euclid(5) as i32);
        }
        peer.bus.cart.load_state(r, version)?;
        peer.bus.ppu.load_bus_decay(r)?;
        peer.bus.ppu.load_overclock_latch(r)?;
        for pixel in peer.bus.ppu.framebuffer.iter_mut() {
            *pixel = r.read_u32()?;
        }
        let polls = &mut peer.bus.vs.polls;
        polls.clear();
        if r.consume_prefix(b"VSPL") {
            let mut last = self.cpu.cycle;
            for _ in 0..r.read_u16()? {
                let cycle = self.cpu.cycle.checked_add(i64::from(r.read_u16()?));
                let Some(cycle) = cycle.filter(|&c| last < c && c <= peer.cpu.cycle) else {
                    return Err(crate::EmuError::corrupt_state("Invalid VS input poll cycle."));
                };
                polls.push_back(cycle);
                last = cycle;
            }
        }
        peer.bus.ppu.has_raw_frame = false;
        peer.bus.ppu.raw_frame_building = false;
        self.refresh_vs_frame();
        Ok(())
    }
}
