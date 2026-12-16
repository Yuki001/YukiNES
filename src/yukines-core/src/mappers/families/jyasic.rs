//! JY Company ASIC (enhanced MMC3) — iNES mappers 35, 90, 209, 211.
//!
//!
//! The ASIC has its own scanline/CPU-cycle/PPU-read IRQ clocking: A12-based
//! scanline IRQ (mode 01) from [`Mapper::ppu_clock`], PPU-read IRQ (mode 10)
//! and the MMC4-style CHR latch from the PPU address bus, CPU-cycle IRQ
//! (mode 00) from [`Mapper::cpu_tick`] and the write-trap mode (11) from
//! [`Mapper::cpu_write_clock`]. Expansion DPCM is not synthesized.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// JY ASIC board.
pub struct MapperJyasic {
    allow_extended_mirroring: bool,
    mode: [u8; 4],
    prg: [u8; 4],
    chr: [u16; 8],
    nt: [u16; 4],
    latch: [u8; 2],
    mul: [u8; 2],
    adder: u8,
    test: u8,
    dip_switch: u8,
    // IRQ
    irq_control: u8,
    irq_enabled: u8,
    irq_prescaler: u8,
    irq_counter: u8,
    irq_xor: u8,
    irq_asserted: bool,
    last_ppu_address: u32,
    // page tables
    nt_ram: Vec<u8>,
    prg_map: [i32; 4], // 8 KiB pages at $8000,$A000,$C000,$E000
    chr_map: [i32; 8], // 1 KiB pages
    prg6000_bank: i32,
    has_wram: bool,
}

impl MapperJyasic {
    /// Creates the board (`35`/`209`/`211` allow extended mirroring).
    pub fn new(allow_extended_mirroring: bool, cart: &mut CartData) -> MapperJyasic {
        let mut board = MapperJyasic {
            allow_extended_mirroring,
            mode: [0; 4],
            prg: [0; 4],
            chr: [0; 8],
            nt: [0; 4],
            latch: [0, 4],
            mul: [0; 2],
            adder: 0,
            test: 0,
            dip_switch: 0,
            irq_control: 0,
            irq_enabled: 0,
            irq_prescaler: 0,
            irq_counter: 0,
            irq_xor: 0,
            irq_asserted: false,
            last_ppu_address: 0,
            nt_ram: vec![0u8; 2048],
            prg_map: [0; 4],
            chr_map: [0; 8],
            prg6000_bank: -1,
            // WRAM is only present on iNES mapper 35
            has_wram: cart.mapper_number == 35,
        };
        board.sync(cart);
        board
    }

    fn rev(val: u8) -> u8 {
        ((val << 6) & 0x40)
            | ((val << 4) & 0x20)
            | ((val << 2) & 0x10)
            | (val & 0x08)
            | ((val >> 2) & 0x04)
            | ((val >> 4) & 0x02)
            | ((val >> 6) & 0x01)
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.sync_prg(cart);
        self.sync_chr(cart);
        self.sync_nt(cart);
    }

    fn sync_prg(&mut self, cart: &CartData) {
        let prg_last = if (self.mode[0] & 0x04) != 0 {
            self.prg[3]
        } else {
            0xFF
        };
        let and: i32 = 0x3F;
        let or: i32 = (i32::from(self.mode[3]) << 5) & !0x3F;
        let prg6000: u8 = match self.mode[0] & 0x03 {
            0 => {
                self.set_prg32(
                    cart,
                    (i32::from(prg_last) & (and >> 2)) | (or >> 2),
                );
                (self.prg[3] << 2) | 3
            }
            1 => {
                let b = (i32::from(self.prg[1]) & (and >> 1)) | (or >> 1);
                let l = (i32::from(prg_last) & (and >> 1)) | (or >> 1);
                self.set_prg16(cart, 0x8000, b);
                self.set_prg16(cart, 0xC000, l);
                (self.prg[3] << 1) | 1
            }
            2 => {
                self.set_prg8(cart, 0x8000, (i32::from(self.prg[0]) & and) | or);
                self.set_prg8(cart, 0xA000, (i32::from(self.prg[1]) & and) | or);
                self.set_prg8(cart, 0xC000, (i32::from(self.prg[2]) & and) | or);
                self.set_prg8(cart, 0xE000, (i32::from(prg_last) & and) | or);
                self.prg[3]
            }
            _ => {
                self.set_prg8(
                    cart,
                    0x8000,
                    (i32::from(Self::rev(self.prg[0])) & and) | or,
                );
                self.set_prg8(
                    cart,
                    0xA000,
                    (i32::from(Self::rev(self.prg[1])) & and) | or,
                );
                self.set_prg8(
                    cart,
                    0xC000,
                    (i32::from(Self::rev(self.prg[2])) & and) | or,
                );
                self.set_prg8(
                    cart,
                    0xE000,
                    (i32::from(Self::rev(prg_last)) & and) | or,
                );
                Self::rev(self.prg[3])
            }
        };
        if (self.mode[0] & 0x80) != 0 {
            let banks = i32::max(1, cart.prg.len() as i32 / 8192);
            self.prg6000_bank = ((i32::from(prg6000) & and) | or) % banks;
        } else {
            self.prg6000_bank = -1;
        }
    }

    fn sync_chr(&mut self, cart: &CartData) {
        let and = if (self.mode[3] & 0x20) != 0 { 0x1FF } else { 0x0FF };
        let or = if (self.mode[3] & 0x20) != 0 {
            (i32::from(self.mode[3]) << 6) & 0x600
        } else {
            ((i32::from(self.mode[3]) << 8) & 0x100) | ((i32::from(self.mode[3]) << 6) & 0x600)
        };

        if (self.mode[3] & 0x80) != 0 && (self.mode[0] & 0x18) == 0x08 {
            let mut b = 0usize;
            while b < 8 {
                let idx = usize::from(self.latch[b / 4] & 2) | b;
                let bank = (i32::from(self.chr[idx]) & (and >> 2)) | (or >> 2);
                self.set_chr4(cart, 0x400 * b as u16, bank);
                b += 4;
            }
        } else {
            match self.mode[0] & 0x18 {
                0x00 => {
                    let bank = (i32::from(self.chr[0]) & (and >> 3)) | (or >> 3);
                    self.set_chr8(cart, bank);
                }
                0x08 => {
                    for b in (0..8).step_by(4) {
                        let bank = (i32::from(self.chr[b]) & (and >> 2)) | (or >> 2);
                        self.set_chr4(cart, 0x400 * b as u16, bank);
                    }
                }
                0x10 => {
                    for b in (0..8).step_by(2) {
                        let bank = (i32::from(self.chr[b]) & (and >> 1)) | (or >> 1);
                        self.set_chr2(cart, 0x400 * b as u16, bank);
                    }
                }
                _ => {
                    for b in 0..8 {
                        let bank = (i32::from(self.chr[b]) & and) | or;
                        self.set_chr1(cart, 0x400 * b as u16, bank);
                    }
                }
            }
        }
    }

    fn chr_ram_writable(&self) -> bool {
        (self.mode[2] & 0x40) != 0
    }

    fn sync_nt(&self, cart: &mut CartData) {
        if self.handles_nametables() {
            // extended mirroring / ROM nametables: handled by HandlesNametables
            return;
        }
        cart.mirroring = match self.mode[1] & 0x03 {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }

    fn nt_chr_bank(&self, cart: &CartData, bank: usize) -> i32 {
        let and = if (self.mode[3] & 0x20) != 0 { 0x1FF } else { 0x0FF };
        let or = if (self.mode[3] & 0x20) != 0 {
            (i32::from(self.mode[3]) << 6) & 0x600
        } else {
            ((i32::from(self.mode[3]) << 8) & 0x100) | ((i32::from(self.mode[3]) << 6) & 0x600)
        };
        ((i32::from(self.nt[bank]) & and) | or) & (i32::max(1, cart.chr.len() as i32 / 1024) - 1)
    }

    fn read_nt_impl(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = usize::from((addr >> 10) & 3);
        let off = addr & 0x3FF;
        let nt_bank = usize::from(self.nt[bank] & 1);
        if (self.mode[0] & 0x20) != 0 {
            let vrom_here = (((self.nt[bank] & 0x80) as u8 ^ (self.mode[2] & 0x80))
                | (self.mode[0] & 0x40))
                != 0;
            if vrom_here {
                let chr_bank = self.nt_chr_bank(cart, bank);
                return cart
                    .chr
                    .get((chr_bank * 1024) as usize | usize::from(off))
                    .copied()
                    .unwrap_or(0);
            }
        }
        self.nt_ram[nt_bank * 0x400 + usize::from(off)]
    }

    fn set_prg8(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        self.prg_map[usize::from((addr - 0x8000) >> 13)] = bank % banks;
    }

    fn set_prg16(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let b = (bank * 2) % banks;
        let idx = usize::from((addr - 0x8000) >> 13);
        self.prg_map[idx] = b;
        self.prg_map[idx + 1] = b + 1;
    }

    fn set_prg32(&mut self, cart: &CartData, bank: i32) {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let b = (bank * 4) % banks;
        for (i, slot) in self.prg_map.iter_mut().enumerate() {
            *slot = (b + i as i32) % banks;
        }
    }

    fn set_chr1(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        self.chr_map[usize::from(addr >> 10)] = bank % banks;
    }

    fn set_chr2(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = (bank * 2) % banks;
        let idx = usize::from(addr >> 10);
        self.chr_map[idx] = b;
        self.chr_map[idx + 1] = b + 1;
    }

    fn set_chr4(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = (bank * 4) % banks;
        let idx = usize::from(addr >> 10);
        for i in 0..4 {
            self.chr_map[idx + i] = (b + i as i32) % banks;
        }
    }

    fn set_chr8(&mut self, cart: &CartData, bank: i32) {
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let b = (bank * 8) % banks;
        for (i, slot) in self.chr_map.iter_mut().enumerate() {
            *slot = (b + i as i32) % banks;
        }
    }

    fn read_alu_dip(&self, addr: u16, open_bus: u8) -> u8 {
        if (addr & 0x3FF) == 0 && addr != 0x5800 {
            return self.dip_switch | (open_bus & 0x3F);
        }
        if (addr & 0x800) != 0 {
            match addr & 3 {
                0 => return self.mul[0].wrapping_mul(self.mul[1]),
                1 => return ((u16::from(self.mul[0]) * u16::from(self.mul[1])) >> 8) as u8,
                2 => return self.adder,
                _ => return self.test,
            }
        }
        0xFF
    }

    fn write_alu(&mut self, addr: u16, value: u8) {
        match addr & 3 {
            0 => self.mul[0] = value,
            1 => self.mul[1] = value,
            2 => self.adder = self.adder.wrapping_add(value),
            _ => {
                self.test = value;
                self.adder = 0;
            }
        }
    }

    fn write_irq(&mut self, addr: u16, value: u8) {
        match addr & 7 {
            0 => {
                self.irq_enabled = u8::from((value & 1) != 0);
                if self.irq_enabled == 0 {
                    self.irq_prescaler = 0;
                    self.irq_asserted = false;
                }
            }
            1 => self.irq_control = value,
            2 => {
                self.irq_enabled = 0;
                self.irq_prescaler = 0;
                self.irq_asserted = false;
            }
            3 => self.irq_enabled = 1,
            4 => self.irq_prescaler = value ^ self.irq_xor,
            5 => self.irq_counter = value ^ self.irq_xor,
            6 => self.irq_xor = value,
            _ => {}
        }
    }

    fn clock_irq(&mut self) {
        let mask = if (self.irq_control & 0x04) != 0 {
            0x07u8
        } else {
            0xFFu8
        };
        if self.irq_enabled == 0 {
            return;
        }
        match self.irq_control & 0xC0 {
            0x40 => {
                let newp = self.irq_prescaler.wrapping_add(1) & mask;
                self.irq_prescaler = (self.irq_prescaler & !mask) | newp;
                if newp == 0x00 {
                    let counter = if (self.irq_control & 0x08) != 0 {
                        self.irq_counter
                    } else {
                        self.irq_counter = self.irq_counter.wrapping_add(1);
                        self.irq_counter
                    };
                    if counter == 0x00 {
                        self.irq_asserted = true;
                    }
                }
            }
            0x80 => {
                let newp = self.irq_prescaler.wrapping_sub(1) & mask;
                self.irq_prescaler = (self.irq_prescaler & !mask) | newp;
                if newp == mask {
                    let counter = if (self.irq_control & 0x08) != 0 {
                        self.irq_counter
                    } else {
                        self.irq_counter = self.irq_counter.wrapping_sub(1);
                        self.irq_counter
                    };
                    if counter == 0xFF {
                        self.irq_asserted = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Mapper for MapperJyasic {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.allow_extended_mirroring, cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        (self.irq_control & 0x03) == 0x00
    }

    fn handles_nametables(&self) -> bool {
        (self.mode[0] & 0x20) != 0 || (self.mode[1] & 0x08) != 0
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.irq_asserted = false;
        self.latch = [0, 4];
        self.dip_switch = self.dip_switch.wrapping_add(0x40) & 0xC0;
        self.sync(cart);
    }

    fn wram_enabled(&self) -> bool {
        (self.mode[0] & 0x80) == 0 && self.has_wram
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            if self.prg6000_bank >= 0 {
                let index = (self.prg6000_bank * 8192) as usize | usize::from(addr & 0x1FFF);
                return cart.prg.get(index).copied().unwrap_or(0);
            }
            if self.wram_enabled() && !cart.wram.is_empty() {
                let index = usize::from(addr & 0x1FFF) % cart.wram.len();
                return cart.wram[index];
            }
            return 0xFF;
        }
        let idx = usize::from((addr - 0x8000) >> 13);
        let index = (self.prg_map[idx] * 8192) as usize | usize::from(addr & 0x1FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // $6000-$7FFF with WramEnabled=false: PRG (mode[0] bit 7) or open bus
        if self.prg6000_bank >= 0 {
            let index = (self.prg6000_bank * 8192) as usize | usize::from(addr & 0x1FFF);
            return cart.prg.get(index).copied().unwrap_or(0);
        }
        0xFF
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.read_alu_dip(addr, ctx.open_bus)
        } else {
            0xFF
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.write_alu(addr, value);
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8800 {
            self.prg[usize::from(addr & 3)] = value;
            self.sync(cart);
        } else if addr < 0x9000 {
        } else if addr < 0x9800 {
            let i = usize::from(addr & 7);
            self.chr[i] = (self.chr[i] & 0xFF00) | u16::from(value);
            self.sync(cart);
        } else if addr < 0xA000 {
        } else if addr < 0xA800 {
            let i = usize::from(addr & 7);
            self.chr[i] = (self.chr[i] & 0x00FF) | (u16::from(value) << 8);
            self.sync(cart);
        } else if addr < 0xB000 {
        } else if addr < 0xB800 {
            let i = usize::from(addr & 3);
            if (addr & 4) == 0 {
                self.nt[i] = (self.nt[i] & 0xFF00) | u16::from(value);
            } else {
                self.nt[i] = (self.nt[i] & 0x00FF) | (u16::from(value) << 8);
            }
            self.sync(cart);
        } else if addr < 0xC000 {
        } else if addr < 0xD000 {
            self.write_irq(addr, value);
        } else if addr < 0xD800 {
            match addr & 3 {
                0 => {
                    self.mode[0] = value;
                    if !self.allow_extended_mirroring {
                        self.mode[0] &= 0xDF;
                    }
                }
                1 => {
                    self.mode[1] = value;
                    if !self.allow_extended_mirroring {
                        self.mode[1] &= 0xF7;
                    }
                }
                2 => self.mode[2] = value,
                _ => self.mode[3] = value,
            }
            self.sync(cart);
        }
    }

    fn begin_nt_read(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        let index = self.ciram_index(cart, addr);
        if index.is_some() && self.irq_control & 3 == 2 {
            self.clock_irq();
        }
        index
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if self.irq_control & 3 == 2 {
            self.clock_irq();
        }
        self.read_nt_impl(cart, addr)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_nt_impl(cart, addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let bank = usize::from((addr >> 10) & 3);
        let off = usize::from(addr & 0x3FF);
        let nt_bank = usize::from(self.nt[bank] & 1);
        if (self.mode[0] & 0x20) != 0 {
            let vrom_here = (((self.nt[bank] & 0x80) as u8 ^ (self.mode[2] & 0x80))
                | (self.mode[0] & 0x40))
                != 0;
            if vrom_here {
                // setntamem(..., ramenable: 0, ...): ROM nametables
                // never accept PPU writes
                return;
            }
        }
        self.nt_ram[nt_bank * 0x400 + off] = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only && self.irq_control & 3 == 2 {
            self.clock_irq();
        }
        let addr = addr & 0x1FFF;
        let index = (self.chr_map[usize::from(addr >> 10)] * 1024) as usize
            | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !self.chr_ram_writable() {
            return;
        }
        let addr = addr & 0x1FFF;
        let index = (self.chr_map[usize::from(addr >> 10)] * 1024) as usize
            | usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    /// mode 00: clock on M2 cycles.
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if (self.irq_control & 0x03) == 0x00 {
            self.clock_irq();
        }
    }

    /// mode 11 clocks exactly once per CPU write, before the addressed
    /// register consumes the write.
    fn cpu_write_clock(&mut self) {
        if (self.irq_control & 0x03) == 0x03 {
            self.clock_irq();
        }
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        let last_addr = self.last_ppu_address;
        if self.irq_control & 3 == 1 && last_addr & 0x1000 == 0 && addr_bus & 0x1000 != 0 {
            self.clock_irq();
        }

        // Automatic 4 KiB CHR latch.
        if (self.mode[3] & 0x80) != 0
            && (self.mode[0] & 0x18) == 0x08
            && ((addr_bus & 0x2FF0) == 0xFD0 || (addr_bus & 0x2FF0) == 0xFE0)
        {
            let slot = usize::from((addr_bus >> 12) & 1);
            self.latch[slot] = ((addr_bus >> 10) & 4) as u8 | ((addr_bus >> 4) & 2) as u8;
            self.sync(cart);
        }
        self.last_ppu_address = u32::from(addr_bus);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mode);
        w.write_bytes(&self.prg);
        for c in self.chr {
            w.write_u16(c);
        }
        for n in self.nt {
            w.write_u16(n);
        }
        w.write_u8(self.latch[0]);
        w.write_u8(self.latch[1]);
        w.write_u8(self.mul[0]);
        w.write_u8(self.mul[1]);
        w.write_u8(self.adder);
        w.write_u8(self.test);
        w.write_u8(self.dip_switch);
        w.write_u8(self.irq_control);
        w.write_u8(self.irq_enabled);
        w.write_u8(self.irq_prescaler);
        w.write_u8(self.irq_counter);
        w.write_u8(self.irq_xor);
        w.write_bool(self.irq_asserted);
        w.write_u32(self.last_ppu_address);
        w.write_bytes(&self.nt_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.mode)?;
        r.read_into(&mut self.prg)?;
        for i in 0..8 {
            self.chr[i] = r.read_u16()?;
        }
        for i in 0..4 {
            self.nt[i] = r.read_u16()?;
        }
        self.latch[0] = r.read_u8()?;
        self.latch[1] = r.read_u8()?;
        self.mul[0] = r.read_u8()?;
        self.mul[1] = r.read_u8()?;
        self.adder = r.read_u8()?;
        self.test = r.read_u8()?;
        self.dip_switch = r.read_u8()?;
        self.irq_control = r.read_u8()?;
        self.irq_enabled = r.read_u8()?;
        self.irq_prescaler = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_xor = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.last_ppu_address = r.read_u32()?;
        r.read_into(&mut self.nt_ram)?;
        self.sync(cart);
        Ok(())
    }
}
