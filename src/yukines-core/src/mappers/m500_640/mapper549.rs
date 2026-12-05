//! Mapper 549 — Kaiser KS-7016B multicart (`asic_latch.c`, FDS sound).
//!
//! Split out of `mappers/nes2_latch_w1ba.rs`; the `$6000` 8 KiB PRG window, the
//! fixed 32 KiB block at `$8000`, the FDS wavetable/envelope registers, the FDS
//! audio clocking and the save-state round-trip are unchanged.

use crate::audio::fds::FdsAudio;
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::machine::Machine;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write, PrgMap};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 549.
pub struct Mapper549 {
    /// `latch.addr` / `Latch_address` (the only latched value).
    addr: u16,
    prg: PrgMap,
    /// FDS wavetable/envelope registers.
    fds: FdsAudio,
}

impl Mapper549 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper549 {
        let mut board = Mapper549 {
            addr: 0,
            prg: PrgMap::EMPTY,
            fds: FdsAudio::new(),
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.prg.set8(
            cart,
            0x6000,
            i32::from(self.addr >> 2) | i32::from(self.addr >> 3 & 0x04),
        );
        self.prg.set32(cart, 2);
    }

    fn mapped_read(&self, cart: &CartData, addr: u16) -> u8 {
        self.prg.read(cart, addr).unwrap_or(0)
    }
}

impl Mapper for Mapper549 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.addr = 0;
        self.fds = FdsAudio::new();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.fds = FdsAudio::new();
        self.addr = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, _value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        self.addr = addr;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.mapped_read(cart, addr)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4040..=0x407F).contains(&addr) || addr == 0x4090 || addr == 0x4092 {
            return self.fds.read(addr, ctx.open_bus);
        }
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0x4040..=0x408A).contains(&addr) {
            return;
        }
        self.fds.write(addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
    }

    fn audio_clock(&mut self, _machine: Machine) {
        self.fds.clock();
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.fds.output()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Fds
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u16(self.addr);
        self.fds.save_state(w);
        self.prg.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.addr = r.read_u16()?;
        self.fds = FdsAudio::new();
        self.fds.load_state(r)?;
        self.prg.load(r)?;
        self.sync(cart);
        Ok(())
    }
}
