//! Mapper 594 — Rinco FSG2 MMC3 with a 1 KiB FIFO and MSM6585 ADPCM.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{LowMap, Nes2Mmc3Core, MMC3_TYPE_AX5202P};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper594 {
    exp: [u8; 4],
    fifo: Vec<u8>,
    fifo_front: i32,
    fifo_back: i32,
    adpcm_rate: u8,
    phase: u32,
    pending: Option<u8>,
    signal: i16,
    step: u8,
    core: Nes2Mmc3Core,
    kick_master: bool,
}

impl Mapper594 {
    pub fn new(cart: &mut CartData) -> Mapper594 {
        let mut board = Mapper594 {
            exp: [0; 4],
            fifo: vec![0; 1024],
            fifo_front: 0,
            fifo_back: 0,
            adpcm_rate: 0,
            phase: 0,
            pending: None,
            signal: -2,
            step: 0,
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    fn chr_bank(&self, slot: u8) -> i32 {
        self.core.chr_bank(slot) | ((i32::from(slot) << 6) & 0x100)
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.update_kick_master(cart);
    }

    fn sync_chr(&mut self, and: i32, or: i32) {
        for slot in 0..8u8 {
            let bank = (self.chr_bank(slot) & and) | or;
            self.core.set_chr1(u16::from(slot) << 10, bank);
        }
    }

    fn update_kick_master(&mut self, cart: &CartData) {
        self.kick_master = self.core.read_prg(cart, 0xF885) == 0xA2
            && self.core.read_prg(cart, 0xF886) == 0x08
            && self.core.read_prg(cart, 0xF887) == 0xCA
            && self.core.read_prg(cart, 0xF888) == 0xD0
            && self.core.read_prg(cart, 0xF894) == 0x20
            && self.core.read_prg(cart, 0xF895) == 0xA7
            && self.core.read_prg(cart, 0xF896) == 0xFA
            && self.core.read_prg(cart, 0xF897) == 0xAD;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg2 = self.exp[2];
        let chr_and = if reg2 & 0xC0 != 0 { 0xFF } else { 0x1FF };
        let prg_or =
            (if reg2 & 0x40 != 0 { 0xC0 } else { 0 }) | (if reg2 & 0x80 != 0 { 0x100 } else { 0 });
        let chr_or =
            (if reg2 & 0x40 != 0 { 0x200 } else { 0 }) | (if reg2 & 0x80 != 0 { 0x300 } else { 0 });
        self.core.set_prg8(0x6000, i32::from(self.exp[0]) | prg_or);
        self.sync_prg(cart, 0x3F, prg_or & !0x3F);
        self.sync_chr(chr_and, chr_or & !chr_and);
        self.core.sync_mirror(cart);
    }

    fn fifo_size(&self) -> i32 {
        let capacity = self.fifo.len() as i32;
        if capacity == 0 {
            return 0;
        }
        let front = self.fifo_front % capacity;
        let back = self.fifo_back % capacity;
        (back - front + capacity) % capacity
    }

    fn fifo_half_full(&self) -> bool {
        let capacity = self.fifo.len() as i32;
        capacity != 0 && self.fifo_size() >= capacity / 2
    }

    fn fifo_add(&mut self, value: u8) {
        let capacity = self.fifo.len() as i32;
        if capacity == 0 {
            return;
        }
        let mut back = self.fifo_back % capacity;
        if self.fifo_size() < capacity {
            if let Some(cell) = self.fifo.get_mut(back as usize) {
                *cell = value;
            }
            back += 1;
        }
        self.fifo_back = back;
    }

    fn fifo_reset(&mut self) {
        self.fifo_front = 0;
        self.fifo_back = 0;
    }

    fn adpcm_status(&self) -> u8 {
        if self.fifo_half_full() {
            0x00
        } else {
            0x40
        }
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if (0x5000..0x6000).contains(&addr) {
            self.adpcm_status()
        } else {
            open_bus
        }
    }

    fn write_exp(&mut self, addr: u16, value: u8) {
        if !(0x5000..0x6000).contains(&addr) {
            return;
        }
        if addr & 1 != 0 {
            self.adpcm_rate = value >> 6;
            self.fifo_reset();
        } else {
            self.fifo_add(value);
        }
    }

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        if !self.core.asic_wram_readable() {
            return (addr >> 8) as u8;
        }
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            LowMap::Wram(_) | LowMap::Nothing => 0,
        }
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x9000..0xA000).contains(&addr) || (0xB000..0xC000).contains(&addr) {
            let index = usize::from(((addr >> 12) & 2) | (addr & 1));
            self.exp[index] = value;
            self.sync(cart);
        } else if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper594 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp = [0; 4];
        self.fifo_reset();
        self.adpcm_rate = 0;
        self.phase = 0;
        self.pending = None;
        self.signal = -2;
        self.step = 0;
        self.core.reset_regs();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            self.read_exp(addr, ctx.open_bus)
        } else if addr < 0x8000 {
            self.read_low(cart, addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(addr, value);
        } else if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            if self.kick_master && ctx.scanline == 238 {
                self.core.clock_irq_counter();
            }
            self.core.clock_irq_counter();
        }
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn audio_clock(&mut self, machine: crate::machine::Machine) {
        self.phase += 4000 << self.adpcm_rate;
        let hz = machine.cpu_rate() as u32;
        if self.phase < hz {
            return;
        }
        self.phase -= hz;
        let nibble = if let Some(low) = self.pending.take() {
            low
        } else {
            let byte = if self.fifo_size() == 0 {
                0
            } else {
                let front = self.fifo_front.rem_euclid(self.fifo.len() as i32);
                self.fifo_front = front + 1;
                self.fifo[front as usize]
            };
            self.pending = Some(byte & 15);
            byte >> 4
        };
        // The 12-bit decoder truncates each binary weight independently.
        const STEPS: [i16; 49] = [
            16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
            118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544,
            598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552,
        ];
        let unit = STEPS[self.step as usize];
        let mut diff = unit >> 3;
        for bit in 0..3 {
            if nibble & (1 << bit) != 0 {
                diff += unit >> (2 - bit);
            }
        }
        self.signal = (self.signal + if nibble & 8 == 0 { diff } else { -diff }).clamp(-2048, 2047);
        let delta = [-1, -1, -1, -1, 2, 4, 6, 8][(nibble & 7) as usize];
        self.step = self.step.saturating_add_signed(delta).min(48);
    }

    fn expansion_audio_channel(&self) -> crate::audio::AudioChannel {
        crate::audio::AudioChannel::TaikeeAdpcm
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        f32::from(self.signal) / 8192.0
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bytes(&self.exp);
        w.write_sized_bytes(&self.fifo);
        w.write_i32(self.fifo_front);
        w.write_i32(self.fifo_back);
        w.write_u8(self.adpcm_rate);
        w.write_bool(self.kick_master);
        w.write_bytes(b"MSM6");
        w.write_u32(self.phase);
        w.write_u8(self.pending.unwrap_or(0xff));
        w.write_i16(self.signal);
        w.write_u8(self.step);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        r.read_into(&mut self.exp)?;
        self.fifo = r.read_sized_bytes()?.to_vec();
        self.fifo_front = r.read_i32()?;
        self.fifo_back = r.read_i32()?;
        self.adpcm_rate = r.read_u8()? & 3;
        self.kick_master = r.read_bool()?;
        if r.consume_prefix(b"MSM6") {
            self.phase = r.read_u32()? % 1800000;
            let pending = r.read_u8()?;
            self.pending = (pending < 16).then_some(pending);
            self.signal = r.read_i16()?.clamp(-2048, 2047);
            self.step = r.read_u8()?.min(48);
        } else {
            self.phase = 0;
            self.pending = None;
            self.signal = -2;
            self.step = 0;
        }
        Ok(())
    }
}
