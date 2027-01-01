//! Konami VRC6 (iNES mappers 24 / 26).
//!
//! Cartridge mapper family implementation.
//! Copyright (C) 2009-2012 CaH4e3). VRC6 expansion audio synthesis lives in
//! [`crate::audio::vrc6::Vrc6Audio`].

use crate::audio::vrc6::Vrc6Audio;
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// VRC6 board (mapper 24 Rev A, mapper 26 Rev B).
#[derive(Clone, Debug)]
pub struct MapperVrc6 {
    has_wram: bool,
    is26: bool, // Rev B: swaps A1/A0 of the register address
    prg: [u8; 2],
    chr: [u8; 8],
    mode: u8,
    four_screen: bool,
    irq_latch: u8,
    irq_enable: u8,
    irq_control: u8,
    irq_count: i32,
    cycle_count: i32,
    irq_asserted: bool,

    // VRC6 expansion audio (two pulse channels + one saw)
    audio: Vrc6Audio,
    vpsg1: [u8; 8], // raw register mirror
    vpsg2: [u8; 4],
}

impl MapperVrc6 {
    /// Page outputs before the multicart's outer address lines.
    pub(crate) fn bank_outputs(&self) -> ([i32; 4], &[u8; 8], u8) {
        let first = i32::from(self.prg[0]) * 2;
        (
            [first, first + 1, i32::from(self.prg[1]), 0xFF],
            &self.chr,
            self.mode,
        )
    }

    /// iNES mapper 24 (VRC6 Rev A).
    pub fn create24(cart: &mut CartData) -> MapperVrc6 {
        MapperVrc6::new(cart, false)
    }

    /// iNES mapper 26 (VRC6 Rev B), A0 and A1 exchanged.
    pub fn create26(cart: &mut CartData) -> MapperVrc6 {
        MapperVrc6::new(cart, true)
    }

    fn new(cart: &mut CartData, is26: bool) -> MapperVrc6 {
        let mut board = MapperVrc6 {
            has_wram: cart.has_prg_ram(),
            is26,
            prg: [0; 2],
            chr: [0; 8],
            mode: 0x20,
            four_screen: cart.mirroring.is_four_screen(),
            irq_latch: 0,
            irq_enable: 0,
            irq_control: 0,
            irq_count: 0,
            cycle_count: 0,
            irq_asserted: false,
            audio: Vrc6Audio::new(),
            vpsg1: [0; 8],
            vpsg2: [0; 4],
        };
        for (i, slot) in board.chr.iter_mut().enumerate() {
            *slot = i as u8;
        }
        board.update_mirroring(cart);
        board
    }

    fn prg_banks16(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 16384)
    }

    fn prg_banks8(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 8192)
    }

    fn chr_banks1(cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 1024)
    }

    // In paired CHR modes the two slots either repeat a 1 KiB page or
    // take A10 from the PPU. The first four slots can stay independent.
    fn pattern_page(&self, slot: usize) -> u8 {
        let reg = match self.mode & 3 {
            0 => return self.chr[slot],
            1 => slot >> 1,
            _ if slot < 4 => return self.chr[slot],
            _ => 4 + ((slot - 4) >> 1),
        };
        let page = self.chr[reg];
        if self.mode & 0x20 != 0 {
            (page & !1) | (slot as u8 & 1)
        } else {
            page
        }
    }

    // The same four page lines can select CHR or drive CIRAM A10.
    fn nametable_page(&self, slot: usize) -> u8 {
        let mode = self.mode & 3;
        let layout = (self.mode >> 2) & 3;
        let reg = if mode == 1 {
            4 + slot
        } else if (mode >> 1) ^ (layout & 1) != 0 {
            6 + (slot & 1)
        } else {
            6 + (slot >> 1)
        };
        let page = self.chr[reg];
        if self.mode & 0x20 == 0 || !matches!(mode, 0 | 3) {
            return page;
        }
        let low = match layout ^ (mode & 1) {
            0 => slot as u8 & 1,
            1 => slot as u8 >> 1,
            2 => 0,
            _ => 1,
        };
        (page & !1) | low
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        // Report conventional layouts to the host. The PPU uses the actual
        // bank lines, which can also form reversed and asymmetric layouts.
        let pages = std::array::from_fn(|s| self.nametable_page(s) & 1);
        cart.mirroring = match pages {
            _ if self.four_screen => Mirroring::FourScreen,
            [0, 0, 0, 0] => Mirroring::SingleLow,
            [1, 1, 1, 1] => Mirroring::SingleHigh,
            [a, b, c, d] if a == b && c == d => Mirroring::Horizontal,
            _ => Mirroring::Vertical,
        };
    }

    fn chr_index(cart: &CartData, page: u8, addr: u16) -> usize {
        // On 4 Mbit CHR boards the low address line is wired directly.
        let page = if cart.chr_rom_size >= 512 * 1024 {
            (i32::from(page) << 1) | i32::from((addr >> 10) & 1)
        } else {
            i32::from(page)
        };
        (page.rem_euclid(Self::chr_banks1(cart)) as usize * 1024) | usize::from(addr & 0x3ff)
    }

    /// CPU read of `$8000-$FFFF`.
    pub fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0xC000 {
            // $8000-$BFFF = 16KB PRG bank prg[0]
            let bank = i32::from(self.prg[0]).rem_euclid(Self::prg_banks16(cart));
            return cart
                .prg
                .get((bank * 16384) as usize | (addr & 0x3FFF) as usize)
                .copied()
                .unwrap_or(0);
        }
        if addr < 0xE000 {
            let bank = i32::from(self.prg[1]).rem_euclid(Self::prg_banks8(cart));
            return cart
                .prg
                .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
                .copied()
                .unwrap_or(0);
        }
        // $E000-$FFFF = last 8KB (~0)
        let bank = Self::prg_banks8(cart) - 1;
        cart.prg
            .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
            .copied()
            .unwrap_or(0)
    }

    /// CPU write to `$8000-$FFFF`.
    pub fn write_prg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mut a = addr;
        if self.is26 {
            a = (a & 0xFFFC) | ((a >> 1) & 1) | ((a << 1) & 2);
        }

        a &= 0xF003;
        if (0x9000..=0xB002).contains(&a) {
            self.write_sound(a, value);
            return;
        }

        match a {
            0x8000..=0x8003 => self.prg[0] = value,
            0xB003 => {
                self.mode = value;
                self.update_mirroring(cart);
            }
            0xC000..=0xC003 => self.prg[1] = value,
            0xD000..=0xE003 => {
                let slot = usize::from(a & 3) + if a >= 0xE000 { 4 } else { 0 };
                self.chr[slot] = value;
                self.update_mirroring(cart);
            }
            0xF000 => self.irq_latch = value,
            0xF001 => {
                self.irq_enable = value & 2;
                self.irq_control = value & 5;
                if (value & 2) != 0 {
                    self.irq_count = i32::from(self.irq_latch);
                    self.cycle_count = 0;
                }
                self.irq_asserted = false;
            }
            0xF002 => {
                self.irq_enable = self.irq_control & 1;
                self.irq_asserted = false;
            }
            _ => {}
        }
    }

    // VRC6SW: audio register writes ($9000-$9002 pulse 1, $9003 audio control,
    // $A000-$A002 pulse 2, $B000-$B002 saw).
    fn write_sound(&mut self, a: u16, value: u8) {
        let s = a & 0xF003;
        if s == 0x9003 {
            self.vpsg1[3] = value;
            self.audio.write_control(value);
        } else if (0x9000..=0x9002).contains(&s) {
            self.vpsg1[(s & 3) as usize] = value;
            self.audio.write_pulse(0, (s & 3) as usize, value);
        } else if (0xA000..=0xA002).contains(&s) {
            self.vpsg1[4 | (s & 3) as usize] = value;
            self.audio.write_pulse(1, (s & 3) as usize, value);
        } else if (0xB000..=0xB002).contains(&s) {
            self.vpsg2[(s & 3) as usize] = value;
            self.audio.write_saw((s & 3) as usize, value);
        }
    }

    /// PPU read with 1 KiB CHR banking.
    pub fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let page = self.pattern_page(usize::from(addr >> 10));
        cart.chr
            .get(Self::chr_index(cart, page, addr))
            .copied()
            .unwrap_or(0)
    }

    /// PPU write (CHR RAM boards only).
    pub fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        if cart.chr_is_ram {
            let page = self.pattern_page(usize::from((addr >> 10) & 7));
            let index = Self::chr_index(cart, page, addr);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    // VRC6IRQHook: prescaler of 341 PPU dots = ~113.67 CPU cycles per count.
    /// Clocks the IRQ prescaler once per CPU cycle.
    pub fn tick_irq(&mut self) {
        if self.irq_enable == 0 {
            return;
        }
        if self.irq_control & 4 == 0 {
            self.cycle_count += 3;
            if self.cycle_count < 341 {
                return;
            }
            self.cycle_count -= 341;
        }
        self.irq_count += 1;
        if self.irq_count == 0x100 {
            self.irq_count = i32::from(self.irq_latch);
            self.irq_asserted = true;
        }
    }

    /// Serializes the board in canonical save-state order.
    pub fn save_core(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
        // Bit 6 is unused by the board. A set bit distinguishes the
        // full $B003 register from the old two-bit mirroring field.
        w.write_u8(self.mode | 0x40);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_enable);
        w.write_u8(self.irq_control);
        w.write_i32(self.irq_count);
        w.write_i32(self.cycle_count);
        w.write_bool(self.irq_asserted);
        w.write_bytes(&self.vpsg1);
        w.write_bytes(&self.vpsg2);
        self.audio.save_state(w);
    }

    /// Restores the state written by [`MapperVrc6::save_core`].
    pub fn load_core(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        r.read_into(&mut self.chr)?;
        let mode = r.read_u8()?;
        self.mode = if mode & 0x40 != 0 {
            mode & !0x40
        } else {
            0x20 | ((mode & 3) << 2) | if self.is26 { 0x80 } else { 0 }
        };
        self.irq_latch = r.read_u8()?;
        self.irq_enable = r.read_u8()?;
        self.irq_control = r.read_u8()?;
        self.irq_count = r.read_i32()?;
        self.cycle_count = r.read_i32()?;
        self.irq_asserted = r.read_bool()?;
        r.read_into(&mut self.vpsg1)?;
        r.read_into(&mut self.vpsg2)?;
        self.audio.load_state(r)?;
        self.update_mirroring(cart);
        Ok(())
    }
}

impl Mapper for MapperVrc6 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart, self.is26);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        self.has_wram && self.mode & 0x80 != 0
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return if self.wram_enabled() && addr >= 0x6000 {
                cart.wram
                    .get(usize::from(addr & 0x1fff))
                    .copied()
                    .unwrap_or(ctx.open_bus)
            } else {
                ctx.open_bus
            };
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_prg(cart, addr, value);
        } else if self.wram_enabled() && addr >= 0x6000 {
            if let Some(cell) = cart.wram.get_mut(usize::from(addr & 0x1fff)) {
                *cell = value;
            }
        }
    }

    fn handles_nametables(&self) -> bool {
        self.mode & 0x10 != 0
    }

    fn ciram_index(&self, _cart: &CartData, addr: u16) -> Option<usize> {
        if self.handles_nametables() {
            return None;
        }
        let page = self.nametable_page(usize::from((addr >> 10) & 3));
        let mask = if self.four_screen { 3 } else { 1 };
        Some((usize::from(page & mask) << 10) | usize::from(addr & 0x3ff))
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let page = self.nametable_page(usize::from((addr >> 10) & 3));
        cart.chr
            .get(Self::chr_index(cart, page, addr))
            .copied()
            .unwrap_or(0)
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if cart.chr_is_ram {
            let page = self.nametable_page(usize::from((addr >> 10) & 3));
            let index = Self::chr_index(cart, page, addr);
            if let Some(cell) = cart.chr.get_mut(index) {
                *cell = value;
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn audio_clock(&mut self, _machine: crate::Machine) {
        self.audio.clock();
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.audio.output()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Vrc6
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.save_core(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.load_core(cart, r)
    }
}
