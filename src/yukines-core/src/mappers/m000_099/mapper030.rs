//! iNES mapper 30: UNROM-512 with SST39SF0x0 flash emulation.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const FLASH_ID: [u8; 3] = [0xB5, 0xB6, 0xB7];
const ERASE_A: [u16; 5] = [0x9555, 0xAAAA, 0x9555, 0x9555, 0xAAAA];
const ERASE_D: [u8; 5] = [0xAA, 0x55, 0x80, 0xAA, 0x55];
const ERASE_B: [u8; 5] = [1, 0, 1, 1, 0];

/// Mapper 30.
pub struct Mapper030 {
    rom_banks: i32,
    submapper: u8,
    flash_save: bool,
    bus_conflict: bool,
    chr_ram_mask: u8,
    hv_switch: bool,
    single_switch: bool,

    latche: u8,
    latcha: u16,
    software_id: u8,
    flash_state: u8,
    flash_mode: u8,
    flash_bank: u8,
    chr_bank8: i32,

    flash_data: Vec<u8>,
    flash_write_count: Vec<u32>,
}

impl Mapper030 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper030 {
        let rom_banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let submapper = cart.submapper;
        let flash_save = cart.battery;
        let chr_ram_mask = if cart.chr.len() <= 8192 {
            0
        } else if cart.chr.len() == 16384 {
            0x20
        } else {
            0x60
        };
        let mut board = Mapper030 {
            rom_banks,
            submapper,
            flash_save,
            bus_conflict: (submapper == 0 && !cart.battery) || submapper == 2,
            chr_ram_mask,
            hv_switch: false,
            single_switch: false,
            latche: 0,
            latcha: 0,
            software_id: 0,
            flash_state: 0,
            flash_mode: 0,
            flash_bank: 0,
            chr_bank8: 0,
            flash_data: if flash_save {
                vec![0u8; (rom_banks * 16384) as usize]
            } else {
                Vec::new()
            },
            flash_write_count: if flash_save {
                vec![0u32; (rom_banks * 4) as usize]
            } else {
                Vec::new()
            },
        };

        if submapper == 3 {
            // Mega Man II (30th Anniversary Edition): switchable H/V.
            board.hv_switch = true;
            cart.mirroring = Mirroring::Vertical;
        } else if cart.mirroring == Mirroring::FourScreen {
            // Header "4-screen + horizontal" on this board means switchable
            // single-screen.
            board.single_switch = true;
            cart.mirroring = Mirroring::SingleLow;
        }
        board.h_sync(cart);
        board
    }

    fn rom_offset(&self, addr: u16) -> usize {
        let bank = if addr < 0xC000 {
            i32::from(self.flash_bank)
        } else {
            self.rom_banks - 1
        };
        (bank * 16384) as usize | usize::from(addr & 0x3FFF)
    }

    fn flash_write_count(&self, bank: i32, addr: u16) -> u32 {
        self.flash_write_count[(bank * 4 + i32::from((addr & 0x3000) >> 12)) as usize]
    }

    fn inc_flash_write_count(&mut self, bank: i32, addr: u16) {
        let idx = (bank * 4 + i32::from((addr & 0x3000) >> 12)) as usize;
        let mut v = self.flash_write_count[idx].wrapping_add(1);
        if v == 0 {
            v = 1; // avoid wrap to 0 ("never written")
        }
        self.flash_write_count[idx] = v;
    }

    fn h_write(&mut self, cart: &CartData, addr: u16, value: u8) {
        let offset = self.rom_offset(addr);
        self.latche = if self.bus_conflict {
            if value == cart.prg.get(offset).copied().unwrap_or(0) {
                value
            } else {
                0
            }
        } else {
            value
        };
        self.latcha = addr;
        self.h_sync_no_mirror();
    }

    fn h_sync_no_mirror(&mut self) {
        self.flash_bank = (self.latche as i32 & (self.rom_banks - 1)) as u8;
        self.chr_bank8 = i32::from((self.latche & self.chr_ram_mask) >> 5);
    }

    fn h_sync(&mut self, cart: &mut CartData) {
        self.h_sync_no_mirror();
        if self.hv_switch {
            cart.mirroring = if (self.latche & 0x80) != 0 {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            };
        } else if self.single_switch {
            cart.mirroring = if (self.latche >> 7) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
        }
    }

    /// SST39SF0x0 flash command state machine.
    fn l_sync(&mut self, cart: &CartData, addr: u16, value: u8) {
        let state = usize::from(self.flash_state);
        if self.flash_mode == 0 {
            if state < 5
                && addr == ERASE_A[state]
                && value == ERASE_D[state]
                && self.flash_bank == ERASE_B[state]
            {
                self.flash_state += 1;
                if self.flash_state == 5 {
                    self.flash_mode = 1;
                }
            } else if self.flash_state == 2
                && addr == 0x9555
                && value == 0xA0
                && self.flash_bank == 1
            {
                self.flash_state += 1;
                self.flash_mode = 2;
            } else if self.flash_state == 2
                && addr == 0x9555
                && value == 0x90
                && self.flash_bank == 1
            {
                self.flash_state = 0;
                self.software_id = 1;
            } else {
                if value == 0xF0 {
                    self.software_id = 0;
                }
                self.flash_state = 0;
            }
        } else if self.flash_mode == 1 {
            // chip erase or sector erase
            if value == 0x30 {
                let bank = i32::from(self.flash_bank);
                self.inc_flash_write_count(bank, addr);
                let base = self.rom_offset(addr) & !0xFFF;
                self.flash_data[base..base + 0x1000].fill(0xFF);
            } else if value == 0x10 {
                for i in 0..self.rom_banks * 4 {
                    self.inc_flash_write_count(i >> 2, (i << 12) as u16);
                }
                self.flash_data.fill(0xFF);
            }
            self.flash_state = 0;
            self.flash_mode = 0;
        } else {
            // byte program
            let bank = i32::from(self.flash_bank);
            if self.flash_write_count(bank, addr) == 0 {
                self.inc_flash_write_count(bank, addr);
                let sector_base = self.rom_offset(addr) & !0xFFF;
                let src = cart
                    .prg
                    .get(sector_base..sector_base + 0x1000)
                    .map(|s| s.to_vec())
                    .unwrap_or_else(|| vec![0u8; 0x1000]);
                self.flash_data[sector_base..sector_base + 0x1000].copy_from_slice(&src);
            }
            let offset = self.rom_offset(addr);
            // flash cells only clear
            self.flash_data[offset] &= value;
            self.flash_state = 0;
            self.flash_mode = 0;
        }
    }
}

impl Mapper for Mapper030 {
    // No WRAM on this board: hardware has no $6000-$7FFF handlers.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.software_id != 0 {
            return if (addr & 1) != 0 {
                FLASH_ID[((self.rom_banks >> 4) & 3) as usize]
            } else {
                0xBF
            };
        }
        let offset = self.rom_offset(addr);
        if self.flash_save {
            let count_bank = if addr < 0xC000 {
                i32::from(self.flash_bank)
            } else {
                self.rom_banks - 1
            };
            if self.flash_write_count(count_bank, addr) != 0 {
                return self.flash_data[offset];
            }
        }
        cart.prg.get(offset).copied().unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.software_id != 0 {
            return if (addr & 1) != 0 {
                FLASH_ID[((self.rom_banks >> 4) & 3) as usize]
            } else {
                0xBF
            };
        }
        let offset = self.rom_offset(addr);
        if self.flash_save {
            let count_bank = if addr < 0xC000 {
                i32::from(self.flash_bank)
            } else {
                self.rom_banks - 1
            };
            if self.flash_write_count(count_bank, addr) != 0 {
                return self.flash_data[offset];
            }
        }
        cart.prg.get(offset).copied().unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // single $8000-$FFFF handler (submapper 0 without battery / 2), the
        // $C000-$FFFF half of the split handler, or the flash data path
        let single_handler = (self.submapper == 0 && !self.flash_save) || self.submapper == 2;
        if single_handler || addr >= 0xC000 {
            self.h_write(cart, addr, value);
            self.h_sync(cart);
        } else if self.submapper != 4 {
            // $8000-$BFFF latch write: flash unlock / data path
            // Flash commands do not replace the high-window bank latch.
            self.l_sync(cart, addr, value);
        }
        // submapper 4: $8000-$BFFF writes are ignored by hardware
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        cart.chr
            .get((self.chr_bank8.rem_euclid(banks) * 8192) as usize | usize::from(addr))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let addr = addr & 0x1FFF;
            let banks = i32::max(1, cart.chr.len() as i32 / 8192);
            let index = (self.chr_bank8.rem_euclid(banks) * 8192) as usize | usize::from(addr);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latche);
        w.write_u16(self.latcha);
        w.write_u8(self.software_id);
        w.write_u8(self.flash_state);
        // The high bit selects the sparse layout. Counts identify written sectors.
        w.write_u8(self.flash_mode | if self.flash_save { 0x80 } else { 0 });
        w.write_u8(self.flash_bank);
        if self.flash_save {
            for v in &self.flash_write_count {
                w.write_u32(*v);
            }
            for (count, page) in self.flash_write_count.iter().zip(self.flash_data.chunks_exact(4096)) {
                if *count != 0 {
                    w.write_bytes(page);
                }
            }
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latche = r.read_u8()?;
        self.latcha = r.read_u16()?;
        self.software_id = r.read_u8()?;
        self.flash_state = r.read_u8()?;
        let mode = r.read_u8()?;
        self.flash_mode = mode & 0x7f;
        let saved_bank = r.read_u8()?;
        if self.flash_save {
            for v in &mut self.flash_write_count {
                *v = r.read_u32()?;
            }
            for (count, page) in self.flash_write_count.iter().zip(self.flash_data.chunks_exact_mut(4096)) {
                // A zero count reads from PRG and the first program copies the whole page.
                if mode & 0x80 == 0 || *count != 0 {
                    r.read_into(page)?;
                }
            }
        }
        // clamped
        if self.flash_state >= 5 {
            self.flash_state = 0;
        }
        if self.flash_mode > 2 {
            self.flash_mode = 0;
        }
        self.h_sync(cart);
        // Older states could store a flash command in the latch byte.
        if self.flash_save && i32::from(saved_bank) < self.rom_banks {
            self.flash_bank = saved_bank;
        }
        Ok(())
    }
}
