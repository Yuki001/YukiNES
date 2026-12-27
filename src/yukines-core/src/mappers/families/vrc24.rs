//! Konami VRC2 / VRC4 family — iNES mappers 21, 22, 23 and 25.
//!
//! Cartridge mapper family implementation.
//! `boards/asic_vrc2and4.c` (GPL-2.0+, Copyright (C) 2025 NewRisingSun).

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// VRC2/VRC4 board (mappers 21/22/23/25).
#[derive(Clone, Debug)]
pub struct MapperVrc24 {
    is_vrc4: bool,
    a0: u16,
    a1: u16,
    use_repeat_bit: bool,
    chr_shift: bool,

    prg: [u8; 2],
    chr: [u16; 8],
    mirroring: u8,
    /// bit0: WRAM enable, bit1: PRG swap mode.
    pub(crate) misc: u8,
    /// VRC2 without WRAM: `$6000-$6FFF` pin latch.
    microwire_pins: u8,

    // VRC4 IRQ
    irq_latch: u8,
    irq_mode: u8,
    irq_count: u8,
    irq_cycles: i16,
    irq_asserted: bool,
}

impl MapperVrc24 {
    /// Mapper 21 (VRC4) variant selected by the NES 2.0 submapper.
    pub fn create21(cart: &mut CartData) -> MapperVrc24 {
        match cart.submapper {
            1 => MapperVrc24::new(cart, true, 0x02, 0x04, true, false),
            2 => MapperVrc24::new(cart, true, 0x40, 0x80, true, false),
            _ => MapperVrc24::new(cart, true, 0x42, 0x84, true, false),
        }
    }

    /// Mapper 22 (VRC2a, 1 KiB CHR banks shifted).
    pub fn create22(cart: &mut CartData) -> MapperVrc24 {
        MapperVrc24::new(cart, false, 0x02, 0x01, false, true)
    }

    /// Mapper 23 (VRC4) variant selected by the NES 2.0 submapper.
    pub fn create23(cart: &mut CartData) -> MapperVrc24 {
        // The English Parodius image omits the original 2 KiB work RAM
        // despite using the same tables at $6200-$67FF.
        if cart.submapper == 2
            && cart.rom_crc32 == 0xA24C_6E22
            && cart.prg_ram_size + cart.prg_ram_save_size == 0
        {
            cart.prg_ram_size = 2048;
        }
        match cart.submapper {
            1 => MapperVrc24::new(cart, true, 0x01, 0x02, true, false),
            2 => MapperVrc24::new(cart, true, 0x04, 0x08, true, false),
            3 => MapperVrc24::new(cart, false, 0x01, 0x02, false, false),
            _ => MapperVrc24::new(cart, true, 0x05, 0x0A, true, false),
        }
    }

    /// Mapper 25 (VRC4) variant selected by the NES 2.0 submapper.
    pub fn create25(cart: &mut CartData) -> MapperVrc24 {
        match cart.submapper {
            1 => MapperVrc24::new(cart, true, 0x02, 0x01, true, false),
            2 => MapperVrc24::new(cart, true, 0x08, 0x04, true, false),
            3 => MapperVrc24::new(cart, false, 0x02, 0x01, false, false),
            _ => MapperVrc24::new(cart, true, 0x0A, 0x05, true, false),
        }
    }

    /// Builds a board with the given address-line register decoder.
    pub fn new(
        cart: &mut CartData,
        is_vrc4: bool,
        a0: u16,
        a1: u16,
        use_repeat_bit: bool,
        chr_shift: bool,
    ) -> MapperVrc24 {
        let mut board = MapperVrc24 {
            is_vrc4,
            a0,
            a1,
            use_repeat_bit,
            chr_shift,
            prg: [0; 2],
            chr: [0; 8],
            mirroring: 0,
            misc: 1,
            microwire_pins: 0,
            irq_latch: 0,
            irq_mode: 0,
            irq_count: 0,
            irq_cycles: 0,
            irq_asserted: false,
        };
        for (i, slot) in board.chr.iter_mut().enumerate() {
            *slot = i as u16;
        }
        board.update_mirroring(cart);
        board
    }

    fn get_prg_bank(&self, mut bank: i32) -> i32 {
        if (bank & 1) == 0 && (self.misc & 2) != 0 {
            bank ^= 2;
        }
        if (bank & 2) != 0 {
            0xFE | (bank & 1)
        } else {
            i32::from(self.prg[(bank & 1) as usize])
        }
    }

    fn prg_banks8(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 8192)
    }

    fn update_mirroring(&mut self, cart: &mut CartData) {
        cart.mirroring = if self.is_vrc4 && (self.mirroring & 2) != 0 {
            if (self.mirroring & 1) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            }
        } else if (self.mirroring & 1) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn prg_read(cart: &CartData, bank: i32, addr: u16) -> u8 {
        cart.prg
            .get((bank * 8192) as usize | (addr & 0x1FFF) as usize)
            .copied()
            .unwrap_or(0)
    }

    /// CPU read of `$8000-$FFFF`.
    pub fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        // a number of Contra hacks have an odd number of 16 KiB PRG banks and
        // expect the last 16 KiB to be determined via subtraction
        if addr >= 0xC000 && (cart.prg.len() % 32768) != 0 {
            let base = cart.prg.len().saturating_sub(16384);
            return cart
                .prg
                .get(base + usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }

        let bank = if addr < 0xA000 {
            self.get_prg_bank(0)
        } else if addr < 0xC000 {
            self.get_prg_bank(1)
        } else if addr < 0xE000 {
            self.get_prg_bank(2)
        } else {
            self.get_prg_bank(3)
        };
        let banks = Self::prg_banks8(cart);
        let bank = bank.rem_euclid(banks);
        Self::prg_read(cart, bank, addr)
    }

    fn ram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        let size = cart.prg_ram_size + cart.prg_ram_save_size;
        let offset = usize::from(addr & 0x1FFF);
        // A full 8 KiB chip has its own decoder. Trainers and battery-backed
        // iNES images also rely on this window independently of the swap bit.
        if size >= 8192 || cart.trainer || (!cart.nes2 && cart.battery) {
            return Some(offset);
        }
        if self.is_vrc4 && self.misc & 1 == 0 {
            return None;
        }
        if size != 0 {
            // Small RAM chips ignore the high address lines.
            return Some(offset % size);
        }
        // Older images do not describe volatile RAM. They include VRC2/VRC4
        // hybrids whose software uses this space for work RAM or pin readback.
        (cart.battery || (!cart.nes2 && self.is_vrc4)).then_some(offset)
    }

    fn wram_read(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if let Some(index) = self.ram_index(cart, addr) {
            return cart.wram[index];
        }
        if !self.is_vrc4 && addr < 0x7000 {
            // Only D0 is driven. The VRC2a data input is grounded on 351618.
            let pin = if cart.mapper_number == 22 {
                0
            } else {
                self.microwire_pins & 1
            };
            return (open_bus & 0xFE) | pin;
        }
        open_bus
    }

    fn wram_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if let Some(index) = self.ram_index(cart, addr) {
            cart.wram[index] = value;
        } else if !self.is_vrc4 && addr < 0x7000 {
            self.microwire_pins = value & 1;
        }
    }

    /// CPU write to `$8000-$FFFF`.
    pub fn write_prg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let a = (addr & 0xF000)
            | (if (self.a0 & addr) != 0 { 1 } else { 0 })
            | (if (self.a1 & addr) != 0 { 2 } else { 0 });
        match a & 0xF000 {
            0x8000 | 0xA000 => {
                self.prg[((a >> 13) & 1) as usize] = value;
            }
            0x9000 => {
                if !self.is_vrc4 || (a & 3) == 0 {
                    self.mirroring = value;
                    self.update_mirroring(cart);
                } else if (a & 3) == 2 {
                    self.misc = value;
                }
            }
            0xF000 => {
                if self.is_vrc4 {
                    match a & 3 {
                        0 => self.irq_latch = (self.irq_latch & 0xF0) | (value & 0x0F),
                        1 => self.irq_latch = (self.irq_latch & 0x0F) | (value << 4),
                        2 => {
                            self.irq_mode = value;
                            if (self.irq_mode & 0x02) != 0 {
                                self.irq_count = self.irq_latch;
                                self.irq_cycles = 341;
                            }
                            self.irq_asserted = false;
                        }
                        _ => {
                            if self.use_repeat_bit {
                                self.irq_mode =
                                    (self.irq_mode & !0x02) | ((self.irq_mode << 1) & 0x02);
                            }
                            self.irq_asserted = false;
                        }
                    }
                }
            }
            _ => {
                // $B000-$E000 CHR registers
                let index = (((a - 0xB000) >> 11) | ((a >> 1) & 1)) as usize;
                if (a & 1) != 0 {
                    self.chr[index] = (self.chr[index] & 0x0F) | (u16::from(value) << 4);
                } else {
                    self.chr[index] = (self.chr[index] & !0x0F) | u16::from(value & 0x0F);
                }
            }
        }
    }

    /// PPU read with 1 KiB CHR banking.
    pub fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let addr = addr & 0x1FFF;
        let mut bank = i32::from(self.chr[(addr >> 10) as usize]);
        if self.chr_shift {
            bank >>= 1;
        }
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let index = ((bank % banks) as usize * 1024) | (addr & 0x3FF) as usize;
        cart.chr.get(index).copied().unwrap_or(0)
    }

    /// PPU write (CHR RAM boards only).
    pub fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        if cart.chr_is_ram {
            let index = (addr & 0x1FFF) as usize;
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    /// Clocks the VRC4 IRQ prescaler once per CPU cycle.
    pub fn tick_irq(&mut self) {
        if (self.irq_mode & 0x02) == 0 {
            return;
        }
        if (self.irq_mode & 0x04) == 0 {
            self.irq_cycles -= 3;
            if self.irq_cycles > 0 {
                return;
            }
        }
        if (self.irq_mode & 0x04) == 0 {
            self.irq_cycles += 341;
        }
        self.irq_count = self.irq_count.wrapping_add(1);
        if self.irq_count == 0 {
            self.irq_count = self.irq_latch;
            self.irq_asserted = true;
        }
    }

    /// Serializes the board in canonical save-state order.
    pub fn save_core(&self, w: &mut StateWriter) {
        w.write_u8(self.prg[0]);
        w.write_u8(self.prg[1]);
        for bank in self.chr {
            w.write_u16(bank);
        }
        w.write_u8(self.mirroring);
        w.write_u8(self.misc);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_mode);
        w.write_u8(self.irq_count);
        w.write_i16(self.irq_cycles);
        w.write_bool(self.irq_asserted);
        w.write_u8(self.microwire_pins);
    }

    /// Restores the state written by [`MapperVrc24::save_state`].
    pub fn load_core(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.prg[0] = r.read_u8()?;
        self.prg[1] = r.read_u8()?;
        for bank in &mut self.chr {
            *bank = r.read_u16()?;
        }
        self.mirroring = r.read_u8()?;
        self.misc = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_mode = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_cycles = r.read_i16()?;
        self.irq_asserted = r.read_bool()?;
        self.microwire_pins = r.read_u8()?;
        self.update_mirroring(cart);
        Ok(())
    }
}

impl Mapper for MapperVrc24 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart, self.is_vrc4, self.a0, self.a1, self.use_repeat_bit, self.chr_shift);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        self.is_vrc4
    }

    // RAM decoding and the VRC2 serial input share the low window.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            return self.wram_read(cart, addr, ctx.open_bus);
        }
        self.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.wram_write(cart, addr, value);
            return;
        }
        self.write_prg(cart, addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.wram_read(cart, addr, ctx.open_bus)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.wram_write(cart, addr, val);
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
