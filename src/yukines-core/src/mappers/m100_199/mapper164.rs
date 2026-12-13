//! Mapper 164 — Dongda PEC-9588 / Yancheng cy2000-3.
//!
//! Plus the bundled
//! `boards/eeprom_93Cx6.c` microwire EEPROM. Writes to `$5000-$57FF` update
//! one of eight registers that select the UNROM-512 / UNROM-128 / BNROM PRG
//! layout, the mirroring and the EEPROM control lines; `$5400-$57FF` reads
//! return the EEPROM data bit on D2.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const EEPROM_STANDBY: i32 = 0;
const EEPROM_STARTBIT: i32 = 1;
const EEPROM_OPCODE: i32 = 3;
const EEPROM_ADDRESS8: i32 = 12;
const EEPROM_DATA8: i32 = 20;
const EEPROM_ADDRESS16: i32 = 11;
const EEPROM_DATA16: i32 = 27;
const EEPROM_FINISHED: i32 = 99;

const OP_MISC: i32 = 0;
const OP_WRITE: i32 = 1;
const OP_READ: i32 = 2;
const OP_ERASE: i32 = 3;
const OP_WRITE_DISABLE: i32 = 10;
const OP_WRITE_ALL: i32 = 11;
const OP_ERASE_ALL: i32 = 12;
const OP_WRITE_ENABLE: i32 = 13;

/// 93C46/56/66 microwire serial EEPROM.
#[derive(Clone, Debug)]
struct Eeprom93Cx6 {
    storage: Vec<u8>,
    opcode: i32,
    data: i32,
    address: i32,
    state: i32,
    last_clk: i32,
    write_enabled: bool,
    output: i32,
    capacity: i32,
    word_size: i32,
    state_address: i32,
    state_data: i32,
}

impl Eeprom93Cx6 {
    fn new(capacity: i32, word_size: i32) -> Eeprom93Cx6 {
        let mut state_address = if word_size == 16 {
            EEPROM_ADDRESS16
        } else {
            EEPROM_ADDRESS8
        };
        let mut state_data = if word_size == 16 {
            EEPROM_DATA16
        } else {
            EEPROM_DATA8
        };
        if capacity == 128 {
            state_address -= 2;
            state_data -= 2;
        }
        Eeprom93Cx6 {
            storage: vec![0u8; capacity as usize],
            opcode: 0,
            data: 0,
            address: 0,
            state: EEPROM_STANDBY,
            last_clk: 0,
            write_enabled: false,
            output: 0,
            capacity,
            word_size,
            state_address,
            state_data,
        }
    }

    fn read(&self) -> i32 {
        self.output
    }

    fn write(&mut self, cs: i32, clk: i32, dat: i32) {
        if cs == 0 && self.state <= self.state_address {
            self.state = EEPROM_STANDBY;
        } else if self.state == EEPROM_STANDBY && cs != 0 && clk != 0 && self.last_clk == 0 {
            if dat != 0 {
                self.state = EEPROM_STARTBIT;
            }
            self.opcode = 0;
            self.address = 0;
            self.output = 1;
        } else if clk != 0 && self.last_clk == 0 && self.state >= EEPROM_STARTBIT {
            if (EEPROM_STARTBIT..EEPROM_OPCODE).contains(&self.state) {
                self.opcode = (self.opcode << 1) | i32::from(dat != 0);
            } else if (EEPROM_OPCODE..self.state_address).contains(&self.state) {
                self.address = (self.address << 1) | i32::from(dat != 0);
            } else if (self.state_address..self.state_data).contains(&self.state) {
                if self.opcode == OP_WRITE || self.opcode == OP_WRITE_ALL {
                    self.data = ((self.data << 1) | i32::from(dat != 0)) & 0xFFFF;
                } else if self.opcode == OP_READ {
                    self.output = if self.word_size == 16 {
                        i32::from((self.data & 0x8000) != 0)
                    } else {
                        i32::from((self.data & 0x80) != 0)
                    };
                    self.data = (self.data << 1) & 0xFFFF;
                }
            }
            self.state += 1;
            if self.state == self.state_address {
                match self.opcode {
                    OP_MISC => {
                        let shift = if self.word_size == 16 { 6 } else { 7 };
                        self.opcode = (self.address >> shift) + 10;
                        match self.opcode {
                            OP_WRITE_DISABLE => {
                                self.write_enabled = false;
                                self.state = EEPROM_FINISHED;
                            }
                            OP_WRITE_ENABLE => {
                                self.write_enabled = true;
                                self.state = EEPROM_FINISHED;
                            }
                            OP_ERASE_ALL => {
                                if self.write_enabled {
                                    self.storage.fill(0xFF);
                                }
                                self.state = EEPROM_FINISHED;
                            }
                            OP_WRITE_ALL => self.address = 0,
                            _ => {}
                        }
                    }
                    OP_ERASE => {
                        if self.write_enabled {
                            if self.word_size == 16 {
                                self.storage[(self.address << 1) as usize] = 0xFF;
                                self.storage[((self.address << 1) | 1) as usize] = 0xFF;
                            } else {
                                self.storage[self.address as usize] = 0xFF;
                            }
                        }
                        self.state = EEPROM_FINISHED;
                    }
                    OP_READ => {
                        if self.word_size == 16 {
                            self.data = i32::from(self.storage[(self.address << 1) as usize])
                                | (i32::from(self.storage[((self.address << 1) | 1) as usize]) << 8);
                            self.address += 1;
                        } else {
                            self.data = i32::from(self.storage[self.address as usize]);
                            self.address += 1;
                        }
                    }
                    _ => {}
                }
            } else if self.state == self.state_data {
                if self.opcode == OP_WRITE {
                    // note: hardware does NOT check write_enabled here
                    if self.word_size == 16 {
                        self.storage[(self.address << 1) as usize] = (self.data & 0xFF) as u8;
                        self.storage[((self.address << 1) | 1) as usize] =
                            (self.data >> 8) as u8;
                        self.address += 1;
                    } else {
                        self.storage[self.address as usize] = self.data as u8;
                        self.address += 1;
                    }
                    self.state = EEPROM_FINISHED;
                } else if self.opcode == OP_WRITE_ALL {
                    if self.word_size == 16 {
                        self.storage[(self.address << 1) as usize] = (self.data & 0xFF) as u8;
                        self.storage[((self.address << 1) | 1) as usize] =
                            (self.data >> 8) as u8;
                        self.address += 1;
                    } else {
                        self.storage[self.address as usize] = self.data as u8;
                        self.address += 1;
                    }
                    self.state = if cs != 0 && self.address < self.capacity {
                        self.state_address
                    } else {
                        EEPROM_FINISHED
                    };
                } else if self.opcode == OP_READ {
                    if self.address < self.capacity {
                        if self.word_size == 16 {
                            self.data = i32::from(self.storage[(self.address << 1) as usize])
                                | (i32::from(self.storage[((self.address << 1) | 1) as usize]) << 8);
                        } else {
                            self.data = i32::from(self.storage[self.address as usize]);
                        }
                    }
                    self.address += 1;
                    self.state = if cs != 0 && self.address <= self.capacity {
                        self.state_address
                    } else {
                        EEPROM_FINISHED
                    };
                }
            }
            if self.state == EEPROM_FINISHED {
                self.output = 0;
                self.state = EEPROM_STANDBY;
            }
        }
        if self.opcode == OP_READ && self.state == self.state_address - 2 {
            self.output = 0; // Dummy Zero
        }
        self.last_clk = clk;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.storage);
        w.write_i32(self.opcode);
        w.write_i32(self.data);
        w.write_i32(self.address);
        w.write_i32(self.state);
        w.write_i32(self.last_clk);
        w.write_bool(self.write_enabled);
        w.write_i32(self.output);
    }

    fn load_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.storage)?;
        self.opcode = r.read_i32()?;
        self.data = r.read_i32()?;
        self.address = r.read_i32()?;
        self.state = r.read_i32()?;
        self.last_clk = r.read_i32()?;
        self.write_enabled = r.read_bool()?;
        self.output = r.read_i32()?;
        Ok(())
    }
}

/// Mapper 164.
pub struct Mapper164 {
    reg: [u8; 8],
    eeprom: Eeprom93Cx6,
    prg16_lo: i32,
    prg16_hi: i32,
}

impl Mapper164 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper164 {
        let mut board = Mapper164 {
            reg: [0; 8],
            eeprom: Eeprom93Cx6::new(512, 8),
            prg16_lo: 0,
            prg16_hi: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let prg_low = i32::from((self.reg[0] & 0x0F) | ((self.reg[0] >> 1) & 0x10));
        let prg_high = i32::from(self.reg[1] << 5);
        match i32::from(((self.reg[0] >> 5) & 2) | ((self.reg[0] >> 4) & 1)) {
            0 => {
                // UNROM-512
                self.prg16_lo = prg_high | prg_low;
                self.prg16_hi = prg_high | 0x1F;
            }
            1 => {
                // Open bus on Yancheng cy2000-3, expansion cartridge on the
                // Dongda PEC-9588: hardware changes nothing here.
            }
            2 => {
                // UNROM-448+64 (LOGO program on the Dongda PEC-9588)
                self.prg16_lo = prg_high | prg_low;
                self.prg16_hi = prg_high | if prg_low >= 0x1C { 0x1C } else { 0x1E };
            }
            _ => {
                // UNROM-128 or BNROM
                if (prg_low & 0x10) != 0 {
                    self.prg16_lo =
                        prg_high | ((prg_low << 1) & 0x10) | (prg_low & 0x0F);
                    self.prg16_hi =
                        prg_high | ((prg_low << 1) & 0x10) | 0x0F;
                } else {
                    let bank = (prg_high >> 1) | prg_low;
                    self.prg16_lo = bank * 2;
                    self.prg16_hi = bank * 2 + 1;
                }
            }
        }

        cart.mirroring = if (self.reg[0] & 0x10) != 0 && (self.reg[3] & 0x80) == 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };

        self.eeprom.write(
            i32::from((self.reg[2] & 0x10) != 0),
            i32::from((self.reg[2] & 0x04) != 0),
            i32::from((self.reg[2] & 0x01) != 0),
        );
    }
}

impl Mapper for Mapper164 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.reg.fill(0);
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.power_on(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg16_lo
        } else {
            self.prg16_hi
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 16384);
        let bank = if addr < 0xC000 {
            self.prg16_lo
        } else {
            self.prg16_hi
        };
        cart.prg
            .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // hardware read handler covers $5400-$57FF only
        if (0x5400..=0x57FF).contains(&addr) {
            if self.eeprom.read() != 0 {
                0x00
            } else {
                0x04
            }
        } else {
            0xFF
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // hardware write handler covers $5000-$57FF only
        if (0x5000..=0x57FF).contains(&addr) {
            self.reg[((addr >> 8) & 7) as usize] = value;
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        // setchr8(0)
        if cart.chr.is_empty() {
            return 0;
        }
        cart.chr[usize::from(addr & 0x1FFF) % cart.chr.len()]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    // battery .sav: the 93C66 EEPROM contents
    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        vec![self.eeprom.storage.clone()]
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            let len = block.len().min(self.eeprom.storage.len());
            self.eeprom.storage[..len].copy_from_slice(&block[..len]);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        self.eeprom.save_state(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.eeprom.load_state(r)?;
        self.sync(cart);
        Ok(())
    }
}
