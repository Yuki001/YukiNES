//! UM6578 cartridge banking, parallel input, PCM and interval timer.
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

use crate::mappers::common::lpc10::Speech;
pub use crate::mappers::common::floppy::{FloppyDrive, MAX_IMAGE};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wiring {
    #[default]
    Standard,
    Abl,
    Jungletac,
    Sb2000,
}

impl Wiring {
    pub(crate) fn for_cart(cart: &CartData) -> Self {
        match (cart.mapper_number, cart.submapper) {
            (600, _) => Self::Abl,
            (601, _) | (405, 1) => Self::Jungletac,
            (602, _) => Self::Sb2000,
            (405, 0) if cart.prg.len() > 0x100000 => Self::Abl,
            _ => Self::Standard,
        }
    }
}

#[derive(Default)]
struct StudentComputer {
    drive: FloppyDrive,
    voice: Speech,
}

// The upper half of the SB-2000's physical address space is writable DRAM.
// Keep it separate from the parallel 8 KiB CPU window and immutable BIOS.
pub(crate) fn physical(cart: &CartData, addr: usize) -> u8 {
    if cart.mapper_number == 602 && addr & 0x80000 != 0 {
        cart.wram[0x2000 + (addr & 0x7ffff)]
    } else {
        cart.prg[addr % cart.prg.len()]
    }
}

pub struct Um6578Board {
    wiring: Wiring,
    student: Option<Box<StudentComputer>>,
    eeprom: Option<crate::mappers::common::eeprom::Eeprom24C02>,
    has_wram: bool,
    banks: [u8; 8],
    out: u8,
    port: u8,
    pcm: u8,
    dac: u8,
    mask: u8,
    status: u8,
    control: u8,
    latch: u8,
    counter: u8,
    divider: u8,
}

impl Default for Um6578Board {
    fn default() -> Self {
        Self {
            wiring: Wiring::Standard,
            student: None,
            eeprom: None,
            has_wram: false,
            banks: [0, 1, 2, 3, 4, 5, 6, 7],
            out: 0,
            port: 0x80,
            pcm: 0,
            dac: 0,
            mask: 0xff,
            status: 0,
            control: 0,
            latch: 0,
            counter: 0,
            divider: 0,
        }
    }
}

impl Um6578Board {
    pub fn new(cart: &CartData) -> Self {
        Self {
            wiring: Wiring::for_cart(cart),
            student: (cart.mapper_number == 602).then(Box::default),
            has_wram: cart.mapper_number == 602
                || !cart.nes2
                || cart.prg_ram_size != 0
                || cart.prg_ram_save_size >= 8192,
            eeprom: (cart.mapper_number == 405 && cart.prg_ram_save_size == 256)
                .then(crate::mappers::common::eeprom::Eeprom24C02::new),
            ..Self::default()
        }
    }

    fn pending(&self) -> u8 {
        self.status
            | if self.student.as_ref().is_some_and(|sb| sb.drive.irq()) {
                8
            } else {
                0
            }
    }

    fn bank(&self, addr: u16) -> usize {
        let outer = match self.wiring {
            Wiring::Abl => self.out >> 1 & 1,
            Wiring::Jungletac => self.port >> 7,
            _ => 0,
        };
        usize::from(self.banks[usize::from(addr >> 12 & 7)]) | (usize::from(outer) << 8)
    }

    fn clock(&mut self) {
        if self.control & 0x80 == 0 {
            return;
        }
        // Both stages count through zero. A preset of zero still produces
        // a pulse after one divided clock.
        if self.divider < (self.control & 15) {
            self.divider += 1;
            return;
        }
        self.divider = 0;
        if self.counter != 0 {
            self.counter -= 1;
            return;
        }
        self.counter = self.latch;
        // A running timer clocks the output DAC even if its IRQ is masked.
        self.dac = self.pcm;
        self.status |= !self.mask & 0x80;
        if self.control & 0x40 == 0 {
            self.control &= 0x7f;
        }
    }
}

impl Mapper for Um6578Board {
    fn power_on(&mut self, cart: &mut CartData) {
        if let Some(sb) = &mut self.student {
            cart.resize_wram_from_header(0x82000);
            cart.wram[0x2000..].fill(0);
            sb.drive.reset();
            sb.voice.reset();
        }
        let mut eeprom = self.eeprom.take();
        if let Some(chip) = &mut eeprom {
            chip.init();
        }
        *self = Self {
            eeprom,
            student: self.student.take(),
            wiring: self.wiring,
            has_wram: self.has_wram,
            ..Self::default()
        };
    }
    fn floppy(&self) -> Option<&FloppyDrive> {
        self.student.as_ref().map(|sb| &sb.drive)
    }
    fn floppy_mut(&mut self) -> Option<&mut FloppyDrive> {
        self.student.as_mut().map(|sb| &mut sb.drive)
    }
    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        self.eeprom.iter().map(|chip| chip.data.to_vec()).collect()
    }
    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let (Some(chip), Some(bytes)) =
            (&mut self.eeprom, blocks.first().filter(|b| b.len() == 256))
        {
            chip.data.copy_from_slice(bytes);
        }
    }
    fn reset(&mut self, cart: &mut CartData) {
        // A reset keeps the session's disk and DRAM.
        let mut student = self.student.take();
        self.power_on(cart);
        if let Some(sb) = &mut student {
            sb.drive.reset();
            sb.voice.reset();
        }
        self.student = student;
    }
    fn wram_enabled(&self) -> bool {
        // A serial 24C02 does not populate the parallel $6000 window.
        self.has_wram
    }
    fn has_exp_reads(&self) -> bool {
        true
    }
    fn wants_cpu_tick(&self) -> bool {
        true
    }
    fn irq_line(&self) -> bool {
        self.pending() & !self.mask != 0
    }
    fn cpu_tick(&mut self, _: &mut CartData, ctx: &CpuBusCtx) {
        if let Some(sb) = &mut self.student {
            sb.voice.tick(ctx.machine.cpu_rate() as u32);
            sb.drive.tick();
        }
        if self.control & 0x20 == 0 {
            self.clock();
        }
    }
    fn ppu_clock(&mut self, _: &mut CartData, _: u16, ctx: &PpuBusCtx) {
        if self.control & 0x20 != 0 && ctx.dot == 280 {
            self.clock();
        }
    }
    fn cpu_write_4016(&mut self, _: &mut CartData, val: u8) {
        self.out = val;
    }
    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(sb) = &mut self.student {
            if (0x4200..=0x4207).contains(&addr) {
                return sb.drive.read(addr);
            }
        }
        self.peek_cpu(cart, addr, ctx)
    }
    fn read_is_input_poll(&self, cart: &CartData, addr: u16) -> bool {
        if addr != 0x4026 || (self.port & 128 == 0 && self.eeprom.is_some()) {
            return false;
        }
        let bandai = cart.mapper_number == 405
            && (matches!(cart.input_device, 0 | 0x38)
                || (cart.input_device == 1 && cart.rom_crc32 == 0xe2fb_b532));
        (bandai && self.port == 0xff && matches!(self.out, 0xf9 | 0xfe))
            || (cart.mapper_number == 405 && cart.submapper == 2)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let pad = ctx.pad1;
        // Older ZR1313 dumps advertise standard pads despite using GPIO.
        let bandai = cart.mapper_number == 405
            && (matches!(cart.input_device, 0 | 0x38)
                || (cart.input_device == 1 && cart.rom_crc32 == 0xe2fb_b532));
        match addr {
            0x4026 if self.port & 128 == 0 && self.eeprom.is_some() => {
                self.eeprom.as_ref().unwrap().out & 1
            }
            0x4026 if bandai && self.port == 0xff && self.out == 0xf9 => !((pad & 8) >> 1),
            0x4026 if bandai && self.port == 0xff && self.out == 0xfe => {
                // D7..D2 are Up, Left, Down, Right, A, B (active low).
                !((pad & 0x10) << 3
                    | (pad & 0x60)
                    | (pad & 0x80) >> 3
                    | (pad & 1) << 3
                    | (pad & 2) << 1)
            }
            0x4026 if cart.mapper_number == 405 && cart.submapper == 2 => {
                !((pad & 0x80) | ((pad & 0x40) >> 2) | ((pad & 0x30) >> 3))
            }
            0x4026 if cart.input_device == 0x2f => self.port & !0x10,
            0x4026 => self.port,
            0x4200..=0x4207 if self.student.is_some() => {
                self.student.as_ref().unwrap().drive.peek(addr)
            }
            0x4302 if self.student.is_some() => self.student.as_ref().unwrap().voice.status(),
            0x4027 => self.pcm,
            0x4032 => self.mask,
            0x4033 => self.pending(),
            0x4034 => self.control,
            0x4035 => self.latch,
            0x4036 => self.counter,
            0x4040..=0x4047 => self.banks[usize::from(addr & 7)],
            0x8000.. if !cart.prg.is_empty() => {
                physical(cart, self.bank(addr) * 4096 + usize::from(addr & 4095))
            }
            _ => ctx.open_bus,
        }
    }
    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }
    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        let bank = self.bank(addr);
        if self.student.is_some() && bank >= 128 {
            cart.wram[0x2000 + (bank - 128) * 4096 + usize::from(addr & 4095)] = val;
        }
    }
    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, val: u8, _: &CpuBusCtx) {
        match addr {
            0x4200..=0x4207 if self.student.is_some() => {
                self.student.as_mut().unwrap().drive.write(addr, val)
            }
            0x4302 if self.student.is_some() => self.student.as_mut().unwrap().voice.write(val),
            0x4026 => {
                self.port = val;
                if val & 128 == 0 {
                    if let Some(chip) = &mut self.eeprom {
                        chip.write(val >> 1 & 1, val & 1);
                    }
                }
            }
            0x4027 => {
                self.pcm = val;
                if self.control & 0x80 == 0 {
                    self.dac = val;
                }
            }
            0x4032 => {
                self.mask = val;
                self.status &= !val;
            }
            0x4034 => {
                if (self.control ^ val) & 0xaf != 0 {
                    self.divider = 0;
                }
                self.control = val & 0xef;
                if val & 0x80 == 0 {
                    self.dac = self.pcm;
                    self.status &= !0x80;
                }
            }
            0x4035 => {
                self.latch = val;
                self.counter = val;
                self.divider = 0;
                self.status &= !0x80;
            }
            0x4040..=0x4047 => self.banks[usize::from(addr & 7)] = val,
            _ => {}
        }
    }
    fn wants_audio_clock(&self) -> bool {
        true
    }
    fn expansion_audio_channel(&self) -> crate::audio::AudioChannel {
        crate::audio::AudioChannel::Dmc
    }
    fn expansion_audio_level(&self, _: &CartData) -> f32 {
        f32::from(self.dac) / 256.0 + self.student.as_ref().map_or(0.0, |sb| sb.voice.level())
    }
    // Compatibility mode uses an ordinary 8 KiB pattern window.
    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(0, 8192, usize::from(addr))
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _: &PpuBusCtx) {
        cart.write_chr_bank(0, 8192, usize::from(addr), val);
    }
    fn save_state(&self, w: &mut StateWriter) {
        if let Some(chip) = &self.eeprom {
            chip.save(w);
        }
        w.write_bytes(&self.banks);
        w.write_bytes(&[
            self.out,
            self.port,
            self.pcm,
            self.mask,
            self.status,
            self.control,
            self.latch,
            self.counter,
            self.divider,
        ]);
        if let Some(sb) = &self.student {
            sb.drive.save(w);
            sb.voice.save(w);
        }
        if self.dac != self.pcm {
            w.write_bytes(b"UADC");
            w.write_u8(self.dac);
        }
    }
    fn load_state(
        &mut self,
        _: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> crate::error::EmuResult<()> {
        if let Some(chip) = &mut self.eeprom {
            chip.load(r)?;
        }
        r.read_into(&mut self.banks)?;
        for reg in [
            &mut self.out,
            &mut self.port,
            &mut self.pcm,
            &mut self.mask,
            &mut self.status,
            &mut self.control,
            &mut self.latch,
            &mut self.counter,
            &mut self.divider,
        ] {
            *reg = r.read_u8()?;
        }
        if let Some(sb) = &mut self.student {
            sb.drive.load(r)?;
            sb.voice.load(r)?;
        }
        self.dac = if r.consume_prefix(b"UADC") {
            r.read_u8()?
        } else {
            self.pcm
        };
        Ok(())
    }
}
