//! Mapper 195 — MMC3 with dynamic CHR RAM bank detection (Waixing games).

use crate::error::EmuResult;
use crate::mappers::common::mmc3::{Mmc3Core, Mmc3Variant};
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

const M195_COMPARES: [u8; 8] = [0x28, 0x00, 0x4C, 0x64, 0x46, 0x7C, 0x04, 0xFF];

/// Mapper 195.
#[derive(Clone, Debug)]
pub struct M195 {
    mask: u8,
    compare: u8,
    ram_select: bool,
    fixed_chr_ram: bool,
    wram16: Vec<u8>,
    nvram_len: usize,
}

impl M195 {
    /// Creates the board.
    pub fn new(cart: &CartData) -> M195 {
        M195 {
            mask: 0xFC,
            compare: 0,
            ram_select: false,
            // These revisions use CHR pages 0–3 even after selecting $80.
            // Their $9000 upload and $F965 readback address the same RAM.
            fixed_chr_ram: cart.quirk == RomQuirk::FixedChrRamPages,
            wram16: vec![0u8; 16 * 1024],
            nvram_len: cart.saved_work_ram_len(16 * 1024),
        }
    }
}

impl Mmc3Variant for M195 {
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn read_exp(&self, _core: &Mmc3Core, _cart: &CartData, addr: u16) -> u8 {
        if addr >= 0x5000 {
            self.wram16[0x2000 + usize::from(addr & 0xFFF)]
        } else {
            0xFF
        }
    }

    fn write_exp(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        if addr >= 0x5000 {
            self.wram16[0x2000 + usize::from(addr & 0xFFF)] = value;
        }
    }

    fn on_power_on(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData) {
        self.wram16[self.nvram_len..].fill(0);
        self.mask = 0xFC;
        self.compare = 0;
        self.ram_select = false;
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn read_wram(&self, _core: &Mmc3Core, _cart: &CartData, addr: u16, _open_bus: u8) -> u8 {
        self.wram16[usize::from(addr & 0x1FFF)]
    }

    fn write_wram(&mut self, _core: &mut Mmc3Core, _cart: &mut CartData, addr: u16, value: u8) {
        self.wram16[usize::from(addr & 0x1FFF)] = value;
    }

    fn c_wrap(&mut self, _core: &Mmc3Core, _phys: i32, v: i32) -> i32 {
        self.ram_select = (v & i32::from(self.mask)) == i32::from(self.compare);
        v
    }

    fn uses_chr_ram(&mut self, _core: &Mmc3Core, _bank: i32) -> bool {
        self.ram_select
    }

    // CHR writes update the RAM-detect mask
    // from the bank register of the addressed 1KB slot.
    fn before_ppu_write(&mut self, core: &Mmc3Core, addr: u16) {
        if self.fixed_chr_ram {
            return;
        }
        let mut a = i32::from(addr & 0x1FFF);
        if (core.bank_select & 0x80) != 0 {
            a ^= 0x1000;
        }
        let reg = if a < 0x1000 {
            (a >> 11) as usize
        } else {
            ((a >> 10) - 2) as usize
        };
        let bank = core.regs[reg];
        if (bank & 0x80) != 0 {
            if (bank & 0x10) != 0 {
                self.mask = 0x00;
                self.compare = 0xFF;
            } else {
                let index = (u8::from((bank & 0x02) != 0)
                    | (u8::from((bank & 0x08) != 0) << 1)
                    | (u8::from((bank & 0x40) != 0) << 2)) as usize;
                self.mask = if (bank & 0x40) != 0 { 0xFE } else { 0xFC };
                self.compare = M195_COMPARES[index];
            }
        }
    }

    fn save_extra(&self, w: &mut StateWriter) {
        w.write_u8(self.mask);
        w.write_u8(self.compare);
        w.write_bool(self.ram_select);
        w.write_bytes(&self.wram16);
    }

    fn load_extra(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.mask = r.read_u8()?;
        self.compare = r.read_u8()?;
        self.ram_select = r.read_bool()?;
        r.read_into(&mut self.wram16)?;
        Ok(())
    }

    fn battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.nvram_len == 0 {
            Vec::new()
        } else {
            vec![self.wram16[..self.nvram_len].to_vec()]
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            let len = block.len().min(self.nvram_len);
            self.wram16[..len].copy_from_slice(&block[..len]);
        }
    }
}
