//! Mapper 30 — UNROM-512 with optional SST39SF0x0 PRG flash.

use crate::error::EmuResult;
use crate::mappers::common::flash_overlay::FlashImage;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const ERASE: [(usize, u8); 5] = [
    (0x5555, 0xAA),
    (0x2AAA, 0x55),
    (0x5555, 0x80),
    (0x5555, 0xAA),
    (0x2AAA, 0x55),
];

pub(crate) enum LowerWrite {
    Latch,
    Flash,
    Ignore,
}

/// UNROM-512. Bits 0–4 of the latch control the lower PRG window,
/// bits 5–6 select CHR RAM and D7 is available for nametable wiring.
pub struct Mapper030 {
    rom_banks: usize,
    lower_write: LowerWrite,
    bus_conflict: bool,
    switch_hv: bool,
    single_switch: bool,
    chr_nametables: bool,
    latch: u8,
    latch_addr: u16,
    bank: u8,
    flash: Option<FlashImage>,
    software_id: bool,
    flash_state: u8,
    flash_mode: u8,
}

impl Mapper030 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Self {
        let lower_write = match cart.submapper {
            4 => LowerWrite::Ignore, // LED controller
            2 => LowerWrite::Latch,
            _ if cart.battery => LowerWrite::Flash,
            _ => LowerWrite::Latch,
        };
        let bus_conflict = (cart.submapper == 0 && !cart.battery) || cart.submapper == 2;
        Self::with_wiring(
            cart,
            lower_write,
            bus_conflict,
            matches!(cart.submapper, 1 | 3),
        )
    }

    pub(crate) fn with_wiring(
        cart: &mut CartData,
        lower_write: LowerWrite,
        bus_conflict: bool,
        switch_hv: bool,
    ) -> Self {
        let mut board = Self {
            rom_banks: (cart.prg.len() / 16384).max(1),
            lower_write,
            bus_conflict,
            switch_hv,
            single_switch: matches!(cart.mirroring, Mirroring::SingleLow | Mirroring::SingleHigh),
            chr_nametables: !switch_hv
                && cart.mirroring == Mirroring::FourScreen
                && cart.chr_is_ram
                && cart.chr.len() >= 32768,
            latch: 0,
            latch_addr: 0,
            bank: 0,
            flash: cart
                .battery
                .then(|| FlashImage::new(cart.prg.clone(), cart.rom_crc32)),
            software_id: false,
            flash_state: 0,
            flash_mode: 0,
        };
        board.sync(cart);
        board
    }

    fn rom_offset(&self, addr: u16) -> usize {
        let bank = if addr < 0xC000 {
            usize::from(self.bank)
        } else {
            self.rom_banks - 1
        };
        (bank * 16384) | usize::from(addr & 0x3FFF)
    }

    fn sync(&mut self, cart: &mut CartData) {
        // Large boards with a single pattern page repurpose the CHR
        // select lines as PRG A19/A20 (up to 2 MiB).
        let mask = if self.rom_banks > 32 && cart.chr.len() <= 8192 {
            0x7F
        } else {
            0x1F
        };
        self.bank = (usize::from(self.latch & mask) % self.rom_banks) as u8;
        let high = self.latch & 0x80 != 0;
        if self.switch_hv {
            cart.mirroring = if high {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            };
        } else if self.single_switch {
            cart.mirroring = if high {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
        }
    }

    fn flash_write(&mut self, addr: u16, value: u8) {
        let offset = self.rom_offset(addr);
        let Some(flash) = self.flash.as_mut() else {
            return;
        };
        // Only A0–A14 participate in unlock address decoding. A14 comes
        // from the PRG latch, which can be changed between command writes.
        let command = (offset & 0x7FFF, value);
        match self.flash_mode {
            1 => {
                if value == 0x30 {
                    let start = offset & !0xFFF;
                    flash.erase(start, start + 4096);
                } else if command == (0x5555, 0x10) {
                    flash.erase(0, flash.len());
                }
            }
            2 => flash.write(offset, flash.read(offset) & value),
            _ if value == 0xF0 => self.software_id = false,
            _ if self.software_id => return,
            _ if ERASE.get(usize::from(self.flash_state)) == Some(&command) => {
                self.flash_state += 1;
                if self.flash_state == 5 {
                    self.flash_mode = 1;
                }
                return;
            }
            _ if self.flash_state == 2 && command == (0x5555, 0xA0) => {
                self.flash_mode = 2;
                return;
            }
            _ if self.flash_state == 2 && command == (0x5555, 0x90) => self.software_id = true,
            _ => {}
        }
        self.flash_state = 0;
        self.flash_mode = 0;
    }
}

impl Mapper for Mapper030 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.latch = 0;
        self.latch_addr = 0;
        self.software_id = false;
        self.flash_state = 0;
        self.flash_mode = 0;
        self.sync(cart);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.software_id && addr < 0xC000 {
            return if addr & 1 == 0 {
                0xBF
            } else {
                match self.rom_banks {
                    ..=8 => 0xB5,
                    9..=16 => 0xB6,
                    _ => 0xB7,
                }
            };
        }
        let offset = self.rom_offset(addr);
        if let Some(flash) = &self.flash {
            flash.read(offset)
        } else {
            cart.prg.get(offset).copied().unwrap_or(0)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0xC000 {
            match self.lower_write {
                LowerWrite::Ignore => return,
                LowerWrite::Flash => return self.flash_write(addr, value),
                LowerWrite::Latch => {}
            }
        }
        self.latch = if self.bus_conflict {
            value & cart.prg.get(self.rom_offset(addr)).copied().unwrap_or(0)
        } else {
            value
        };
        self.latch_addr = addr;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(
            i32::from((self.latch >> 5) & 3),
            8192,
            usize::from(addr & 0x1FFF),
        )
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            cart.write_chr_bank(
                i32::from((self.latch >> 5) & 3),
                8192,
                usize::from(addr & 0x1FFF),
                value,
            );
        }
    }

    fn handles_nametables(&self) -> bool {
        self.chr_nametables
    }

    fn nametable_mask(&self) -> u16 {
        0x1FFF
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        self.peek_nt(cart, addr, ctx)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(3, 8192, usize::from(addr & 0x1FFF))
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        cart.write_chr_bank(3, 8192, usize::from(addr & 0x1FFF), value);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        self.flash.iter().map(FlashImage::export).collect()
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let (Some(flash), Some(image)) = (&mut self.flash, blocks.first()) {
            flash.import(image);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.latch);
        w.write_u16(self.latch_addr);
        w.write_bool(self.software_id);
        w.write_u8(self.flash_state);
        w.write_u8(self.flash_mode | if self.flash.is_some() { 0x40 } else { 0 });
        w.write_u8(self.bank);
        if let Some(flash) = &self.flash {
            flash.save(w);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.latch = r.read_u8()?;
        self.latch_addr = r.read_u16()?;
        self.software_id = r.read_u8()? != 0 && self.flash.is_some();
        self.flash_state = r.read_u8()?;
        let mode = r.read_u8()?;
        self.flash_mode = mode & 0x3F;
        let saved_bank = r.read_u8()?;
        if let Some(flash) = self.flash.as_mut() {
            if mode & 0x40 != 0 {
                flash.load(r)?;
            } else {
                // Older snapshots carry a write count for every sector.
                // Bit 7 selects the layout that omitted untouched sectors.
                let mut image = cart.prg.clone();
                let counts = r.read_bytes(self.rom_banks * 4 * 4)?;
                for (i, count) in counts.chunks_exact(4).enumerate() {
                    if count != [0; 4] {
                        let page = r.read_bytes(4096)?;
                        if let Some(dest) = image.get_mut(i * 4096..(i + 1) * 4096) {
                            dest.copy_from_slice(page);
                        }
                    } else if mode & 0x80 == 0 {
                        r.read_bytes(4096)?;
                    }
                }
                flash.import(&image);
            }
        }
        if self.flash_state > 5 || (self.flash_state == 5 && self.flash_mode != 1) {
            self.flash_state = 0;
        }
        if self.flash_mode > 2 {
            self.flash_mode = 0;
        }
        self.sync(cart);
        // Older states could store a flash command in the latch byte.
        if self.flash.is_some() && usize::from(saved_bank) < self.rom_banks {
            self.bank = saved_bank;
        }
        Ok(())
    }
}
