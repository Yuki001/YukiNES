//! Game Genie pass-through cartridge and its boot ROM.

use crate::error::{EmuError, EmuResult};
use crate::ppu::Mirroring;
use crate::rom::cheats::Cheat;
use crate::savestate::{StateReader, StateWriter};

/// The original Game Genie pass-through cartridge and its boot ROM.
#[derive(Clone, Debug)]
pub struct GameGenieBios {
    prg: Vec<u8>,
    chr: Vec<u8>,
    codes: [Cheat; 3],
    control: u8,
    booting: bool,
    bios_mirroring: Mirroring,
}

impl GameGenieBios {
    /// Loads a BIOS from an iNES image (16 KiB PRG + CHR) or a raw 4352-byte dump.
    pub fn load(path: &std::path::Path) -> EmuResult<Self> {
        let data = std::fs::read(path)?;
        Self::parse(&data)
    }

    /// Parses an iNES image (16 KiB PRG + CHR) or a raw 4352-byte BIOS dump.
    pub fn parse(data: &[u8]) -> EmuResult<Self> {
        let mut mirroring = Mirroring::Horizontal;
        if data.len() >= 16 && &data[0..4] == b"NES\x1a" {
            if data[4] != 1 || data[5] < 1 || (data[6] & 0x04) != 0 {
                return Err(EmuError::invalid_rom(
                    "Game Genie BIOS must contain 16 KiB PRG and CHR data without a trainer.",
                ));
            }
            mirroring = if (data[6] & 1) != 0 {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            };
            if data.len() < 16 + 16384 + 256 {
                return Err(EmuError::invalid_rom("Game Genie BIOS is truncated."));
            }
            return Ok(Self::new(
                data[16..16 + 4096].to_vec(),
                data[16 + 16384..16 + 16384 + 256].to_vec(),
                mirroring,
            ));
        }
        if data.len() != 4352 {
            return Err(EmuError::invalid_rom(
                "Raw Game Genie BIOS must be 4352 bytes (4096 PRG + 256 CHR).",
            ));
        }
        Ok(Self::new(data[0..4096].to_vec(), data[4096..4352].to_vec(), mirroring))
    }

    fn new(prg: Vec<u8>, chr: Vec<u8>, mirroring: Mirroring) -> Self {
        let mut bios = GameGenieBios {
            prg,
            chr,
            codes: [Cheat::default(), Cheat::default(), Cheat::default()],
            control: 0x71,
            booting: true,
            bios_mirroring: mirroring,
        };
        bios.reset();
        bios
    }

    /// Returns to the boot-ROM state (codes cleared, control `$71`).
    pub fn reset(&mut self) {
        self.booting = true;
        self.control = 0x71;
        for code in &mut self.codes {
            code.enabled = false;
            code.address = 0xFFFF;
            code.value = 0xFF;
            code.compare = 0xFF;
            code.has_compare = false;
        }
    }

    /// True while the boot ROM is still in control.
    pub fn booting(&self) -> bool {
        self.booting
    }

    /// Mirroring mode of the BIOS cartridge.
    pub fn bios_mirroring(&self) -> Mirroring {
        self.bios_mirroring
    }

    /// The three code registers.
    pub fn codes(&self) -> &[Cheat; 3] {
        &self.codes
    }

    /// PRG read of the 4 KiB boot ROM.
    pub fn read_prg(&self, address: u16) -> u8 {
        self.prg[(address & 0x0FFF) as usize]
    }

    /// CHR read of the 256-byte boot ROM.
    pub fn read_chr(&self, address: u16) -> u8 {
        self.chr[(address & 0x00FF) as usize]
    }

    /// BIOS registers at `$8000-$800C`; writing zero to `$8000` connects the game.
    pub fn write(&mut self, address: u16, value: u8) {
        if !self.booting {
            return;
        }
        if address == 0x8000 {
            if value != 0 {
                self.control = value;
                return;
            }
            for i in 0..self.codes.len() {
                self.codes[i].enabled = (self.control & (1 << (4 + i))) == 0;
                self.codes[i].has_compare = (self.control & (1 << (1 + i))) != 0;
            }
            self.booting = false;
            return;
        }
        if !(0x8001..=0x800C).contains(&address) {
            return;
        }
        let offset = address - 0x8001;
        let index = (offset / 4) as usize;
        let code = &mut self.codes[index];
        match offset % 4 {
            0 => code.address = (((value | 0x80) as u16) << 8) | (code.address & 0xFF),
            1 => code.address = (code.address & 0xFF00) | value as u16,
            2 => code.compare = value,
            _ => code.value = value,
        }
    }

    /// Serializes the BIOS state (bool + control + three code registers).
    pub fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(self.booting);
        w.write_u8(self.control);
        for code in &self.codes {
            w.write_bool(code.enabled);
            w.write_u16(code.address);
            w.write_u8(code.value);
            w.write_bool(code.has_compare);
            w.write_u8(code.compare);
        }
    }

    /// Restores the BIOS state written by [`GameGenieBios::save_state`].
    pub fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.booting = r.read_bool()?;
        self.control = r.read_u8()?;
        for code in &mut self.codes {
            code.enabled = r.read_bool()?;
            code.address = r.read_u16()?;
            code.value = r.read_u8()?;
            code.has_compare = r.read_bool()?;
            code.compare = r.read_u8()?;
        }
        Ok(())
    }
}
