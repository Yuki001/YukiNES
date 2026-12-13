//! Shared NES 2.0 J.Y. ASIC core and TC3294/HSK007 MMC3 sub-core.

use crate::error::EmuResult;
use crate::mappers::PpuBusCtx;
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// NES 2.0 J.Y. ASIC board (single cartridge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JyKind {
    M281,
    M282,
    M295,
    M358,
    M386,
    M387,
    M388,
    M397,
    M421,
    /// Mapper 394's J.Y. half (HSK007Reg-driven OR masks).
    M394,
}

impl JyKind {
    /// `allowExtendedMirroring`: 388 is the only board with it disabled.
    pub(crate) fn allow_extended_mirroring(self) -> bool {
        self != JyKind::M388
    }

    /// `(PRG AND, mode[3] -> PRG OR)`.
    pub(crate) fn prg_masks(self, mode3: u8) -> (i32, i32) {
        let m = i32::from(mode3);
        match self {
            JyKind::M281 => (0x1F, m << 5),
            JyKind::M282 => (0x1F, (m << 4) & !0x1F),
            JyKind::M295 => (0x0F, m << 4),
            JyKind::M358 => (0x1F, (m << 4) & !0x1F),
            JyKind::M386 => (0x1F, ((m << 4) & 0x20) | ((m << 3) & 0x40)),
            JyKind::M387 => (0x0F, ((m << 3) & 0x10) | ((m << 2) & 0x20)),
            JyKind::M388 => (0x1F, (m << 3) & 0x60),
            JyKind::M397 => (0x1F, (m << 4) & !0x1F),
            JyKind::M421 => {
                if mode3 & 0x04 != 0 {
                    (0x3F, (m << 4) & !0x3F)
                } else {
                    (0x1F, (m << 4) & !0x1F)
                }
            }
            JyKind::M394 => (0x1F, 0),
        }
    }

    /// `(CHR/nametable AND, OR)`.
    pub(crate) fn chr_masks(self, mode3: u8) -> (i32, i32) {
        let m = i32::from(mode3);
        let wide = mode3 & 0x20 != 0;
        match self {
            JyKind::M281 => (0xFF, m << 8),
            JyKind::M282 => {
                if wide {
                    (0x1FF, (m << 6) & 0x600)
                } else {
                    (0x0FF, ((m << 8) & 0x100) | ((m << 6) & 0x600))
                }
            }
            JyKind::M358 => {
                if wide {
                    (0x1FF, (m << 7) & 0x600)
                } else {
                    (0x0FF, ((m << 8) & 0x100) | ((m << 7) & 0x600))
                }
            }
            JyKind::M295 => (0x7F, m << 7),
            JyKind::M386 => {
                if wide {
                    (0x1FF, (m << 7) & 0x600)
                } else {
                    (0x0FF, ((m << 8) & 0x100) | ((m << 7) & 0x600))
                }
            }
            JyKind::M387 => {
                if wide {
                    (0x1FF, (m << 7) & 0x600)
                } else {
                    (0x0FF, ((m << 8) & 0x100) | ((m << 7) & 0x600))
                }
            }
            JyKind::M388 => {
                if wide {
                    (0x1FF, (m << 8) & 0x200)
                } else {
                    (0x0FF, ((m << 8) & 0x100) | ((m << 8) & 0x200))
                }
            }
            JyKind::M397 => (0x7F, m << 7),
            JyKind::M421 => (0x1FF, (m << 8) & 0x300),
            JyKind::M394 => (0xFF, 0),
        }
    }
}

/// `$6000-$7FFF` mapping of a J.Y. board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LowWindow {
    /// No chip drives the CPU data lines.
    Unmapped,
    /// A PRG-ROM 8 KiB page supplied by the outer register.
    Rom(u32),
    /// The board's WRAM window.
    Wram,
}

/// Shared J.Y. ASIC state.
pub struct JyCore {
    pub(crate) kind: JyKind,
    pub(crate) mode: [u8; 4],
    pub(crate) prg: [u8; 4],
    pub(crate) chr: [u16; 8],
    pub(crate) nt: [u16; 4],
    pub(crate) latch: [u8; 2],
    pub(crate) mul: [u8; 2],
    pub(crate) adder: u8,
    pub(crate) test: u8,
    pub(crate) dip: u8,
    // IRQ
    pub(crate) irq_control: u8,
    pub(crate) irq_enabled: u8,
    pub(crate) irq_prescaler: u8,
    pub(crate) irq_counter: u8,
    pub(crate) irq_xor: u8,
    pub(crate) asserted: bool,
    pub(crate) last_ppu_address: i32,
    pub(crate) last_scanline: i32,
    // windows
    pub(crate) prg8: [u32; 4],
    /// The low socket is selected by D7 of the mode register.
    pub(crate) low: LowWindow,
    pub(crate) chr1k: [u32; 8],
    pub(crate) chr_writable: bool,
    pub(crate) nt_ram: Vec<u8>,
    pub(crate) nt_rom: [bool; 4],
    pub(crate) nt_rom_bank: [u32; 4],
    pub(crate) extended_nt: bool,
    pub(crate) wram_size: usize,
}

impl JyCore {
    pub(crate) fn new(kind: JyKind, cart: &mut CartData) -> JyCore {
        let wram_size = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else if cart.mapper_number == 35 {
            8192
        } else {
            0
        };
        let mut core = JyCore {
            kind,
            mode: [0; 4],
            prg: [0; 4],
            chr: [0; 8],
            nt: [0; 4],
            latch: [0, 4],
            mul: [0; 2],
            adder: 0,
            test: 0,
            dip: 0,
            irq_control: 0,
            irq_enabled: 0,
            irq_prescaler: 0,
            irq_counter: 0,
            irq_xor: 0,
            asserted: false,
            last_ppu_address: 0,
            last_scanline: -2,
            prg8: [0; 4],
            low: LowWindow::Unmapped,
            chr1k: [0; 8],
            chr_writable: true,
            nt_ram: vec![0u8; 2048],
            nt_rom: [false; 4],
            nt_rom_bank: [0; 4],
            extended_nt: false,
            wram_size,
        };
        core.sync(cart);
        core
    }

    pub(crate) fn rev(val: u8) -> u8 {
        ((val << 6) & 0x40)
            | ((val << 4) & 0x20)
            | ((val << 2) & 0x10)
            | (val & 0x08)
            | ((val >> 2) & 0x04)
            | ((val >> 4) & 0x02)
            | ((val >> 6) & 0x01)
    }

    /// Board `sync()`: derives every window from the current registers.
    pub(crate) fn sync(&mut self, cart: &mut CartData) {
        let (prg_and, prg_or) = self.kind.prg_masks(self.mode[3]);
        let (chr_and, chr_or) = self.kind.chr_masks(self.mode[3]);
        self.sync_windows(cart, prg_and, prg_or, chr_and, chr_or);
    }

    pub(crate) fn sync_windows(
        &mut self,
        cart: &mut CartData,
        prg_and: i32,
        prg_or: i32,
        chr_and: i32,
        chr_or: i32,
    ) {
        let prg_last = if self.mode[0] & 0x04 != 0 {
            self.prg[3]
        } else {
            0xFF
        };
        let prg6000 = match self.mode[0] & 0x03 {
            0 => {
                let bank = (i32::from(prg_last) & (prg_and >> 2)) | (prg_or >> 2);
                self.set_prg32(cart, bank);
                self.prg[3].wrapping_shl(2) | 3
            }
            1 => {
                self.set_prg16(
                    cart,
                    0x8000,
                    (i32::from(self.prg[1]) & (prg_and >> 1)) | (prg_or >> 1),
                );
                self.set_prg16(
                    cart,
                    0xC000,
                    (i32::from(prg_last) & (prg_and >> 1)) | (prg_or >> 1),
                );
                self.prg[3].wrapping_shl(1) | 1
            }
            2 => {
                self.set_prg8(
                    cart,
                    0x8000,
                    (i32::from(self.prg[0]) & prg_and) | prg_or,
                );
                self.set_prg8(
                    cart,
                    0xA000,
                    (i32::from(self.prg[1]) & prg_and) | prg_or,
                );
                self.set_prg8(
                    cart,
                    0xC000,
                    (i32::from(self.prg[2]) & prg_and) | prg_or,
                );
                self.set_prg8(
                    cart,
                    0xE000,
                    (i32::from(prg_last) & prg_and) | prg_or,
                );
                self.prg[3]
            }
            _ => {
                self.set_prg8(
                    cart,
                    0x8000,
                    (i32::from(Self::rev(self.prg[0])) & prg_and) | prg_or,
                );
                self.set_prg8(
                    cart,
                    0xA000,
                    (i32::from(Self::rev(self.prg[1])) & prg_and) | prg_or,
                );
                self.set_prg8(
                    cart,
                    0xC000,
                    (i32::from(Self::rev(self.prg[2])) & prg_and) | prg_or,
                );
                self.set_prg8(
                    cart,
                    0xE000,
                    (i32::from(Self::rev(prg_last)) & prg_and) | prg_or,
                );
                Self::rev(self.prg[3])
            }
        };
        // Clearing D7 disconnects PRG even when there is no WRAM chip.
        self.low = if self.mode[0] & 0x80 != 0 {
            LowWindow::Rom(((i32::from(prg6000) & prg_and) | prg_or) as u32)
        } else if self.wram_size > 0 {
            LowWindow::Wram
        } else {
            LowWindow::Unmapped
        };

        // CHR windows.
        if self.mode[3] & 0x80 != 0 && (self.mode[0] & 0x18) == 0x08 {
            let mut bank = 0usize;
            while bank < 8 {
                let index = usize::from(self.latch[bank / 4] & 2) | bank;
                let value = (i32::from(self.chr[index]) & (chr_and >> 2)) | (chr_or >> 2);
                self.set_chr4(cart, 0x400 * bank as u16, value);
                bank += 4;
            }
        } else {
            match self.mode[0] & 0x18 {
                0x00 => {
                    let value = (i32::from(self.chr[0]) & (chr_and >> 3)) | (chr_or >> 3);
                    self.set_chr8(cart, value);
                }
                0x08 => {
                    for bank in (0..8).step_by(4) {
                        let value = (i32::from(self.chr[bank]) & (chr_and >> 2)) | (chr_or >> 2);
                        self.set_chr4(cart, 0x400 * bank as u16, value);
                    }
                }
                0x10 => {
                    for bank in (0..8).step_by(2) {
                        let value = (i32::from(self.chr[bank]) & (chr_and >> 1)) | (chr_or >> 1);
                        self.set_chr2(cart, 0x400 * bank as u16, value);
                    }
                }
                _ => {
                    for bank in 0..8 {
                        let value = (i32::from(self.chr[bank]) & chr_and) | chr_or;
                        self.set_chr1(cart, 0x400 * bank as u16, value);
                    }
                }
            }
        }
        self.chr_writable = self.mode[2] & 0x40 != 0;

        // Nametables: one 2 KiB CIRAM addressed either by the extended
        // per-page registers or by the regular mirroring mode.
        self.extended_nt = self.mode[0] & 0x20 != 0 || self.mode[1] & 0x08 != 0;
        self.nt_rom = [false; 4];
        if self.extended_nt {
            let pages = [
                (self.nt[0] & 1) as u8,
                (self.nt[1] & 1) as u8,
                (self.nt[2] & 1) as u8,
                (self.nt[3] & 1) as u8,
            ];
            cart.mirroring = mirroring_from_pages(pages);
            self.nt_rom = [false; 4];
            if self.mode[0] & 0x20 != 0 {
                for bank in 0..4 {
                    let vrom = ((self.nt[bank] & 0x80) != 0)
                        ^ ((self.mode[2] & 0x80) != 0)
                        || (self.mode[0] & 0x40) != 0;
                    if vrom {
                        self.nt_rom[bank] = true;
                        self.nt_rom_bank[bank] = ((i32::from(self.nt[bank]) & chr_and) | chr_or)
                            .rem_euclid(i32::max(1, cart.chr.len() as i32 / 1024))
                            as u32;
                    }
                }
            }
        } else {
            cart.mirroring = match self.mode[1] & 0x03 {
                0 => Mirroring::Vertical,
                1 => Mirroring::Horizontal,
                2 => Mirroring::SingleLow,
                _ => Mirroring::SingleHigh,
            };
        }
    }

    /// Physical CIRAM page (0/1) for nametable `page` (`$2000`, `$2400`, ...).
    pub(crate) fn nt_page(&self, page: usize) -> usize {
        if self.extended_nt {
            return usize::from(self.nt[page] & 1);
        }
        let layout = match self.mode[1] & 0x03 {
            0 => [0usize, 1, 0, 1],
            1 => [0, 0, 1, 1],
            2 => [0, 0, 0, 0],
            _ => [1, 1, 1, 1],
        };
        layout[page]
    }

    pub(crate) fn set_prg8(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
        self.prg8[usize::from((addr - 0x8000) >> 13)] = bank.rem_euclid(banks) as u32;
    }

    pub(crate) fn set_prg16(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
        let first = (bank.rem_euclid(i32::max(1, cart.prg_bank_count(16384) as i32)) * 2) % banks;
        let index = usize::from((addr - 0x8000) >> 13);
        self.prg8[index] = first as u32;
        self.prg8[index + 1] = ((first + 1) % banks) as u32;
    }

    pub(crate) fn set_prg32(&mut self, cart: &CartData, bank: i32) {
        let banks = i32::max(1, cart.prg_bank_count(8192) as i32);
        let first = (bank.rem_euclid(i32::max(1, cart.prg_bank_count(32768) as i32)) * 4) % banks;
        for (index, slot) in self.prg8.iter_mut().enumerate() {
            *slot = ((first + index as i32) % banks) as u32;
        }
    }

    pub(crate) fn set_chr1(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr_bank_count(1024) as i32);
        self.chr1k[usize::from(addr >> 10)] = bank.rem_euclid(banks) as u32;
    }

    pub(crate) fn set_chr2(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr_bank_count(1024) as i32);
        let first = (bank.rem_euclid(i32::max(1, cart.chr_bank_count(2048) as i32)) * 2) % banks;
        let index = usize::from(addr >> 10);
        self.chr1k[index] = first as u32;
        self.chr1k[index + 1] = ((first + 1) % banks) as u32;
    }

    pub(crate) fn set_chr4(&mut self, cart: &CartData, addr: u16, bank: i32) {
        let banks = i32::max(1, cart.chr_bank_count(1024) as i32);
        let first = (bank.rem_euclid(i32::max(1, cart.chr_bank_count(4096) as i32)) * 4) % banks;
        let index = usize::from(addr >> 10);
        for offset in 0..4 {
            self.chr1k[index + offset] = ((first + offset as i32) % banks) as u32;
        }
    }

    pub(crate) fn set_chr8(&mut self, cart: &CartData, bank: i32) {
        let banks = i32::max(1, cart.chr_bank_count(1024) as i32);
        let first = (bank.rem_euclid(i32::max(1, cart.chr_bank_count(8192) as i32)) * 8) % banks;
        for (index, slot) in self.chr1k.iter_mut().enumerate() {
            *slot = ((first + index as i32) % banks) as u32;
        }
    }

    pub(crate) fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let page = self.prg8[usize::from((addr >> 13) - 4)] as usize;
        cart.prg
            .get(page * 8192 + usize::from(addr & 0x1FFF))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        if cart.chr.is_empty() {
            return 0;
        }
        let addr = addr & 0x1FFF;
        let page = self.chr1k[usize::from(addr >> 10)] as usize;
        cart.chr
            .get(page * 1024 + usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    /// `writeIRQ` (`$C000-$CFFF`).
    pub(crate) fn write_irq(&mut self, addr: u16, value: u8) {
        match addr & 7 {
            0 => {
                self.irq_enabled = u8::from(value & 1 != 0);
                if self.irq_enabled == 0 {
                    self.irq_prescaler = 0;
                    self.asserted = false;
                }
            }
            1 => self.irq_control = value,
            2 => {
                self.irq_enabled = 0;
                self.irq_prescaler = 0;
                self.asserted = false;
            }
            3 => self.irq_enabled = 1,
            4 => self.irq_prescaler = value ^ self.irq_xor,
            5 => self.irq_counter = value ^ self.irq_xor,
            6 => self.irq_xor = value,
            _ => {}
        }
    }

    pub(crate) fn clock_irq(&mut self) {
        if self.irq_enabled == 0 {
            return;
        }
        let mask = if self.irq_control & 0x04 != 0 {
            0x07u8
        } else {
            0xFFu8
        };
        match self.irq_control & 0xC0 {
            0x40 => {
                let new = self.irq_prescaler.wrapping_add(1) & mask;
                self.irq_prescaler = (self.irq_prescaler & !mask) | new;
                if new == 0 {
                    let counter = if self.irq_control & 0x08 != 0 {
                        self.irq_counter
                    } else {
                        self.irq_counter = self.irq_counter.wrapping_add(1);
                        self.irq_counter
                    };
                    if counter == 0 {
                        self.asserted = true;
                    }
                }
            }
            0x80 => {
                let new = self.irq_prescaler.wrapping_sub(1) & mask;
                self.irq_prescaler = (self.irq_prescaler & !mask) | new;
                if new == mask {
                    let counter = if self.irq_control & 0x08 != 0 {
                        self.irq_counter
                    } else {
                        self.irq_counter = self.irq_counter.wrapping_sub(1);
                        self.irq_counter
                    };
                    if counter == 0xFF {
                        self.asserted = true;
                    }
                }
            }
            _ => {}
        }
    }

    /// `writeALU` (`$5000-$5FFF`).
    pub(crate) fn write_alu(&mut self, addr: u16, value: u8) {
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

    /// `readALU_DIP`: open bus everywhere else.
    pub(crate) fn read_alu_dip(&self, addr: u16, open_bus: u8) -> u8 {
        if addr & 0x3FF == 0 && addr != 0x5800 {
            return self.dip | (open_bus & 0x3F);
        }
        if addr & 0x800 != 0 {
            match addr & 3 {
                0 => return self.mul[0].wrapping_mul(self.mul[1]),
                1 => {
                    return ((u16::from(self.mul[0]) * u16::from(self.mul[1])) >> 8) as u8;
                }
                2 => return self.adder,
                _ => return self.test,
            }
        }
        open_bus
    }

    /// Read the low PRG page, WRAM or floating data bus.
    pub(crate) fn read_low(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        match self.low {
            // The low window shares the same physical PRG address lines as
            // the four high slots. Outer bits beyond the ROM are not decoded.
            LowWindow::Rom(page) => cart.read_prg_bank(page as i32, 8192, usize::from(addr)),
            LowWindow::Wram => {
                let index = usize::from(addr & 0x1FFF) % self.wram_size.max(1);
                cart.wram.get(index).copied().unwrap_or(0)
            }
            LowWindow::Unmapped => open_bus,
        }
    }

    pub(crate) fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.low != LowWindow::Wram || self.wram_size == 0 {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram_size;
        if let Some(slot) = cart.wram.get_mut(index) {
            *slot = value;
        }
    }

    /// /RD pulses on each CHR and nametable read, even at a repeated address.
    pub(crate) fn ppu_read_clock(&mut self) {
        if self.irq_control & 3 == 2 {
            self.clock_irq();
        }
    }

    /// Source 1 counts rising edges on the pattern address bus. Blanking
    /// can stop the fetches entirely while the CPU changes the IRQ bank.
    pub(crate) fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        let addr = i32::from(addr_bus);
        if self.irq_control & 3 == 1 && self.last_ppu_address & 0x1000 == 0 && addr & 0x1000 != 0 {
            self.clock_irq();
        }
        if self.mode[3] & 0x80 != 0
            && (self.mode[0] & 0x18) == 0x08
            && (addr_bus & 0x2FF0 == 0x0FD0 || addr_bus & 0x2FF0 == 0x0FE0)
        {
            let index = usize::from((addr_bus >> 12) & 1);
            self.latch[index] = ((addr_bus >> 10) & 4) as u8 | ((addr_bus >> 4) & 2) as u8;
            self.sync(cart);
        }
        self.last_ppu_address = addr;
        self.last_scanline = ctx.scanline;
    }

    /// Reset the two automatic CHR latches without losing the bank registers.
    pub(crate) fn reset(&mut self) {
        self.asserted = false;
        self.latch = [0, 4];
        self.dip = self.dip.wrapping_add(0x40) & 0xC0;
    }

    /// `JYASIC_power`: clear everything.
    pub(crate) fn power(&mut self, cart: &mut CartData) {
        self.mode = [0; 4];
        self.prg = [0; 4];
        self.chr = [0; 8];
        self.nt = [0; 4];
        self.latch = [0, 4];
        self.mul = [0; 2];
        self.adder = 0;
        self.test = 0;
        self.dip = 0;
        self.irq_control = 0;
        self.irq_enabled = 0;
        self.irq_prescaler = 0;
        self.irq_counter = 0;
        self.irq_xor = 0;
        self.asserted = false;
        self.last_ppu_address = 0;
        self.last_scanline = -2;
        self.sync(cart);
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.mode);
        w.write_bytes(&self.prg);
        for bank in self.chr {
            w.write_u16(bank);
        }
        for bank in self.nt {
            w.write_u16(bank);
        }
        w.write_bytes(&self.latch);
        w.write_bytes(&self.mul);
        w.write_u8(self.adder);
        w.write_u8(self.test);
        w.write_u8(self.dip);
        w.write_u8(self.irq_control);
        w.write_u8(self.irq_enabled);
        w.write_u8(self.irq_prescaler);
        w.write_u8(self.irq_counter);
        w.write_u8(self.irq_xor);
        w.write_bool(self.asserted);
        w.write_i32(self.last_ppu_address);
        w.write_i32(self.last_scanline);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.mode)?;
        r.read_into(&mut self.prg)?;
        for bank in &mut self.chr {
            *bank = r.read_u16()?;
        }
        for bank in &mut self.nt {
            *bank = r.read_u16()?;
        }
        r.read_into(&mut self.latch)?;
        r.read_into(&mut self.mul)?;
        self.adder = r.read_u8()?;
        self.test = r.read_u8()?;
        self.dip = r.read_u8()?;
        self.irq_control = r.read_u8()?;
        self.irq_enabled = r.read_u8()?;
        self.irq_prescaler = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_xor = r.read_u8()?;
        self.asserted = r.read_bool()?;
        self.last_ppu_address = r.read_i32()?;
        self.last_scanline = r.read_i32()?;
        Ok(())
    }
}


/// Legacy MMC3 register/IRQ state (type `AX5202P`).
pub struct W2Mmc3Core {
    pub(crate) reg: [u8; 8],
    pub(crate) cmd: u8,
    pub(crate) mirroring: u8,
    pub(crate) wram_control: u8,
    pub(crate) irq_latch: u8,
    pub(crate) irq_counter: u8,
    pub(crate) irq_reload: bool,
    pub(crate) irq_enable: bool,
    pub(crate) asserted: bool,
}

impl W2Mmc3Core {
    pub(crate) fn new() -> W2Mmc3Core {
        W2Mmc3Core {
            reg: [0, 2, 4, 5, 6, 7, 0, 1],
            cmd: 0,
            mirroring: 0,
            wram_control: 0,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enable: false,
            asserted: false,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.reg = [0, 2, 4, 5, 6, 7, 0, 1];
        self.cmd = 0;
        self.mirroring = 0;
        self.wram_control = 0;
        self.irq_latch = 0;
        self.irq_counter = 0;
        self.irq_reload = false;
        self.irq_enable = false;
        self.asserted = false;
    }

    pub(crate) fn get_prg_bank(&self, bank: u8) -> i32 {
        let mut bank = bank & 3;
        if self.cmd & 0x40 != 0 && bank & 1 == 0 {
            bank ^= 2;
        }
        if bank & 2 != 0 {
            i32::from(0xFE | (bank & 1))
        } else {
            i32::from(self.reg[usize::from(6 | (bank & 1))])
        }
    }

    pub(crate) fn get_chr_bank(&self, bank: u8) -> i32 {
        let mut bank = bank & 7;
        if self.cmd & 0x80 != 0 {
            bank ^= 4;
        }
        if bank & 4 != 0 {
            i32::from(self.reg[usize::from(bank - 2)])
        } else {
            i32::from((self.reg[usize::from(bank >> 1)] & !1) | (bank & 1))
        }
    }

    pub(crate) fn clock(&mut self) {
        let previous = self.irq_counter;
        if self.irq_reload || self.irq_counter == 0 {
            self.irq_counter = self.irq_latch;
        } else {
            self.irq_counter -= 1;
        }
        if self.irq_counter == 0 && self.irq_enable {
            self.asserted = true;
        }
        let _ = previous;
        self.irq_reload = false;
    }

    pub(crate) fn write(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.cmd = value,
            0x8001 => self.reg[usize::from(self.cmd & 7)] = value,
            0xA000 => self.mirroring = value,
            0xA001 => self.wram_control = value,
            0xC000 => self.irq_latch = value,
            0xC001 => {
                self.irq_reload = true;
                self.irq_counter = 0;
            }
            0xE000 => {
                self.asserted = false;
                self.irq_enable = false;
            }
            _ => self.irq_enable = true,
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_u8(self.cmd);
        w.write_u8(self.mirroring);
        w.write_u8(self.wram_control);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_counter);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enable);
        w.write_bool(self.asserted);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.cmd = r.read_u8()?;
        self.mirroring = r.read_u8()?;
        self.wram_control = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enable = r.read_bool()?;
        self.asserted = r.read_bool()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Mapper 356 — TC3294 (MMC3 + four extension registers + CHR-RAM chip)
// ---------------------------------------------------------------------------

pub(crate) fn mirroring_from_pages(pages: [u8; 4]) -> Mirroring {
    match pages {
        [0, 1, 0, 1] => Mirroring::Vertical,
        [0, 0, 1, 1] => Mirroring::Horizontal,
        [0, 0, 0, 0] => Mirroring::SingleLow,
        [1, 1, 1, 1] => Mirroring::SingleHigh,
        _ => Mirroring::FourScreen,
    }
}
