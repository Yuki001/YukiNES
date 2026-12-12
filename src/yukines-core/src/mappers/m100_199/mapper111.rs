//! Mapper 111 — Cheapocabra (Memblers homebrew flash cart).
//!
//! ROMs without
//! CHR RAM are treated as the legacy MMC1-style boards (`legacy_mmc1`); battery
//! carts additionally expose a 512 KiB AMD-style flash chip that honours the
//! AA/55 unlock sequence, byte program, chip erase and 4 KiB sector erase.
//!
//! The non-legacy board owns 32 KiB of CHR/nametable RAM, because bit 5 of the
//! `$5000`/`$7000` register selects the 8 KiB pattern page and the nametable
//! window at `$2000`+.

use crate::error::EmuResult;
use crate::mappers::common::flash_overlay::FlashImage;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg_page(cart: &CartData, page: i32, size: usize, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / size as i32);
    let index = (page.rem_euclid(banks) * size as i32) as usize | usize::from(addr & (size as u16 - 1));
    cart.prg.get(index).copied().unwrap_or(0)
}

const FLASH_MODE_READY: u8 = 0;
const FLASH_MODE_COMMAND: u8 = 1;
const FLASH_MODE_BYTE_WRITE: u8 = 2;
const FLASH_MODE_ERASE: u8 = 3;

/// Mapper 111.
pub struct Mapper111 {
    reg: u8,
    legacy_mmc1: bool,
    mmc1_reg: [u8; 4],
    chr_ram: Vec<u8>,
    flash: bool,
    flash_rom: FlashImage,
    flash_mode: u8,
    flash_sequence: u8,
    flash_id: bool,
}

impl Mapper111 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper111 {
        let legacy_mmc1 = !cart.chr_is_ram;
        let flash = cart.battery;
        let mut flash_rom = if flash {
            vec![0u8; 512 * 1024]
        } else {
            Vec::new()
        };
        if flash {
            let prg_size = cart.prg.len().max(1);
            for (w, byte) in flash_rom.iter_mut().enumerate() {
                *byte = cart.prg.get(w % prg_size).copied().unwrap_or(0);
            }
        }
        let board = Mapper111 {
            reg: 0xFF,
            legacy_mmc1,
            mmc1_reg: [0x0C, 0, 0, 0],
            chr_ram: vec![0u8; 32 * 1024],
            flash,
            flash_rom: FlashImage::new(flash_rom, cart.rom_crc32),
            flash_mode: 0,
            flash_sequence: 0,
            flash_id: false,
        };
        if legacy_mmc1 {
            board.apply_legacy_mirroring(cart);
        }
        board
    }

    fn apply_legacy_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = match self.mmc1_reg[0] & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }

    fn nt_index(&self, addr: u16) -> usize {
        let page = if (self.reg & 0x20) != 0 { 8192 } else { 0 };
        16 * 1024 + page + (usize::from(addr >> 10) & 3) * 1024
    }

    fn flash_write(&mut self, addr: u16, value: u8) {
        let flash_addr = (i32::from(self.reg & 0x0F) << 15) as usize | usize::from(addr & 0x7FFF);
        let command_addr = flash_addr & 0x7FFF;
        match self.flash_mode {
            FLASH_MODE_READY => {
                if command_addr == 0x5555 && value == 0xAA {
                    self.flash_mode = FLASH_MODE_COMMAND;
                    self.flash_sequence = 0;
                } else if value == 0xF0 {
                    self.flash_id = false;
                }
            }
            FLASH_MODE_COMMAND => {
                if self.flash_sequence == 0 {
                    if command_addr == 0x2AAA && value == 0x55 {
                        self.flash_sequence = 1;
                    } else {
                        self.flash_mode = FLASH_MODE_READY;
                    }
                } else if self.flash_sequence == 1 {
                    self.flash_mode = FLASH_MODE_READY;
                    if command_addr == 0x5555 {
                        self.flash_sequence = 0;
                        match value {
                            0xA0 => self.flash_mode = FLASH_MODE_BYTE_WRITE,
                            0x80 => self.flash_mode = FLASH_MODE_ERASE,
                            0x90 => self.flash_id = true,
                            0xF0 => self.flash_id = false,
                            _ => {}
                        }
                    }
                }
            }
            FLASH_MODE_BYTE_WRITE => {
                if flash_addr < self.flash_rom.len() {
                    self.flash_rom.write(flash_addr, self.flash_rom.read(flash_addr) & value);
                }
                self.flash_mode = FLASH_MODE_READY;
            }
            _ => {
                if self.flash_sequence == 0 {
                    if command_addr == 0x5555 && value == 0xAA {
                        self.flash_sequence = 1;
                    } else {
                        self.flash_mode = FLASH_MODE_READY;
                    }
                } else if self.flash_sequence == 1 {
                    if command_addr == 0x2AAA && value == 0x55 {
                        self.flash_sequence = 2;
                    } else {
                        self.flash_mode = FLASH_MODE_READY;
                    }
                } else if self.flash_sequence == 2 {
                    if command_addr == 0x5555 && value == 0x10 {
                        // chip erase
                        self.flash_rom.erase(0, self.flash_rom.len());
                    } else if value == 0x30 {
                        // 4KB sector erase
                        let sector = flash_addr & 0x7F000;
                        let end = (sector + 4096).min(self.flash_rom.len());
                        if sector < end {
                            self.flash_rom.erase(sector, end);
                        }
                    }
                    self.flash_mode = FLASH_MODE_READY;
                }
            }
        }
    }
}

impl Mapper for Mapper111 {
    fn handles_nametables(&self) -> bool {
        !self.legacy_mmc1
    }

    fn wram_enabled(&self) -> bool {
        self.legacy_mmc1
    }

    fn has_exp_reads(&self) -> bool {
        !self.legacy_mmc1
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.legacy_mmc1 {
            let control = i32::from(self.mmc1_reg[0]);
            let slot = i32::from(u8::from(addr >= 0xC000));
            let bank = i32::from(self.mmc1_reg[3]);
            let mapped = if (control & 0x08) != 0 {
                if (control & 0x04) != 0 {
                    bank | (slot * 0x0F)
                } else {
                    bank & (slot * 0x0F)
                }
            } else {
                (bank & !1) | slot
            };
            return prg_page(cart, mapped & 0x0F, 16384, addr);
        }

        // flash software-ID mode returns the chip ID at the low addresses
        if self.flash && self.flash_id {
            return match addr & 0x1FF {
                0 => 0xBF,
                1 => 0xB7,
                _ => 0xFF,
            };
        }
        if self.flash {
            let banks = i32::max(1, self.flash_rom.len() as i32 / 32768);
            let index = (i32::from(self.reg & 0x0F).rem_euclid(banks) * 32768) as usize
                | usize::from(addr & 0x7FFF);
            return self.flash_rom.read(index);
        }
        prg_page(cart, i32::from(self.reg & 0x0F), 32768, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.legacy_mmc1 {
            let control = i32::from(self.mmc1_reg[0]);
            let slot = i32::from(u8::from(addr >= 0xC000));
            let bank = i32::from(self.mmc1_reg[3]);
            let mapped = if (control & 0x08) != 0 {
                if (control & 0x04) != 0 {
                    bank | (slot * 0x0F)
                } else {
                    bank & (slot * 0x0F)
                }
            } else {
                (bank & !1) | slot
            };
            return prg_page(cart, mapped & 0x0F, 16384, addr);
        }
        if self.flash && self.flash_id {
            return match addr & 0x1FF {
                0 => 0xBF,
                1 => 0xB7,
                _ => 0xFF,
            };
        }
        if self.flash {
            let banks = i32::max(1, self.flash_rom.len() as i32 / 32768);
            let index = (i32::from(self.reg & 0x0F).rem_euclid(banks) * 32768) as usize
                | usize::from(addr & 0x7FFF);
            return self.flash_rom.read(index);
        }
        prg_page(cart, i32::from(self.reg & 0x0F), 32768, addr)
    }

    // M111Write: $5000-$5FFF
    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.legacy_mmc1 {
            return;
        }
        if (0x5000..=0x5FFF).contains(&addr) {
            self.reg = value;
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        0xFF
    }

    // M111Write: $7000-$7FFF
    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.legacy_mmc1 {
            return;
        }
        if (0x7000..=0x7FFF).contains(&addr) {
            self.reg = value;
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.legacy_mmc1 {
            self.mmc1_reg[usize::from((addr >> 13) & 3)] = value;
            self.apply_legacy_mirroring(cart);
            return;
        }
        if !self.flash {
            return;
        }
        self.flash_write(addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if self.legacy_mmc1 {
            let half = i32::from(addr >> 12);
            let bank4 = if (self.mmc1_reg[0] & 0x10) != 0 {
                i32::from(self.mmc1_reg[1 + half as usize])
            } else {
                i32::from(self.mmc1_reg[1] & !1) | half
            };
            let banks4 = i32::max(1, cart.chr.len() as i32 / 4096);
            let index = ((bank4 & 0x3F).rem_euclid(banks4) * 4096) as usize
                | usize::from(addr & 0x0FFF);
            return cart.chr.get(index).copied().unwrap_or(0);
        }
        // bit 4 selects one of the two 8KB pattern pages
        let page = if (self.reg & 0x10) != 0 { 8192 } else { 0 };
        self.chr_ram[page | usize::from(addr)]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if self.legacy_mmc1 {
            if cart.chr_is_ram {
                let index = usize::from(addr & 0x1FFF);
                if index < cart.chr.len() {
                    cart.chr[index] = value;
                }
            }
            return;
        }
        let addr = addr & 0x1FFF;
        let page = if (self.reg & 0x10) != 0 { 8192 } else { 0 };
        self.chr_ram[page | usize::from(addr)] = value;
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if self.legacy_mmc1 {
            return 0;
        }
        let index = self.nt_index(addr) | usize::from(addr & 0x3FF);
        self.chr_ram[index]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if self.legacy_mmc1 {
            return 0;
        }
        let index = self.nt_index(addr) | usize::from(addr & 0x3FF);
        self.chr_ram[index]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        if self.legacy_mmc1 {
            return;
        }
        let index = self.nt_index(addr) | usize::from(addr & 0x3FF);
        self.chr_ram[index] = value;
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.flash {
            vec![self.flash_rom.export()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if !self.flash {
            return;
        }
        if let Some(block) = blocks.first() {
            if block.len() >= self.flash_rom.len() {
                self.flash_rom.import(&block[..self.flash_rom.len()]);
            } else {
                let mut image = self.flash_rom.export();
                image[..block.len()].copy_from_slice(block);
                self.flash_rom.import(&image);
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.reg);
        w.write_bytes(&self.mmc1_reg);
        w.write_bytes(&self.chr_ram);
        // Bit 7 distinguishes page data from the old fixed 512 KiB array.
        w.write_u8(self.flash_mode | if self.flash { 0x80 } else { 0 });
        w.write_u8(self.flash_sequence);
        w.write_bool(self.flash_id);
        if self.flash {
            self.flash_rom.save(w);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.reg = r.read_u8()?;
        r.read_into(&mut self.mmc1_reg)?;
        let mut chr_ram = std::mem::take(&mut self.chr_ram);
        r.read_into(&mut chr_ram)?;
        self.chr_ram = chr_ram;
        let mode = r.read_u8()?;
        self.flash_mode = mode & 0x7f;
        self.flash_sequence = r.read_u8()?;
        self.flash_id = r.read_bool()?;
        if self.flash {
            if mode & 0x80 != 0 {
                self.flash_rom.load(r)?;
            } else {
                self.flash_rom.import(r.read_bytes(self.flash_rom.len())?);
            }
        }
        if self.legacy_mmc1 {
            self.apply_legacy_mirroring(cart);
        }
        Ok(())
    }
}
