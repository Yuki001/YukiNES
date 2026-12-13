//! Mappers 252 / 253 — protected Waixing VRC2/VRC4 CHR-RAM/ROM hybrid.
//!

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

fn write_chr_page(cart: &mut CartData, page: i32, size: usize, addr: u16, value: u8) {
    if !cart.chr_is_ram {
        return;
    }
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index =
        (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    if index < cart.chr.len() {
        cart.chr[index] = value;
    }
}

/// Mappers 252 and 253.
pub struct Mapper252 {
    prg: [u8; 2],
    chr: [u16; 8],
    mirroring: u8,
    misc: u8,
    mask: u8,
    compare: u8,
    chr_ram: Vec<u8>,
    irq_latch: u8,
    irq_mode: u8,
    irq_count: u8,
    irq_cycles: i16,
    irq_asserted: bool,
}

impl Mapper252 {
    /// Creates the board (`mapper_253` selects the earlier protection pair).
    pub fn new(mapper_253: bool, _cart: &mut CartData) -> Mapper252 {
        let mut chr = [0u16; 8];
        for (i, c) in chr.iter_mut().enumerate() {
            *c = i as u16;
        }
        Mapper252 {
            prg: [0; 2],
            chr,
            mirroring: 0,
            // VRC24_clear: starts with WRAM enabled
            misc: 1,
            mask: 0xFE,
            compare: if mapper_253 { 0x04 } else { 0x06 },
            chr_ram: vec![0u8; 8192],
            irq_latch: 0,
            irq_mode: 0,
            irq_count: 0,
            irq_cycles: 0,
            irq_asserted: false,
        }
    }

    fn get_prg_bank(&self, slot: i32) -> i32 {
        // VRC24_getPRGBank: misc bit 1 swaps the $8000/$C000 slots
        let slot = if (slot & 1) == 0 && (self.misc & 2) != 0 {
            slot ^ 2
        } else {
            slot
        };
        if (slot & 2) != 0 {
            0xFE | (slot & 1)
        } else {
            i32::from(self.prg[(slot & 1) as usize])
        }
    }

    fn update_mirror(&self, cart: &mut CartData) {
        cart.mirroring = if (self.mirroring & 2) != 0 {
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

    fn is_chr_ram_slot(&self, slot: usize) -> bool {
        (self.chr[slot] as u8 & self.mask) == self.compare
    }
}

impl Mapper for Mapper252 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.compare == 0x04, cart);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    // VRC24_readWRAM/writeWRAM: WRAM only while the misc bit 0 is set
    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.misc & 1) != 0 {
            cart.wram
                .get(usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0)
        } else {
            (addr >> 8) as u8
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.misc & 1) != 0 {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = self.get_prg_bank(i32::from((addr >> 13) & 3));
        prg_page(cart, bank, 8192, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = self.get_prg_bank(i32::from((addr >> 13) & 3));
        prg_page(cart, bank, 8192, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // VRC24_writeReg with A0 = 0x04, A1 = 0x08
        let a = (addr & 0xF000)
            | (if (addr & 0x04) != 0 { 1 } else { 0 })
            | (if (addr & 0x08) != 0 { 2 } else { 0 });
        match a & 0xF000 {
            0x8000 | 0xA000 => self.prg[usize::from((a >> 13) & 1)] = value,
            0x9000 => {
                if (a & 3) == 0 {
                    self.mirroring = value;
                    self.update_mirror(cart);
                } else if (a & 3) == 2 {
                    self.misc = value;
                }
            }
            0xF000 => match a & 3 {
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
                3 => {
                    // useRepeatBit: copy the repeat bit back into enable
                    self.irq_mode = (self.irq_mode & !0x02) | ((self.irq_mode << 1) & 0x02);
                    self.irq_asserted = false;
                }
                _ => {}
            },
            _ => {
                let index = (((a - 0xB000) >> 11) | ((a >> 1) & 1)) as usize;
                if (a & 1) != 0 {
                    self.chr[index] = (self.chr[index] & 0x0F) | (u16::from(value) << 4);
                } else {
                    self.chr[index] = (self.chr[index] & !0x0F) | u16::from(value & 0x0F);
                }
            }
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if (self.irq_mode & 0x02) != 0 {
            let fire = if (self.irq_mode & 0x04) != 0 {
                true
            } else {
                self.irq_cycles -= 3;
                self.irq_cycles <= 0
            };
            if fire {
                if (self.irq_mode & 0x04) == 0 {
                    self.irq_cycles += 341;
                }
                self.irq_count = self.irq_count.wrapping_add(1);
                if self.irq_count == 0 {
                    self.irq_count = self.irq_latch;
                    self.irq_asserted = true;
                }
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let slot = usize::from(addr >> 10);
        if self.is_chr_ram_slot(slot) {
            return self.chr_ram[usize::from(addr & 0x1FFF)];
        }
        chr_page(cart, i32::from(self.chr[slot]), 1024, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        // Mapper252_253_interceptPPUWrite: a write into the CHR region whose
        // slot currently maps one of the magic banks re-arms the protection.
        if (addr & 0x2000) == 0 {
            match self.chr[usize::from((addr >> 10) & 7)] {
                0x88 => {
                    self.mask = 0xFC;
                    self.compare = 0x4C;
                }
                0xC2 => {
                    self.mask = 0xFE;
                    self.compare = 0x7C;
                }
                0xC8 => {
                    self.mask = 0xFE;
                    self.compare = 0x04;
                }
                _ => {}
            }
        }
        let addr = addr & 0x1FFF;
        let slot = usize::from(addr >> 10);
        if self.is_chr_ram_slot(slot) {
            self.chr_ram[usize::from(addr & 0x1FFF)] = value;
        } else {
            write_chr_page(cart, 0, 8192, addr, value);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        for x in self.chr {
            w.write_u16(x);
        }
        w.write_u8(self.mirroring);
        w.write_u8(self.misc);
        w.write_u8(self.mask);
        w.write_u8(self.compare);
        w.write_bytes(&self.chr_ram);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_mode);
        w.write_u8(self.irq_count);
        w.write_i16(self.irq_cycles);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        for x in &mut self.chr {
            *x = r.read_u16()?;
        }
        self.mirroring = r.read_u8()?;
        self.misc = r.read_u8()?;
        self.mask = r.read_u8()?;
        self.compare = r.read_u8()?;
        r.read_into(&mut self.chr_ram)?;
        self.irq_latch = r.read_u8()?;
        self.irq_mode = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_cycles = r.read_i16()?;
        self.irq_asserted = r.read_bool()?;
        self.update_mirror(cart);
        Ok(())
    }
}
