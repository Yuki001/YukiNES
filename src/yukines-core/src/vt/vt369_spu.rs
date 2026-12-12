//! VT369 sound CPU, on-chip audio registers and firmware protocols.

use super::{vt369_adpcm, vt369_rom_byte, Vt369SoundMode};
use crate::cpu::{Cpu6502, InstructionBus};
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

pub(crate) use super::VT369_BIOS_SIZE as BIOS_SIZE;
const RAM_MASK: usize = 0x1FFF;

#[derive(Default)]
struct Dsp {
    bank: u8,
    period: u16,
    timer: u16,
    control: u8,
    irq: bool,
    irq_sample: bool,
    summer_addr: u16,
    multiplier_addr: u16,
    sum: i16,
    product: i16,
    dac: i16,
}

struct SoundBus<'a> {
    dsp: &'a mut Dsp,
    ram: &'a mut [u8; 8192],
    bios: Option<&'a [u8; BIOS_SIZE]>,
    prg: &'a [u8],
    base: usize,
}

impl SoundBus<'_> {
    fn external(&self, addr: u16) -> u8 {
        vt369_rom_byte(
            self.prg,
            self.base + (usize::from(self.dsp.bank) << 16) + usize::from(addr),
        )
    }

    fn cycle(&mut self, cpu: &mut Cpu6502) {
        cpu.cycle += 1;
        if self.dsp.control & 1 != 0 {
            self.dsp.timer = self.dsp.timer.wrapping_sub(1);
            if self.dsp.timer == self.dsp.period && self.dsp.control & 2 != 0 {
                self.dsp.timer = 0;
                self.dsp.irq = true;
            }
        }
        self.dsp.irq_sample = self.dsp.irq && !cpu.i;
    }
}

impl InstructionBus for SoundBus<'_> {
    fn read_cycle(&mut self, cpu: &mut Cpu6502, addr: u16) -> u8 {
        self.cycle(cpu);
        self.peek(addr)
    }

    fn write_cycle(&mut self, cpu: &mut Cpu6502, addr: u16, value: u8) {
        self.cycle(cpu);
        let dsp = &mut self.dsp;
        match addr {
            0..=0x1FFF => self.ram[usize::from(addr)] = value,
            0x2100 => dsp.period = (dsp.period & 0xFF00) | u16::from(value),
            0x2101 => dsp.period = (dsp.period & 0x00FF) | (u16::from(value) << 8),
            0x2102 => dsp.control = value,
            0x2103 => dsp.irq = false,
            0x2205 => dsp.summer_addr = (dsp.summer_addr & 0x00FF) | (u16::from(value) << 8),
            0x2206 => {
                dsp.summer_addr = (dsp.summer_addr & 0xFF00) | u16::from(value);
                let start = usize::from(dsp.summer_addr);
                dsp.sum = (0..4).fold(0i16, |sum, i| {
                    let word = i16::from_le_bytes([
                        self.ram[(start + i * 2) & RAM_MASK],
                        self.ram[(start + i * 2 + 1) & RAM_MASK],
                    ]);
                    sum.wrapping_add(word)
                });
            }
            0x2400 => {
                dsp.multiplier_addr = (dsp.multiplier_addr & 0x00FF) | (u16::from(value) << 8)
            }
            0x2401 => {
                dsp.multiplier_addr = (dsp.multiplier_addr & 0xFF00) | u16::from(value);
                dsp.product = decode_packet(self.ram, usize::from(dsp.multiplier_addr));
            }
            0x2800 => dsp.dac = (dsp.dac & 0x00FF) | (i16::from(value) << 8),
            0x2801 => dsp.dac = (dsp.dac & !0xFF) | i16::from(value),
            _ => {}
        }
    }

    fn take_nmi(&mut self) -> bool {
        false
    }

    fn peek(&self, addr: u16) -> u8 {
        match addr {
            0..=0x1FFF => self.ram[usize::from(addr)],
            0x2210..=0x2211 => self.dsp.sum.to_be_bytes()[usize::from(addr & 1)],
            0x2402..=0x2403 => self.dsp.product.to_be_bytes()[usize::from(addr & 1)],
            0x2404 => 0,
            0x4000..=0x4FFF => self.bios.map_or(0xFF, |rom| rom[usize::from(addr & 0xFFF)]),
            _ => 0xFF,
        }
    }
}

fn decode_packet(ram: &mut [u8; 8192], start: usize) -> i16 {
    let mut packet = std::array::from_fn(|i| ram[(start + i) & RAM_MASK]);
    let sample = vt369_adpcm::packet(&mut packet);
    for (i, byte) in packet.into_iter().enumerate().skip(3) {
        ram[(start + i) & RAM_MASK] = byte;
    }
    sample
}

#[derive(Default)]
struct Hle {
    phase: u32,
    period3: u16,
    packets: [u64; 3],
    remaining: [u8; 3],
}

impl Hle {
    fn clock(&mut self, ram: &mut [u8; 8192], prg: &[u8], base: usize, cycles: u8, dac: &mut i16) {
        let vector = u16::from_le_bytes([ram[0x1FF8], ram[0x1FF9]]);
        if vector == 0x0293 {
            ram[0x1FF5] = 1;
            let channel = usize::from(ram[0x1FA3]);
            match ram[0x1FA2] {
                1 if channel < 3 => {
                    ram[0x1CB0 + channel] = 0xFF;
                    ram[0x1CB7 + channel * 2] = 0;
                    ram[0x1980 + channel * 2..][..2].fill(0);
                    self.remaining[channel] = 0;
                }
                2 => self.period3 = u16::from_le_bytes([ram[0x1FA0], ram[0x1FA1]]).wrapping_mul(3),
                3 if channel < 3 => ram[0x1CB0 + channel] = 0,
                _ => {}
            }
            if matches!(ram[0x1FA2], 1..=3) {
                ram[0x1FA2] = 0;
            }
            let ticks = self.ticks(self.period3, cycles);
            for _ in 0..ticks {
                *dac = self.mix3(ram);
            }
        } else if let Some(protocol) = FourChannel::for_vector(vector) {
            ram[0x1FF5] = 1;
            let period = u16::from_le_bytes([ram[protocol.period], ram[protocol.period + 4]]);
            let ticks = self.ticks(period, cycles);
            for _ in 0..ticks {
                *dac = protocol.mix(ram, prg, base);
            }
        }
    }

    fn ticks(&mut self, period: u16, cycles: u8) -> u32 {
        if period == 0 {
            self.phase = 0;
            return 0;
        }
        let period = 0x1_0000 - u32::from(period);
        self.phase += u32::from(cycles);
        let ticks = self.phase / period;
        self.phase %= period;
        ticks
    }

    fn mix3(&mut self, ram: &mut [u8; 8192]) -> i16 {
        let mut level = 0i32;
        for channel in 0..3 {
            if ram[0x1CB0 + channel] == 0 {
                continue;
            }
            if self.remaining[channel] == 0 {
                let cursor = &mut ram[0x1CB7 + channel * 2];
                let offset = usize::from(*cursor & 0x78);
                *cursor = ((offset + 8) & 0x7F) as u8;
                let start = 0x1800 + channel * 0x80 + offset;
                let packet = u64::from_le_bytes(ram[start..][..8].try_into().unwrap());
                self.packets[channel] = if packet >> 63 == 0 { packet } else { 0 };
                self.remaining[channel] = 21;
            }
            let predictor = 0x1980 + channel * 2;
            let mut voice = super::vt1682::Adpcm::from_state(ram[predictor], ram[predictor + 1]);
            voice.decode(self.packets[channel] as u8);
            (ram[predictor], ram[predictor + 1]) = voice.state();
            level += i32::from(ram[predictor] as i8) << 7;
            self.packets[channel] >>= 3;
            self.remaining[channel] -= 1;
        }
        level.clamp(-32768, 32767) as i16
    }
}

struct FourChannel {
    masks: usize,
    period: usize,
    loop_flags: Option<(usize, usize)>,
    streaming: bool,
}

impl FourChannel {
    fn for_vector(vector: u16) -> Option<Self> {
        let (masks, period, loop_flags) = match vector {
            0x0203 | 0x02A0 | 0x0250 => (0x184C, 0x183B, Some((0x18FC, 1))),
            0x02E0 => (0x184C, 0x183B, Some((0x1873, 4))),
            0x1C4C | 0x40AE => (0x18A4, 0x186B, None),
            _ => return None,
        };
        Some(Self {
            masks,
            period,
            loop_flags,
            streaming: vector == 0x0250,
        })
    }

    fn mix(&self, ram: &mut [u8; 8192], prg: &[u8], base: usize) -> i16 {
        ram[0x18F6] = ram[0x18F6].wrapping_add(1);
        ram[self.masks + 1] &= !ram[self.masks + 2];
        let mut level = 0i32;
        for ch in 0..4 {
            let bit = 1 << ch;
            let cursor = 0x1830 + ch * 4;
            let source = 0x1860 + ch * 4;
            let packet = 0x1800 + ch * 8;
            let stream_cursor = 0x1D21 + ch * 2;
            if ram[self.masks] & bit != 0 {
                ram.copy_within(source..source + 3, cursor);
            }
            if ram[self.masks + 1] & bit == 0 {
                continue;
            }
            let mut address = if self.streaming {
                usize::from(ram[stream_cursor])
            } else {
                u32::from_le_bytes([ram[cursor], ram[cursor + 1], ram[cursor + 2], 0]) as usize
            };
            let position = ram[packet + 5];
            let next_byte = |ram: &[u8; 8192], address: &mut usize| {
                let value = if self.streaming {
                    ram[0x1900 + ch * 0x100 + (*address & 0xFF)]
                } else {
                    vt369_rom_byte(prg, base + *address)
                };
                *address += 1;
                value
            };
            if position >= 48 {
                ram[packet] = next_byte(ram, &mut address);
                if ram[packet] == 0xFF {
                    if self
                        .loop_flags
                        .is_some_and(|(start, stride)| ram[start + ch * stride] != 0)
                    {
                        ram.copy_within(source..source + 3, cursor);
                        ram[packet + 3..packet + 5].fill(0);
                        ram[packet + 5] = 48;
                    } else {
                        ram[self.masks + 1] &= !bit;
                    }
                    continue;
                }
            }
            if position & 1 == 0 || position >= 48 {
                ram[packet + 1] = next_byte(ram, &mut address);
            }
            if self.streaming {
                ram[stream_cursor] = address as u8;
            } else {
                ram[cursor..][..3].copy_from_slice(&(address as u32).to_le_bytes()[..3]);
            }
            level += i32::from(decode_packet(ram, packet));
        }
        ram[self.masks + 1] |= ram[self.masks];
        level.clamp(-32768, 32767) as i16
    }
}

pub(crate) struct Vt369Spu {
    cpu: Cpu6502,
    pub ram: [u8; 8192],
    dsp: Dsp,
    hle: Hle,
    cycle_credit: i16,
    pub mode: Vt369SoundMode,
}

impl Default for Vt369Spu {
    fn default() -> Self {
        Self {
            cpu: Cpu6502::new(),
            ram: [0; 8192],
            dsp: Dsp::default(),
            hle: Hle::default(),
            cycle_credit: 0,
            mode: Vt369SoundMode::Lle,
        }
    }
}

impl Vt369Spu {
    pub fn start(&mut self) {
        self.cpu.s = self.cpu.s.wrapping_sub(3);
        self.cpu.pc = u16::from_le_bytes([self.ram[0x1FFC], self.ram[0x1FFD]]);
        self.cpu.i = true;
        self.dsp.bank = 0;
        self.dsp.irq = false;
        self.dsp.irq_sample = false;
        self.dsp.timer = 0;
        self.dsp.period = 0;
        self.dsp.control = 0;
        self.cycle_credit = 0;
        self.hle = Hle::default();
    }

    pub fn clock(&mut self, prg: &[u8], bios: Option<&[u8; BIOS_SIZE]>, base: usize, cycles: u8) {
        if self.mode == Vt369SoundMode::Hle {
            self.hle
                .clock(&mut self.ram, prg, base, cycles, &mut self.dsp.dac);
            return;
        }
        let cpu = &mut self.cpu;
        let mut bus = SoundBus {
            dsp: &mut self.dsp,
            ram: &mut self.ram,
            bios,
            prg,
            base,
        };
        self.cycle_credit += i16::from(cycles);
        while self.cycle_credit > 0 {
            let before = cpu.cycle;
            if bus.dsp.irq_sample {
                cpu.interrupt(&mut bus, 0x1FF8, false);
            } else {
                let op = cpu.fetch(&mut bus);
                Self::execute(cpu, &mut bus, op);
            }
            self.cycle_credit -= (cpu.cycle - before) as i16;
        }
    }

    fn execute(cpu: &mut Cpu6502, bus: &mut SoundBus<'_>, op: u8) {
        match op {
            0x62 => {
                let addr = cpu.addr_abs(bus);
                let value = bus.read_cycle(cpu, addr);
                let sum = u16::from(cpu.x) + u16::from(value) + u16::from(cpu.c);
                cpu.v = (!(cpu.x ^ value) & (cpu.x ^ sum as u8) & 0x80) != 0;
                cpu.c = sum > 255;
                cpu.x = sum as u8;
                cpu.set_nz(cpu.x);
            }
            0xA7 | 0xBF => {
                let (base, index) = if op == 0xA7 {
                    (cpu.addr_indy(bus).wrapping_sub(u16::from(cpu.y)), cpu.y)
                } else {
                    (cpu.addr_abs(bus), cpu.x)
                };
                let addr = base.wrapping_add(u16::from(index));
                if base & 0xFF00 != addr & 0xFF00 {
                    bus.read_cycle(cpu, (base & 0xFF00) | (addr & 0xFF));
                }
                // This external data read uses the independent ROM bus,
                // without an additional sound CPU memory cycle.
                cpu.a = bus.external(addr);
                cpu.set_nz(cpu.a);
            }
            0xC2 | 0xD2 => {
                cpu.op_imp(bus);
                cpu.push(bus, if op == 0xC2 { cpu.x } else { cpu.y });
            }
            0x3C | 0x34 => {
                cpu.op_imp(bus);
                bus.read_cycle(cpu, 0x100 | u16::from(cpu.s));
                let value = cpu.pull(bus);
                if op == 0x3C {
                    cpu.x = value;
                } else {
                    cpu.y = value;
                }
            }
            0x5A | 0x7A => {
                cpu.op_imp(bus);
                if op == 0x5A {
                    bus.dsp.bank = cpu.a;
                } else {
                    cpu.a = bus.dsp.bank;
                }
            }
            _ => cpu.execute(bus, op),
        }
    }

    pub fn dac(&self) -> f64 {
        f64::from(self.dsp.dac) / 32767.0
    }

    pub fn save(&self, w: &mut StateWriter) {
        self.cpu.save_state(w, false);
        w.write_bytes(&self.ram);
        w.write_u8(self.dsp.bank);
        w.write_u16(self.dsp.period);
        w.write_u16(self.dsp.timer);
        w.write_u8(self.dsp.control);
        w.write_bool(self.dsp.irq);
        w.write_bool(self.dsp.irq_sample);
        w.write_u16(self.dsp.summer_addr);
        w.write_u16(self.dsp.multiplier_addr);
        w.write_i16(self.dsp.sum);
        w.write_i16(self.dsp.product);
        w.write_i16(self.dsp.dac);
        w.write_i16(self.cycle_credit);
        w.write_u8(self.mode as u8);
        w.write_u32(self.hle.phase);
        w.write_u16(self.hle.period3);
        for packet in self.hle.packets {
            w.write_bytes(&packet.to_le_bytes());
        }
        w.write_bytes(&self.hle.remaining);
    }

    pub fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.cpu.load_state(r)?;
        r.read_into(&mut self.ram)?;
        self.dsp.bank = r.read_u8()?;
        self.dsp.period = r.read_u16()?;
        self.dsp.timer = r.read_u16()?;
        self.dsp.control = r.read_u8()?;
        self.dsp.irq = r.read_bool()?;
        self.dsp.irq_sample = r.read_bool()?;
        self.dsp.summer_addr = r.read_u16()?;
        self.dsp.multiplier_addr = r.read_u16()?;
        self.dsp.sum = r.read_i16()?;
        self.dsp.product = r.read_i16()?;
        self.dsp.dac = r.read_i16()?;
        self.cycle_credit = r.read_i16()?;
        self.mode = match r.read_u8()? {
            0 => Vt369SoundMode::Lle,
            1 => Vt369SoundMode::Hle,
            _ => return Err(EmuError::corrupt_state("Invalid VT369 sound mode.")),
        };
        self.hle.phase = r.read_u32()?;
        self.hle.period3 = r.read_u16()?;
        for packet in &mut self.hle.packets {
            *packet = u64::from_le_bytes(r.read_bytes(8)?.try_into().unwrap());
        }
        r.read_into(&mut self.hle.remaining)?;
        if self.hle.phase > 0xFFFF || !(-8..=0).contains(&self.cycle_credit) {
            return Err(EmuError::corrupt_state("Invalid VT369 sound clock phase."));
        }
        Ok(())
    }
}
