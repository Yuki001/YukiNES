//! Mapper 178 — education cartridges (Waixing FS305-ish).
//!
//! `$4800-$4FFF` writes set the
//! four mapping registers, `$5800` feeds the PCM or LPC speech decoder, and
//! submapper 3 replaces the WRAM window with the pad latch that remaps the low
//! PRG address bits on reads.

use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::common::lpc10::Speech;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

const STEP_SIZE: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];

const STEP_ADJ: [i32; 16] = [-1, -1, -1, -1, 2, 5, 7, 9, -1, -1, -1, -1, 2, 5, 7, 9];

/// Mapper 178.
pub struct Mapper178 {
    reg: [u8; 4],
    pad: [u8; 2],
    wram: Vec<u8>,
    nvram_len: usize,
    pcm_enable: bool,
    pcm_latch: i32,
    pcm_clock: i32,
    acc: i32,
    dec_step: i32,
    submapper: u8,
    s18: bool,
    swapped_prg_groups: bool,
    speech: Option<Box<Speech>>,
}

impl Mapper178 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper178 {
        let submapper = cart.submapper;
        Mapper178 {
            reg: [0; 4],
            pad: [0; 2],
            wram: if submapper == 3 {
                Vec::new()
            } else {
                vec![0u8; 32768]
            },
            nvram_len: if submapper == 3 {
                0
            } else {
                cart.saved_work_ram_len(32768)
            },
            pcm_enable: false,
            pcm_latch: 0x3F6,
            pcm_clock: 0x3F6,
            acc: 0,
            dec_step: 0,
            submapper,
            s18: cart.quirk == RomQuirk::SeedFrameReady,
            swapped_prg_groups: cart.quirk == RomQuirk::SwappedPrgGroups,
            speech: (cart.quirk == RomQuirk::ShuQiYuSpeech).then(|| Box::new(Speech::raw_pe())),
        }
    }

    fn is_sub3(&self) -> bool {
        self.submapper == 3
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = if ((self.reg[0] & 1) ^ 1) != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    fn decode(&mut self, code: i32) -> i32 {
        let step = (self.dec_step / 16).clamp(0, 48) as usize;
        let value = (2 * (code & 0x07) + 1) * STEP_SIZE[step] / 8;
        let delta = if (code & 0x08) != 0 { -value } else { value };
        self.acc += delta;
        if (self.acc & !0x7FF) != 0 {
            self.acc |= !0xFFF;
        } else {
            self.acc &= 0xFFF;
        }
        self.dec_step += STEP_ADJ[(code & 7) as usize] * 16;
        if self.dec_step < 0 {
            self.dec_step = 0;
        }
        if self.dec_step > 48 * 16 {
            self.dec_step = 48 * 16;
        }
        (self.acc >> 8) & 0xFF
    }
}

impl Mapper for Mapper178 {
    fn power_on(&mut self, cart: &mut CartData) {
        let mut fresh = Self::new(cart);
        self.wram[self.nvram_len..].fill(0);
        fresh.wram = std::mem::take(&mut self.wram);
        *self = fresh;
    }

    fn power_on_ram_pokes(&mut self) -> &[(u16, u8)] {
        // S18 jumps from the menu directly to $C30B, skipping the
        // initialization at $C15A. Its NMI checks $07FE.7 before setting
        // the frame-ready flag. Only seed the byte at power-up.
        if self.s18 {
            &[(0x07FE, 0xFF)]
        } else {
            &[]
        }
    }

    fn wram_enabled(&self) -> bool {
        false // custom banking / pad latch
    }

    fn wants_cpu_tick(&self) -> bool {
        true // MapIRQHook = M178SndClk
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    // back to the menu, advance the anti-protection counter
    fn reset(&mut self, cart: &mut CartData) {
        if let Some(speech) = &mut self.speech {
            speech.reset();
        }
        self.reg = [0; 4];
        self.pad[0] = 0;
        self.pad[1] = self.pad[1].wrapping_add(1);
        self.update_mirroring(cart);
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // submapper 3: no read handler at $6000-$7FFF hardware (open bus)
        if self.is_sub3() {
            return ctx.open_bus;
        }
        let index = (i32::from(self.reg[3] & 3) * 8192) as usize | usize::from(addr & 0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.is_sub3() {
            // writePad
            self.pad[0] = value;
            self.update_mirroring(cart);
        } else {
            let index = (i32::from(self.reg[3] & 3) * 8192) as usize | usize::from(addr & 0x1FFF);
            if index < self.wram.len() {
                self.wram[index] = value;
            }
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let mut addr = addr;
        if self.is_sub3() && (self.pad[0] & 1) != 0 {
            addr = (addr & !3) | u16::from(self.pad[1] & 3);
        }
        let sbank = i32::from(self.reg[1] & 0x7);
        let bbank = i32::from(self.reg[2]);
        let (bank_lo, bank_hi);
        if (self.reg[0] & 2) != 0 {
            bank_lo = (bbank << 3) | sbank;
            bank_hi = if (self.reg[0] & 4) != 0 {
                (bbank << 3) | 6 | (i32::from(self.reg[1]) & 1)
            } else {
                (bbank << 3) | 7
            };
        } else {
            let bank = (bbank << 3) | sbank;
            if (self.reg[0] & 4) != 0 {
                bank_lo = bank;
                bank_hi = bank;
            } else {
                bank_lo = (bank >> 1) * 2;
                bank_hi = (bank >> 1) * 2 + 1;
            }
        }
        let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
        let mut b = (if addr < 0xC000 { bank_lo } else { bank_hi }).rem_euclid(banks16);
        if self.swapped_prg_groups {
            // Reordered dumps store the 32 KiB pages in A16:A15,A19:A17
            // order. Keep A14 intact when selecting individual 16 KiB banks.
            b = ((b & 6) << 3) | ((b & 0x38) >> 2) | (b & 1);
        }
        cart.prg
            .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x4800..=0x4FFF).contains(&addr) {
            self.reg[(addr & 3) as usize] = value;
            self.update_mirroring(cart);
        } else if addr == 0x5800 {
            if let Some(speech) = &mut self.speech {
                if value & 0xf0 == 0x50 {
                    speech.write_nibble(value);
                } else {
                    speech.reset();
                }
                return;
            }
            // M178WriteSnd
            if (value & 0xF0) != 0 {
                self.pcm_enable = true;
                self.decode(i32::from(value & 0x0F)); // result goes to $4011 hardware
            } else {
                self.pcm_enable = false;
            }
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // The decoder only drives D6, high when ready.
        if addr == 0x5800 {
            let ready = self
                .speech
                .as_ref()
                .map_or(!self.pcm_enable, |s| s.status() & 0x80 != 0);
            (ctx.open_bus & 0xBF) | (u8::from(ready) << 6)
        } else {
            ctx.open_bus
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    // M178SndClk: MapIRQHook, one call per CPU cycle.
    fn cpu_tick(&mut self, _cart: &mut CartData, ctx: &CpuBusCtx) {
        if let Some(speech) = &mut self.speech {
            speech.tick(ctx.machine.cpu_rate() as u32);
            return;
        }
        if !self.pcm_enable {
            return;
        }
        self.pcm_latch -= 1;
        if self.pcm_latch <= 0 {
            self.pcm_latch += self.pcm_clock;
            self.pcm_enable = false;
        }
    }

    fn wants_audio_clock(&self) -> bool {
        self.speech.is_some()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Dmc
    }

    fn expansion_audio_level(&self, _: &CartData) -> f32 {
        self.speech.as_ref().map_or(0.0, |s| s.level())
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.nvram_len == 0 {
            Vec::new()
        } else {
            vec![self.wram[..self.nvram_len].to_vec()]
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            if !self.wram.is_empty() {
                let len = block.len().min(self.nvram_len);
                self.wram[..len].copy_from_slice(&block[..len]);
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_u8(self.pad[0]);
        w.write_u8(self.pad[1]);
        w.write_bool(self.pcm_enable);
        w.write_i32(self.pcm_latch);
        w.write_i32(self.pcm_clock);
        w.write_i32(self.acc);
        w.write_i32(self.dec_step);
        if !self.is_sub3() {
            w.write_bytes(&self.wram);
        }
        if let Some(speech) = &self.speech {
            w.write_bytes(b"LPC4");
            speech.save(w);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.pad[0] = r.read_u8()?;
        self.pad[1] = r.read_u8()?;
        self.pcm_enable = r.read_bool()?;
        self.pcm_latch = r.read_i32()?;
        self.pcm_clock = r.read_i32()?;
        self.acc = r.read_i32()?;
        self.dec_step = r.read_i32()?;
        if !self.is_sub3() {
            r.read_into(&mut self.wram)?;
        }
        if let Some(speech) = &mut self.speech {
            if r.consume_prefix(b"LPC4") {
                speech.load(r)?;
            } else {
                speech.reset();
            }
        }
        self.update_mirroring(cart);
        Ok(())
    }
}
