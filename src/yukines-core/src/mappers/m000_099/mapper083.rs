//! Mapper 83 — Yoko VRC-style board (`83_264.c`).
//!
//! INES 1.0 ROMs are
//! classified by size (512 KiB CHR -> submapper 1, 1 MiB PRG -> 2 with 32 KiB
//! WRAM, 512 KiB PRG -> 3); NES 2.0 headers use the declared submapper. The
//! counter lives in `reg[2..3]` and counts up or down depending on `$A001.6`.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

fn chr_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.chr.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.chr.get(index).copied().unwrap_or(0)
}

/// Mapper 83.
pub struct Mapper083 {
    reg: [u8; 16],
    scratch: [u8; 4],
    wram: Vec<u8>,
    flags: u8,
    pad: u8,
    submapper: u8,
    force_pad_one: bool,
    irq_asserted: bool,
}

impl Mapper083 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper083 {
        let submapper = if cart.nes2 {
            cart.submapper
        } else {
            // iNES 1.0 heuristics
            if cart.chr_rom_size == 512 * 1024 {
                1
            } else if cart.prg.len() == 1024 * 1024 {
                2
            } else if cart.prg.len() == 512 * 1024 {
                3
            } else {
                0
            }
        };
        let force_pad_one = matches!(cart.rom_crc32, 0x3903_73DA | 0x797E_B9FB);
        let wram = if submapper == 2 {
            vec![0u8; 32768]
        } else {
            Vec::new()
        };
        Mapper083 {
            reg: [0; 16],
            scratch: [0; 4],
            wram,
            flags: 0,
            pad: u8::from(force_pad_one),
            submapper,
            force_pad_one,
            irq_asserted: false,
        }
    }

    fn prg_and(&self) -> i32 {
        if self.submapper == 3 {
            0x0F
        } else {
            0x1F
        }
    }

    fn sync(&self, cart: &mut CartData) {
        cart.mirroring = match self.reg[1] & 3 {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }

    fn chr_bank(&self, addr: u16) -> i32 {
        let idx = usize::from((addr >> 10) & 0xF);
        match self.submapper {
            1 => {
                // 2KB banks: $0000/$0800/$1000/$1800 -> reg[8],[9],[14],[15]
                let bank2 = match addr >> 11 {
                    0 => i32::from(self.reg[8]),
                    1 => i32::from(self.reg[9]),
                    2 => i32::from(self.reg[14]),
                    _ => i32::from(self.reg[15]),
                };
                (bank2 << 1) | (i32::from(idx as u16 & 1))
            }
            2 => (i32::from(self.reg[0] & 0x30) << 4) | i32::from(self.reg[8 | idx]),
            3 => (i32::from(self.reg[0] & 0xC0) << 2) | i32::from(self.reg[8 | idx]),
            _ => i32::from(self.reg[8 | idx]),
        }
    }

    fn clock_counter(&mut self) {
        let mut counter = i32::from(self.reg[2]) | (i32::from(self.reg[3]) << 8);
        if (self.flags & 0x80) != 0 && counter != 0 {
            counter = if (self.reg[1] & 0x40) != 0 {
                counter - 1
            } else {
                counter + 1
            };
            if counter == 0 {
                self.irq_asserted = true;
                self.flags &= 0x7F;
            }
        }
        self.reg[2] = (counter & 0xFF) as u8;
        self.reg[3] = ((counter >> 8) & 0xFF) as u8;
    }

    fn power_on_board(&mut self, cart: &mut CartData) {
        self.reg = [0; 16];
        self.scratch = [0; 4];
        self.flags = 0;
        self.pad = u8::from(self.force_pad_one);
        self.irq_asserted = false;

        // Power-on mapping used by the Yoko ASIC: four consecutive fixed PRG
        // pages and an identity CHR map until the game programs it.
        self.reg[1] = 0x10;
        self.reg[4] = 0xFC;
        self.reg[5] = 0xFD;
        self.reg[6] = 0xFE;
        self.reg[7] = 0xFF;
        for i in 0..8 {
            self.reg[8 + i] = i as u8;
        }
        self.sync(cart);
    }
}

impl Mapper for Mapper083 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power_on_board(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reg = [0; 16];
        self.flags = 0;
        if !self.force_pad_one {
            self.pad = self.pad.wrapping_add(1);
        }
        self.irq_asserted = false;
        self.sync(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.submapper == 2 {
            if !self.wram.is_empty() {
                let banks = i32::max(1, self.wram.len() as i32 / 8192);
                let bank = i32::from(self.reg[0] >> 6).rem_euclid(banks);
                return self.wram[(bank * 8192) as usize | usize::from(addr & 0x1FFF)];
            }
        } else if (self.reg[1] & 0x20) == 0 {
            return 0xFF; // open bus
        }
        // PRG at $6000-$7FFF (bank reg[7])
        prg_page(cart, i32::from(self.reg[7]), 8192, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.submapper == 2 && !self.wram.is_empty() {
            let banks = i32::max(1, self.wram.len() as i32 / 8192);
            let bank = i32::from(self.reg[0] >> 6).rem_euclid(banks);
            let index = (bank * 8192) as usize | usize::from(addr & 0x1FFF);
            if index < self.wram.len() {
                self.wram[index] = value;
            }
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // readPadScratch: bit 8 selects the scratch registers, else the DIP pad
        if (addr & 0x100) != 0 {
            self.scratch[usize::from(addr & 3)]
        } else {
            self.pad
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.scratch[usize::from(addr & 3)] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.reg[1] & 0x18 {
            0x00 => {
                let prg_and = self.prg_and();
                if addr < 0xC000 {
                    return prg_page(cart, i32::from(self.reg[0]), 16384, addr);
                }
                prg_page(cart, i32::from(self.reg[0]) | (prg_and >> 1), 16384, addr)
            }
            0x08 => {
                let bank = i32::from(self.reg[0] & !1) | i32::from(u8::from(addr >= 0xC000));
                prg_page(cart, bank, 16384, addr)
            }
            _ => {
                let prg_and = self.prg_and();
                let outer = (i32::from(self.reg[0]) << 1) & !prg_and;
                let bank = match addr {
                    a if a < 0xA000 => outer | (i32::from(self.reg[4]) & prg_and),
                    a if a < 0xC000 => outer | (i32::from(self.reg[5]) & prg_and),
                    a if a < 0xE000 => outer | (i32::from(self.reg[6]) & prg_and),
                    _ => outer | (0xFF & prg_and),
                };
                prg_page(cart, bank, 8192, addr)
            }
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match self.reg[1] & 0x18 {
            0x00 => {
                let prg_and = self.prg_and();
                if addr < 0xC000 {
                    return prg_page(cart, i32::from(self.reg[0]), 16384, addr);
                }
                prg_page(cart, i32::from(self.reg[0]) | (prg_and >> 1), 16384, addr)
            }
            0x08 => {
                let bank = i32::from(self.reg[0] & !1) | i32::from(u8::from(addr >= 0xC000));
                prg_page(cart, bank, 16384, addr)
            }
            _ => {
                let prg_and = self.prg_and();
                let outer = (i32::from(self.reg[0]) << 1) & !prg_and;
                let bank = match addr {
                    a if a < 0xA000 => outer | (i32::from(self.reg[4]) & prg_and),
                    a if a < 0xC000 => outer | (i32::from(self.reg[5]) & prg_and),
                    a if a < 0xE000 => outer | (i32::from(self.reg[6]) & prg_and),
                    _ => outer | (0xFF & prg_and),
                };
                prg_page(cart, bank, 8192, addr)
            }
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr & 0x318 {
            0x000 | 0x008 | 0x010 | 0x018 | 0x100 | 0x108 | 0x110 | 0x118 => {
                self.reg[usize::from((addr >> 8) & 1)] = value;
                self.sync(cart);
            }
            0x200 | 0x208 | 0x210 | 0x218 => {
                self.reg[usize::from(2 | (addr & 1))] = value;
                if (addr & 1) != 0 {
                    self.flags = (self.flags & !0x80) | (self.reg[1] & 0x80);
                } else {
                    self.irq_asserted = false;
                }
            }
            0x300 | 0x308 => {
                self.reg[usize::from(4 | (addr & 3))] = value;
                self.sync(cart);
            }
            0x310 => {
                self.reg[usize::from(8 | (addr & 7))] = value;
                self.sync(cart);
            }
            _ => self.flags = (self.flags & !0x40) | (value & 0x40),
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.clock_counter();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        chr_page(cart, self.chr_bank(addr), 1024, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let index = (self.chr_bank(addr).rem_euclid(banks) * 1024) as usize | usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_bytes(&self.scratch);
        w.write_u8(self.flags);
        w.write_u8(self.pad);
        w.write_bool(self.irq_asserted);
        if !self.wram.is_empty() {
            w.write_bytes(&self.wram);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.scratch)?;
        self.flags = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        if !self.wram.is_empty() {
            let mut wram = std::mem::take(&mut self.wram);
            r.read_into(&mut wram)?;
            self.wram = wram;
        }
        self.sync(cart);
        Ok(())
    }
}
