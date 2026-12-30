//! Batong BT-686. The boot ROM copies its slot probe into CPU RAM before
//! touching the address strobes. Both reads and writes change the latches.

use crate::audio::AudioChannel;
use crate::error::{EmuError, EmuResult};
use crate::mappers::common::floppy::{DriveUnit, FloppyDrive};
use crate::mappers::common::lpc10::Speech;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy)]
#[repr(u8)]
enum SpeechMode {
    Nibbles,
    Header,
    Bytes,
}

pub(crate) struct Batong {
    lines: u8,
    bank: u8,
    band: u8,
    drive: FloppyDrive,
    speech: Speech,
    speech_mode: SpeechMode,
}

impl Batong {
    pub(crate) fn new(cart: &mut CartData) -> Self {
        cart.prg_ram_size = 8192 + 16 * 32768;
        cart.resize_wram_from_header(cart.prg_ram_size);
        cart.chr_ram_size = 4 * 8192;
        cart.chr.resize(cart.chr_ram_size, 0);
        Self {
            lines: 0,
            bank: 0,
            band: 0,
            drive: FloppyDrive::new(DriveUnit::A),
            speech: Speech::raw_pe(),
            speech_mode: SpeechMode::Nibbles,
        }
    }

    fn strobe(&mut self, addr: u16) {
        let line = 1 << ((addr >> 1) & 7);
        if addr & 1 != 0 {
            self.lines |= line;
        } else {
            self.lines &= !line;
            if addr == 0x410e {
                self.speech.reset();
                self.speech_mode = SpeechMode::Nibbles;
            }
        }
    }

    // The byte-wide interface starts with $FF padding and a variable-length
    // header ending at $FC. The nibble interface sends the same PE data
    // low nibble first in $Cx writes and pulses reset between words.
    fn write_speech(&mut self, value: u8) {
        match (self.speech_mode, value) {
            (SpeechMode::Nibbles, 0xff) => self.speech_mode = SpeechMode::Header,
            (SpeechMode::Header, 0xfc) => self.speech_mode = SpeechMode::Bytes,
            (SpeechMode::Bytes, _) => self.speech.write(value),
            (SpeechMode::Nibbles, 0xc0..=0xcf) => self.speech.write_nibble(value),
            (SpeechMode::Nibbles, 0) => self.speech.reset(),
            _ => {}
        }
    }

    fn chr_page(&self, addr: u16) -> i32 {
        // In text mode each group of eight tile rows has a 4 KiB font.
        // A CPU read from $2000/$2100/$2200/$2300 selects the page to
        // populate at $1000. The lower pattern table stays available.
        if self.lines & 4 != 0 && addr & 0x1000 != 0 {
            4 + i32::from(self.band)
        } else {
            i32::from(addr >> 12) + i32::from((self.lines >> 4) & 3) * 2
        }
    }

    // $6000-$7FFF stays visible when the disk workspace replaces ROM.
    fn ram_index(&self, addr: u16) -> usize {
        8192 + usize::from(self.bank & 15) * 32768 + usize::from(addr & 0x7fff)
    }
}

impl Mapper for Batong {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reset(cart);
    }

    fn reset(&mut self, _: &mut CartData) {
        self.lines = 0;
        self.bank = 0;
        self.band = 0;
        self.drive.reset();
        self.speech.reset();
        self.speech_mode = SpeechMode::Nibbles;
    }

    fn floppy(&self) -> Option<&FloppyDrive> {
        Some(&self.drive)
    }

    fn floppy_mut(&mut self) -> Option<&mut FloppyDrive> {
        Some(&mut self.drive)
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _: &mut CartData, ctx: &CpuBusCtx) {
        self.drive.tick();
        self.speech.tick(ctx.machine.cpu_rate() as u32);
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Dmc
    }

    fn expansion_audio_level(&self, _: &CartData) -> f32 {
        self.speech.level()
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4100..=0x410f => self.strobe(addr),
            0x4305 => return self.drive.read(5),
            _ => {}
        }
        self.peek_cpu_exp(cart, addr, ctx)
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4304 | 0x4305 => self.drive.peek(addr),
            0x4600 => self.speech.status() & 0x80,
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x4100..=0x410f => self.strobe(addr),
            0x4200 => self.drive.write(7, value),
            0x4201 => self.drive.write(2, value),
            0x4205 => self.drive.write(5, value),
            0x4500 => self.bank = value,
            0x4600 => self.write_speech(value),
            _ => {}
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        let chip = match self.lines & 3 {
            0 => &cart.prg,
            1 => return cart.wram.get(self.ram_index(addr)).copied().unwrap_or(0xff),
            2 if !cart.misc_rom.is_empty() => &cart.misc_rom,
            _ => return 0xff,
        };
        let offset = usize::from(self.bank) * 32768 + usize::from(addr & 0x7fff);
        chip[offset % chip.len()]
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if self.lines & 3 == 1 {
            if let Some(byte) = cart.wram.get_mut(self.ram_index(addr)) {
                *byte = value;
            }
        }
    }

    // Reading $4105 switches the editor to two vertically stacked screens.
    // The system menu uses the opposite layout selected by $4104.
    fn ciram_index(&self, _: &CartData, addr: u16) -> Option<usize> {
        let mode = if self.lines & 4 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        Some(mode.ciram_index(addr))
    }

    fn begin_nt_read(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        if addr & 0x3ff < 0x3c0 {
            self.band = (addr >> 8) as u8 & 3;
        }
        self.ciram_index(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(self.chr_page(addr), 4096, usize::from(addr & 0xfff))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        cart.write_chr_bank(self.chr_page(addr), 4096, usize::from(addr & 0xfff), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.lines);
        w.write_u8(self.bank);
        w.write_u8(self.band);
        self.drive.save(w);
        w.write_u8(self.speech_mode as u8);
        self.speech.save(w);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        self.lines = r.read_u8()?;
        self.bank = r.read_u8()?;
        self.band = r.read_u8()? & 3;
        self.drive.load(r)?;
        self.speech_mode = match r.read_u8()? {
            0 => SpeechMode::Nibbles,
            1 => SpeechMode::Header,
            2 => SpeechMode::Bytes,
            _ => return Err(EmuError::corrupt_state("Invalid BT-686 speech mode.")),
        };
        self.speech.load(r)
    }
}
