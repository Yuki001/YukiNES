//! Shared serial EEPROM models (`93Cx6` Microwire and `24C02` I2C).

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

// 93Cx6 serial EEPROM (`eeprom_93Cx6.c`) used by mapper 558.
//
// The chip is driven entirely from the board's `$5000-$57FF` register
// writes: mapper 558 exposes register 2 as `/CS`, `CLK` and `DAT`. The state
// machine below implements the serial EEPROM protocol, including the
// dummy-zero readback and the `WRITEALL` wrap.

/// `STATE_STANDBY`.
const STATE_STANDBY: u8 = 0;
/// `STATE_STARTBIT`.
const STATE_STARTBIT: u8 = 1;
/// `STATE_OPCODE`.
const STATE_OPCODE: u8 = 3;
/// `STATE_ADDRESS8` / `STATE_ADDRESS16`.
const STATE_ADDRESS8: u8 = 12;
const STATE_ADDRESS16: u8 = 11;
/// `STATE_DATA8` / `STATE_DATA16`.
const STATE_DATA8: u8 = 20;
const STATE_DATA16: u8 = 27;
/// `STATE_FINISHED`.
const STATE_FINISHED: u8 = 99;

const OPCODE_MISC: u8 = 0;
const OPCODE_WRITE: u8 = 1;
const OPCODE_READ: u8 = 2;
const OPCODE_ERASE: u8 = 3;
const OPCODE_WRITEDISABLE: u8 = 10;
const OPCODE_WRITEALL: u8 = 11;
const OPCODE_ERASEALL: u8 = 12;
const OPCODE_WRITEENABLE: u8 = 13;

/// 93Cx6 serial EEPROM with its 512-byte storage array.
pub(crate) struct Eeprom93c6 {
    storage: [u8; 512],
    capacity: usize,
    word_size: u8,
    state: u8,
    last_clk: bool,
    write_enabled: bool,
    output: bool,
    opcode: u8,
    data: u16,
    address: u16,
    address_state: u8,
    data_state: u8,
}

impl Eeprom93c6 {
    /// `eeprom_93Cx6_init`.
    pub(crate) fn new(capacity: usize, word_size: u8) -> Eeprom93c6 {
        let mut chip = Eeprom93c6 {
            storage: [0; 512],
            capacity: capacity.min(512),
            word_size,
            state: STATE_STANDBY,
            last_clk: false,
            write_enabled: false,
            output: false,
            opcode: 0,
            data: 0,
            address: 0,
            address_state: if word_size == 16 {
                STATE_ADDRESS16
            } else {
                STATE_ADDRESS8
            },
            data_state: if word_size == 16 {
                STATE_DATA16
            } else {
                STATE_DATA8
            },
        };
        if capacity == 128 {
            chip.address_state -= 2;
            chip.data_state -= 2;
        }
        chip
    }

    /// Power resets the serial interface and write-enable latch, not the cells.
    pub(crate) fn power_on(&mut self) {
        *self = Self {
            storage: self.storage,
            ..Self::new(self.capacity, self.word_size)
        };
    }

    /// `eeprom_93Cx6_read`.
    pub(crate) fn read(&self) -> bool {
        self.output
    }

    fn store(&mut self, value: u16) {
        if !self.write_enabled {
            return;
        }
        if self.word_size == 16 {
            let low = (self.address as usize) << 1;
            if let Some(cell) = self.storage.get_mut(low) {
                *cell = value as u8;
            }
            if let Some(cell) = self.storage.get_mut(low | 1) {
                *cell = (value >> 8) as u8;
            }
        } else if let Some(cell) = self.storage.get_mut(self.address as usize) {
            *cell = value as u8;
        }
    }

    fn erase(&mut self) {
        if !self.write_enabled {
            return;
        }
        if self.word_size == 16 {
            let low = (self.address as usize) << 1;
            if let Some(cell) = self.storage.get_mut(low) {
                *cell = 0xFF;
            }
            if let Some(cell) = self.storage.get_mut(low | 1) {
                *cell = 0xFF;
            }
        } else if let Some(cell) = self.storage.get_mut(self.address as usize) {
            *cell = 0xFF;
        }
    }

    fn load(&mut self) {
        if self.word_size == 16 {
            let low = (self.address as usize) << 1;
            self.data = u16::from(self.storage.get(low).copied().unwrap_or(0))
                | u16::from(self.storage.get(low | 1).copied().unwrap_or(0)) << 8;
        } else {
            self.data = u16::from(self.storage.get(self.address as usize).copied().unwrap_or(0));
        }
    }

    /// `eeprom_93Cx6_write(CS, CLK, DAT)`.
    pub(crate) fn write(&mut self, cs: bool, clk: bool, dat: bool) {
        if !cs && self.state <= self.address_state {
            self.state = STATE_STANDBY;
        } else if self.state == STATE_STANDBY && cs && clk && !self.last_clk {
            if dat {
                self.state = STATE_STARTBIT;
            }
            self.opcode = 0;
            self.address = 0;
            self.output = true;
        } else if clk && !self.last_clk && self.state >= STATE_STARTBIT {
            let dat = u8::from(dat);
            if (STATE_STARTBIT..STATE_OPCODE).contains(&self.state) {
                self.opcode = (self.opcode << 1) | dat;
            } else if (STATE_OPCODE..self.address_state).contains(&self.state) {
                self.address = (self.address << 1) | u16::from(dat);
            } else if (self.address_state..self.data_state).contains(&self.state) {
                if self.opcode == OPCODE_WRITE || self.opcode == OPCODE_WRITEALL {
                    self.data = (self.data << 1) | u16::from(dat);
                } else if self.opcode == OPCODE_READ {
                    self.output = if self.word_size == 16 {
                        self.data & 0x8000 != 0
                    } else {
                        self.data & 0x80 != 0
                    };
                    self.data <<= 1;
                }
            }
            self.state = self.state.wrapping_add(1);
            if self.state == self.address_state {
                match self.opcode {
                    OPCODE_MISC => {
                        let shift = if self.word_size == 16 { 6 } else { 7 };
                        self.opcode = ((self.address >> shift) as u8) + 10;
                        match self.opcode {
                            OPCODE_WRITEDISABLE => {
                                self.write_enabled = false;
                                self.state = STATE_FINISHED;
                            }
                            OPCODE_WRITEENABLE => {
                                self.write_enabled = true;
                                self.state = STATE_FINISHED;
                            }
                            OPCODE_ERASEALL => {
                                if self.write_enabled {
                                    self.storage = [0xFF; 512];
                                }
                                self.state = STATE_FINISHED;
                            }
                            OPCODE_WRITEALL => {
                                self.address = 0;
                            }
                            _ => {}
                        }
                    }
                    OPCODE_ERASE => {
                        self.erase();
                        self.state = STATE_FINISHED;
                    }
                    OPCODE_READ => {
                        self.load();
                        self.address = self.address.wrapping_add(1);
                    }
                    _ => {}
                }
            } else if self.state == self.data_state {
                if self.opcode == OPCODE_WRITE {
                    let data = self.data;
                    self.store(data);
                    self.address = self.address.wrapping_add(1);
                    self.state = STATE_FINISHED;
                } else if self.opcode == OPCODE_WRITEALL {
                    let data = self.data;
                    self.store(data);
                    self.address = self.address.wrapping_add(1);
                    self.state = if cs && (self.address as usize) < self.capacity {
                        self.address_state
                    } else {
                        STATE_FINISHED
                    };
                } else if self.opcode == OPCODE_READ {
                    if (self.address as usize) < self.capacity {
                        self.load();
                    }
                    self.address = self.address.wrapping_add(1);
                    self.state = if cs && (self.address as usize) <= self.capacity {
                        self.address_state
                    } else {
                        STATE_FINISHED
                    };
                }
            }
            if self.state == STATE_FINISHED {
                self.output = false;
                self.state = STATE_STANDBY;
            }
        }
        if self.opcode == OPCODE_READ && self.state == self.address_state - 2 {
            self.output = false;
        }
        self.last_clk = clk;
    }

    /// Storage bytes (battery payload).
    pub(crate) fn storage(&self) -> &[u8] {
        &self.storage[..self.capacity]
    }

    /// Restores the storage array.
    pub(crate) fn set_storage(&mut self, bytes: &[u8]) {
        let len = bytes.len().min(self.capacity);
        self.storage[..len].copy_from_slice(&bytes[..len]);
    }

    /// Serializes the chip state (storage excluded, it is the battery payload).
    pub(crate) fn save(&self, w: &mut crate::savestate::StateWriter) {
        w.write_u8(self.word_size);
        w.write_u8(self.state);
        w.write_bool(self.last_clk);
        w.write_bool(self.write_enabled);
        w.write_bool(self.output);
        w.write_u8(self.opcode);
        w.write_u16(self.data);
        w.write_u16(self.address);
        w.write_u8(self.address_state);
        w.write_u8(self.data_state);
    }

    /// Restores the chip state.
    pub(crate) fn load_state(
        &mut self,
        r: &mut crate::savestate::StateReader<'_>,
    ) -> crate::error::EmuResult<()> {
        self.word_size = r.read_u8()?;
        self.state = r.read_u8()?;
        self.last_clk = r.read_bool()?;
        self.write_enabled = r.read_bool()?;
        self.output = r.read_bool()?;
        self.opcode = r.read_u8()?;
        self.data = r.read_u16()?;
        self.address = r.read_u16()?;
        self.address_state = r.read_u8()?;
        self.data_state = r.read_u8()?;
        Ok(())
    }
}




/// 24C02 I2C EEPROM (`boards/eeprom_24C0x.c`, `x24c02_*`).
#[derive(Clone, Debug)]
pub(crate) struct Eeprom24C02 {
    pub(crate) data: [u8; 256],
    state: u8,
    addr: u8,
    word: u8,
    latch: u8,
    bitcount: u8,
    sda: u8,
    scl: u8,
    pub(crate) out: u8,
}

const X24C0X_STANDBY: u8 = 0;
const X24C0X_ADDRESS: u8 = 1;
const X24C0X_WORD: u8 = 2;
const X24C0X_READ: u8 = 3;
const X24C0X_WRITE: u8 = 4;

impl Eeprom24C02 {
    pub(crate) fn new() -> Eeprom24C02 {
        Eeprom24C02 {
            data: [0; 256],
            state: X24C0X_STANDBY,
            addr: 0,
            word: 0,
            latch: 0,
            bitcount: 0,
            sda: 0,
            scl: 0,
            out: 0,
        }
    }

    /// `x24c02_init`: protocol state only, the array contents survive.
    pub(crate) fn init(&mut self) {
        self.state = X24C0X_STANDBY;
        self.addr = 0;
        self.word = 0;
        self.latch = 0;
        self.bitcount = 0;
        self.sda = 0;
        self.scl = 0;
        self.out = 0;
    }

    /// `x24c02_write(scl, sda)`.
    pub(crate) fn write(&mut self, scl: u8, sda: u8) {
        if self.scl != 0 && scl != 0 {
            if self.sda != 0 && sda == 0 {
                // START
                self.state = X24C0X_ADDRESS;
                self.bitcount = 0;
                self.addr = 0;
            } else if self.sda == 0 && sda != 0 {
                // STOP
                self.state = X24C0X_STANDBY;
            }
        } else if self.scl == 0 && scl != 0 {
            // RISING EDGE
            match self.state {
                X24C0X_ADDRESS => {
                    if self.bitcount < 7 {
                        self.addr = (self.addr << 1) | sda;
                    } else if sda != 0 {
                        self.state = X24C0X_READ;
                    } else {
                        self.state = X24C0X_WORD;
                    }
                    self.bitcount = self.bitcount.wrapping_add(1);
                }
                X24C0X_WORD => {
                    if self.bitcount == 8 {
                        // ACK
                        self.word = 0;
                        self.out = 0;
                    } else {
                        self.word = (self.word << 1) | sda;
                        if self.bitcount == 16 {
                            self.bitcount = 7;
                            self.state = X24C0X_WRITE;
                        }
                    }
                    self.bitcount = self.bitcount.wrapping_add(1);
                }
                X24C0X_READ => {
                    if self.bitcount == 8 {
                        // ACK
                        self.out = 0;
                        self.latch = self.data[self.word as usize];
                        self.bitcount = 0;
                    } else {
                        self.out = self.latch >> 7;
                        self.latch <<= 1;
                        self.bitcount = self.bitcount.wrapping_add(1);
                        if self.bitcount == 8 {
                            self.word = self.word.wrapping_add(1);
                        }
                    }
                }
                X24C0X_WRITE => {
                    if self.bitcount == 8 {
                        // ACK
                        self.out = 0;
                        self.latch = 0;
                        self.bitcount = 0;
                    } else {
                        self.latch = (self.latch << 1) | sda;
                        self.bitcount = self.bitcount.wrapping_add(1);
                        if self.bitcount == 8 {
                            self.data[self.word as usize] = self.latch;
                            self.word = self.word.wrapping_add(1);
                        }
                    }
                }
                _ => {}
            }
        }
        self.sda = sda;
        self.scl = scl;
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(&self.data);
        for value in [
            self.state,
            self.addr,
            self.word,
            self.latch,
            self.bitcount,
            self.sda,
            self.scl,
            self.out,
        ] {
            w.write_u8(value);
        }
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.data)?;
        self.state = r.read_u8()?;
        self.addr = r.read_u8()?;
        self.word = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.bitcount = r.read_u8()?;
        self.sda = r.read_u8()?;
        self.scl = r.read_u8()?;
        self.out = r.read_u8()?;
        Ok(())
    }
}


const EEPROM_STANDBY: u8 = 0;
const EEPROM_STARTBIT: u8 = 1;
const EEPROM_OPCODE: u8 = 3;
const EEPROM_ADDRESS8: u8 = 12;
const EEPROM_DATA8: u8 = 20;
const EEPROM_ADDRESS16: u8 = 11;
const EEPROM_DATA16: u8 = 27;
const EEPROM_FINISHED: u8 = 99;

// shared const OPCODE_MISC: u8 = 0;
// shared const OPCODE_WRITE: u8 = 1;
// shared const OPCODE_READ: u8 = 2;
// shared const OPCODE_ERASE: u8 = 3;
// shared const OPCODE_WRITEDISABLE: u8 = 10;
// shared const OPCODE_WRITEALL: u8 = 11;
// shared const OPCODE_ERASEALL: u8 = 12;
// shared const OPCODE_WRITEENABLE: u8 = 13;

/// `eeprom_93Cx6.c` state (mapper 529's battery-backed 16-bit port).
#[derive(Clone, Debug)]
pub(crate) struct Eeprom93c6Vec {
    pub(crate) storage: Vec<u8>,
    opcode: u8,
    data: u16,
    address: u16,
    state: u8,
    last_clk: u8,
    write_enabled: bool,
    output: u8,
    word_size: u8,
    state_address: u8,
    state_data: u8,
}

impl Eeprom93c6Vec {
    pub(crate) fn new(capacity: usize, word_size: u8) -> Eeprom93c6Vec {
        let mut eeprom = Eeprom93c6Vec {
            storage: vec![0xFF; capacity],
            opcode: 0,
            data: 0,
            address: 0,
            state: EEPROM_STANDBY,
            last_clk: 0,
            write_enabled: false,
            output: 0,
            word_size,
            state_address: EEPROM_ADDRESS16,
            state_data: EEPROM_DATA16,
        };
        eeprom.init(capacity, word_size);
        eeprom
    }

    /// `eeprom_93Cx6_init`: resets the port but not the battery-backed cells.
    pub(crate) fn init(&mut self, capacity: usize, word_size: u8) {
        self.word_size = word_size;
        self.address = 0;
        self.state = EEPROM_STANDBY;
        self.last_clk = 0;
        self.write_enabled = false;
        self.state_address = if word_size == 16 {
            EEPROM_ADDRESS16
        } else {
            EEPROM_ADDRESS8
        };
        self.state_data = if word_size == 16 {
            EEPROM_DATA16
        } else {
            EEPROM_DATA8
        };
        if capacity == 128 {
            self.state_address -= 2;
            self.state_data -= 2;
        }
    }

    pub(crate) fn read(&self) -> u8 {
        self.output
    }

    pub(crate) fn cell(&self, index: u16) -> u8 {
        self.storage.get(usize::from(index)).copied().unwrap_or(0)
    }

    pub(crate) fn set_cell(&mut self, index: u16, value: u8) {
        if let Some(cell) = self.storage.get_mut(usize::from(index)) {
            *cell = value;
        }
    }

    pub(crate) fn word(&self) -> u16 {
        u16::from(self.cell(self.address << 1))
            | u16::from(self.cell((self.address << 1) | 1)) << 8
    }

    pub(crate) fn set_word(&mut self, value: u16) {
        let base = self.address << 1;
        self.set_cell(base, value as u8);
        self.set_cell(base | 1, (value >> 8) as u8);
    }

    /// `eeprom_93Cx6_write(CS, CLK, DAT)`.
    pub(crate) fn write(&mut self, cs: bool, clk: bool, dat: bool) {
        if !cs && self.state <= self.state_address {
            self.state = EEPROM_STANDBY;
        } else if self.state == EEPROM_STANDBY && cs && clk && self.last_clk == 0 {
            if dat {
                self.state = EEPROM_STARTBIT;
            }
            self.opcode = 0;
            self.address = 0;
            self.output = 1;
        } else if clk && self.last_clk == 0 && self.state >= EEPROM_STARTBIT {
            if self.state < EEPROM_OPCODE {
                self.opcode = (self.opcode << 1) | u8::from(dat);
            } else if self.state < self.state_address {
                self.address = (self.address << 1) | u16::from(dat);
            } else if self.state < self.state_data {
                if self.opcode == OPCODE_WRITE || self.opcode == OPCODE_WRITEALL {
                    self.data = (self.data << 1) | u16::from(dat);
                } else if self.opcode == OPCODE_READ {
                    self.output = if self.word_size == 16 {
                        u8::from((self.data & 0x8000) != 0)
                    } else {
                        u8::from((self.data & 0x80) != 0)
                    };
                    self.data <<= 1;
                }
            }
            self.state += 1;
            if self.state == self.state_address {
                self.reach_address();
            } else if self.state == self.state_data {
                self.reach_data(cs);
            }
            if self.state == EEPROM_FINISHED {
                self.output = 0;
                self.state = EEPROM_STANDBY;
            }
        }
        if self.opcode == OPCODE_READ && self.state == self.state_address - 2 {
            // Dummy zero the Microwire master clocks out before the first bit.
            self.output = 0;
        }
        self.last_clk = u8::from(clk);
    }

    /// The `STATE_ADDRESS` branch of `eeprom_93Cx6_write`.
    pub(crate) fn reach_address(&mut self) {
        match self.opcode {
            OPCODE_MISC => {
                let shift = if self.word_size == 16 { 6 } else { 7 };
                self.opcode = ((self.address >> shift) as u8).wrapping_add(10);
                match self.opcode {
                    OPCODE_WRITEDISABLE => {
                        self.write_enabled = false;
                        self.state = EEPROM_FINISHED;
                    }
                    OPCODE_WRITEENABLE => {
                        self.write_enabled = true;
                        self.state = EEPROM_FINISHED;
                    }
                    OPCODE_ERASEALL => {
                        if self.write_enabled {
                            self.storage.fill(0xFF);
                        }
                        self.state = EEPROM_FINISHED;
                    }
                    OPCODE_WRITEALL => self.address = 0,
                    _ => {}
                }
            }
            OPCODE_ERASE => {
                if self.write_enabled {
                    if self.word_size == 16 {
                        self.set_word(0xFFFF);
                    } else {
                        self.set_cell(self.address, 0xFF);
                    }
                }
                self.state = EEPROM_FINISHED;
            }
            OPCODE_READ => {
                if self.word_size == 16 {
                    self.data = self.word();
                } else {
                    self.data = u16::from(self.cell(self.address));
                }
                self.address = self.address.wrapping_add(1);
            }
            _ => {}
        }
    }

    /// The `STATE_DATA` branch of `eeprom_93Cx6_write`.
    pub(crate) fn reach_data(&mut self, cs: bool) {
        let capacity = self.storage.len();
        match self.opcode {
            OPCODE_WRITE => {
                if self.word_size == 16 {
                    let word = self.data;
                    self.set_word(word);
                } else {
                    let byte = self.data as u8;
                    self.set_cell(self.address, byte);
                }
                self.address = self.address.wrapping_add(1);
                self.state = EEPROM_FINISHED;
            }
            OPCODE_WRITEALL => {
                if self.word_size == 16 {
                    let word = self.data;
                    self.set_word(word);
                } else {
                    let byte = self.data as u8;
                    self.set_cell(self.address, byte);
                }
                self.address = self.address.wrapping_add(1);
                self.state = if cs && usize::from(self.address) < capacity {
                    EEPROM_ADDRESS16
                } else {
                    EEPROM_FINISHED
                };
            }
            OPCODE_READ => {
                if usize::from(self.address) < capacity {
                    if self.word_size == 16 {
                        self.data = self.word();
                    } else {
                        self.data = u16::from(self.cell(self.address));
                    }
                }
                self.address = self.address.wrapping_add(1);
                self.state = if cs && usize::from(self.address) <= capacity {
                    self.state_address
                } else {
                    EEPROM_FINISHED
                };
            }
            _ => {}
        }
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_sized_bytes(&self.storage);
        w.write_u8(self.opcode);
        w.write_u16(self.data);
        w.write_u16(self.address);
        w.write_u8(self.state);
        w.write_u8(self.last_clk);
        w.write_bool(self.write_enabled);
        w.write_u8(self.output);
        w.write_u8(self.word_size);
        w.write_u8(self.state_address);
        w.write_u8(self.state_data);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.storage = r.read_sized_bytes()?.to_vec();
        self.opcode = r.read_u8()?;
        self.data = r.read_u16()?;
        self.address = r.read_u16()?;
        self.state = r.read_u8()?;
        self.last_clk = r.read_u8()?;
        self.write_enabled = r.read_bool()?;
        self.output = r.read_u8()?;
        self.word_size = r.read_u8()?;
        self.state_address = r.read_u8()?;
        self.state_data = r.read_u8()?;
        Ok(())
    }
}
