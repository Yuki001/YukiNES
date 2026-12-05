//! SST-style flash command emulation (`flashrom.c`) used by mapper 595.
//!
//! Command addresses are physical PRG offsets (`Page[A >> 11] + A - PRGptr[0]`
//! Hardware), so the board resolves the currently mapped bank before calling
//! [`FlashRom::write`]. Erase/program timeouts then expose the busy status via
//! the reads.

/// SST 39SF-style flash chip.
pub(crate) struct FlashRom {
    manufacturer: u8,
    model: u8,
    /// `flashrom_state`: the command sequence state.
    pub(crate) state: u8,
    sector_size: u32,
    /// Remaining busy cycles (`flashrom_timeOut`).
    pub(crate) timeout: u32,
    magic_addr1: u32,
    magic_addr2: u32,
    magic_mask: u32,
}

impl FlashRom {
    /// `flashrom_init`.
    pub(crate) fn new(
        manufacturer: u8,
        model: u8,
        sector_size: u32,
        magic_addr1: u32,
        magic_addr2: u32,
        magic_mask: u32,
    ) -> FlashRom {
        FlashRom {
            manufacturer,
            model,
            state: 0,
            sector_size,
            timeout: 0,
            magic_addr1,
            magic_addr2,
            magic_mask,
        }
    }

    /// `flashrom_read`: `mapped` is the byte the PRG page table returns.
    pub(crate) fn read(&self, addr: u16, mapped: u8) -> u8 {
        if self.state == 0x90 {
            if addr & 1 != 0 {
                self.model
            } else {
                self.manufacturer
            }
        } else if self.timeout != 0 {
            (mapped ^ if self.timeout & 1 != 0 { 0x40 } else { 0x00 }) & !0x88
        } else {
            mapped
        }
    }

    /// `flashrom_write(fullAddress, V)`.
    ///
    /// `prg` is the padded PRG image the flash lives in; `prg_size` is its
    /// power-of-two size (used for the address mask and chip erase).
    pub(crate) fn write(&mut self, mut full_address: u32, value: u8, prg: &mut [u8]) {
        let compare = full_address & self.magic_mask;
        full_address &= (prg.len() as u32).wrapping_sub(1);
        match self.state {
            0x01 => {
                if compare == self.magic_addr2 && value == 0x55 {
                    self.state = 0x02;
                }
            }
            0x02 => {
                if compare == self.magic_addr1 {
                    self.state = value;
                }
            }
            0x80 => {
                if compare == self.magic_addr1 && value == 0xAA {
                    self.state = 0x81;
                }
            }
            0x81 => {
                if compare == self.magic_addr2 && value == 0x55 {
                    self.state = 0x82;
                }
            }
            0x82 => {
                if value == 0x30 {
                    let start = (full_address & !(self.sector_size - 1)) as usize;
                    let end = (start + self.sector_size as usize).min(prg.len());
                    for byte in prg.iter_mut().take(end).skip(start) {
                        *byte = 0xFF;
                    }
                    self.timeout = self.sector_size;
                } else if value == 0x10 && compare == self.magic_addr1 {
                    prg.fill(0xFF);
                    self.timeout = prg.len() as u32;
                } else if value == 0xF0 {
                    self.state = 0;
                }
            }
            0x90 => {
                if value == 0xF0 {
                    self.state = 0;
                }
            }
            0xA0 => {
                if let Some(cell) = prg.get_mut(full_address as usize) {
                    *cell = value;
                }
                self.state = 0;
            }
            _ => {
                if compare == self.magic_addr1 && value == 0xAA {
                    self.state = self.state.wrapping_add(1);
                }
            }
        }
    }

    /// `flashrom_cpuCycle`: one busy-cycle tick.
    pub(crate) fn tick(&mut self) {
        if self.timeout != 0 {
            self.timeout -= 1;
            if self.timeout == 0 {
                self.state = 0;
            }
        }
    }

    /// Serializes the command state.
    pub(crate) fn save(&self, w: &mut crate::savestate::StateWriter) {
        w.write_u8(self.state);
        w.write_u32(self.timeout);
    }

    /// Restores the command state.
    pub(crate) fn load_state(
        &mut self,
        r: &mut crate::savestate::StateReader<'_>,
    ) -> crate::error::EmuResult<()> {
        self.state = r.read_u8()?;
        self.timeout = r.read_u32()?;
        Ok(())
    }
}
