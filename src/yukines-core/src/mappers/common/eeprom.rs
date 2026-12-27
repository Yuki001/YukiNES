//! Shared serial EEPROM models (`93Cx6` Microwire and `24C02` I2C).

use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

// 93C56 (128 words on mapper 529) and 93C66 (512 bytes on 164 and 558).
// These boards clock the serial input on the rising edge of CLK.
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
const STATE_OVERRUN: u8 = 100;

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
    pub(crate) fn c56() -> Self {
        let mut chip = Self::new(256, 16);
        chip.storage.fill(0xff);
        chip
    }

    pub(crate) fn c66() -> Self {
        Self::new(512, 8)
    }

    fn new(capacity: usize, word_size: u8) -> Self {
        Self {
            storage: [0; 512],
            capacity,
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
        }
    }

    /// Power resets the serial interface and write-enable latch, not the cells.
    pub(crate) fn power_on(&mut self) {
        *self = Self {
            storage: self.storage,
            ..Self::new(self.capacity, self.word_size)
        };
    }

    /// Current serial data-out pin.
    pub(crate) fn read(&self) -> bool {
        self.output
    }

    /// Number of bytes per cell. A 93C56 in x16 mode has 128 words.
    fn cell_size(&self) -> usize {
        if self.word_size == 16 {
            2
        } else {
            1
        }
    }

    fn cell_offset(&self) -> usize {
        // The 93C56 accepts the same command length as the 93C66, but
        // ignores the top address bit for READ, WRITE and ERASE.
        (usize::from(self.address) * self.cell_size()) % self.capacity
    }

    fn fetch(&mut self) {
        let offset = self.cell_offset();
        self.data = if self.word_size == 16 {
            u16::from_le_bytes([self.storage[offset], self.storage[offset + 1]])
        } else {
            u16::from(self.storage[offset])
        };
        let cells = self.capacity / self.cell_size();
        self.address = ((usize::from(self.address) + 1) % cells) as u16;
    }

    fn finish(&mut self) {
        match self.opcode {
            OPCODE_WRITEDISABLE => self.write_enabled = false,
            OPCODE_WRITEENABLE => self.write_enabled = true,
            _ if !self.write_enabled => {}
            OPCODE_ERASEALL => self.storage[..self.capacity].fill(0xff),
            OPCODE_WRITEALL => {
                let width = self.cell_size();
                let data = self.data.to_le_bytes();
                for cell in self.storage[..self.capacity].chunks_exact_mut(width) {
                    cell.copy_from_slice(&data[..width]);
                }
            }
            OPCODE_WRITE | OPCODE_ERASE => {
                let start = self.cell_offset();
                let width = self.cell_size();
                let cell = &mut self.storage[start..start + width];
                if self.opcode == OPCODE_ERASE {
                    cell.fill(0xff);
                } else {
                    cell.copy_from_slice(&self.data.to_le_bytes()[..width]);
                }
            }
            _ => {}
        }
    }

    /// One Microwire pin update. Programming begins when CS falls after
    /// a complete command. Deselecting early discards the partial transfer.
    pub(crate) fn write(&mut self, cs: bool, clk: bool, dat: bool) {
        let rising = clk && !self.last_clk;
        self.last_clk = clk;
        if !cs {
            if self.state == STATE_FINISHED {
                self.finish();
            }
            self.state = STATE_STANDBY;
            return;
        }
        if !rising {
            return;
        }
        if self.state == STATE_STANDBY {
            self.output = true;
            if dat {
                self.state = STATE_STARTBIT;
                self.opcode = 0;
                self.address = 0;
                self.data = 0;
            }
            return;
        }
        if self.state >= STATE_FINISHED {
            // Extra clocks before deselect invalidate a programming command.
            self.state = STATE_OVERRUN;
            return;
        }

        if self.state < STATE_OPCODE {
            self.opcode = (self.opcode << 1) | u8::from(dat);
        } else if self.state < self.address_state {
            self.address = (self.address << 1) | u16::from(dat);
        } else if self.opcode == OPCODE_READ {
            let top = if self.word_size == 16 { 0x8000 } else { 0x80 };
            self.output = self.data & top != 0;
            self.data <<= 1;
        } else {
            self.data = (self.data << 1) | u16::from(dat);
        }
        self.state = self.state.wrapping_add(1);

        if self.state == self.address_state {
            if self.opcode == OPCODE_MISC {
                // The first two address bits select EWDS, WRAL, ERAL or EWEN.
                let shift = self.address_state - STATE_OPCODE - 2;
                self.opcode = OPCODE_WRITEDISABLE + ((self.address >> shift) & 3) as u8;
            }
            match self.opcode {
                OPCODE_READ => {
                    self.output = false; // One dummy zero before the first cell.
                    self.fetch();
                }
                OPCODE_WRITE | OPCODE_WRITEALL => {}
                _ => self.state = STATE_FINISHED,
            }
        } else if self.state == self.data_state {
            if self.opcode == OPCODE_READ {
                // Sequential reads have neither a gap nor a second dummy bit.
                self.fetch();
                self.state = self.address_state;
            } else {
                self.state = STATE_FINISHED;
            }
        }
        if self.state == STATE_FINISHED
            || (self.opcode == OPCODE_READ && self.state == self.address_state - 2)
        {
            self.output = false;
        }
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

    // Mapper 164 snapshots use a fixed cell array and 32-bit pin values.
    pub(crate) fn save_164(&self, w: &mut StateWriter) {
        w.write_bytes(self.storage());
        w.write_i32(i32::from(self.opcode));
        w.write_i32(i32::from(self.data));
        w.write_i32(i32::from(self.address));
        w.write_i32(i32::from(self.state));
        w.write_i32(i32::from(self.last_clk));
        w.write_bool(self.write_enabled);
        w.write_i32(i32::from(self.output));
    }

    pub(crate) fn load_164(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.storage)?;
        self.opcode = r.read_i32()? as u8;
        self.data = r.read_i32()? as u16;
        self.address = r.read_i32()? as u16;
        self.state = r.read_i32()? as u8;
        self.last_clk = r.read_i32()? != 0;
        self.write_enabled = r.read_bool()?;
        self.output = r.read_i32()? != 0;
        Ok(())
    }

    /// Mapper 558 keeps the serial registers before the optional cell array.
    pub(crate) fn save_558(&self, w: &mut StateWriter) {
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

    pub(crate) fn load_558(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let word_size = r.read_u8()?;
        self.state = r.read_u8()?;
        self.last_clk = r.read_bool()?;
        self.write_enabled = r.read_bool()?;
        self.output = r.read_bool()?;
        self.opcode = r.read_u8()?;
        self.data = r.read_u16()?;
        self.address = r.read_u16()?;
        self.check_geometry(word_size, r)
    }

    // Mapper 529 snapshots put the cells first, followed by the serial
    // registers in a different order from mapper 558.
    pub(crate) fn save_529(&self, w: &mut StateWriter) {
        w.write_sized_bytes(self.storage());
        w.write_u8(self.opcode);
        w.write_u16(self.data);
        w.write_u16(self.address);
        w.write_u8(self.state);
        w.write_bool(self.last_clk);
        w.write_bool(self.write_enabled);
        w.write_bool(self.output);
        w.write_u8(self.word_size);
        w.write_u8(self.address_state);
        w.write_u8(self.data_state);
    }

    pub(crate) fn load_529(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.set_storage(r.read_sized_bytes()?);
        self.opcode = r.read_u8()?;
        self.data = r.read_u16()?;
        self.address = r.read_u16()?;
        self.state = r.read_u8()?;
        self.last_clk = r.read_bool()?;
        self.write_enabled = r.read_bool()?;
        self.output = r.read_bool()?;
        let word_size = r.read_u8()?;
        self.check_geometry(word_size, r)
    }

    fn check_geometry(&self, word_size: u8, r: &mut StateReader<'_>) -> EmuResult<()> {
        let stored = (word_size, r.read_u8()?, r.read_u8()?);
        if stored != (self.word_size, self.address_state, self.data_state) {
            return Err(crate::error::EmuError::corrupt_state(
                "93Cx6 geometry mismatch",
            ));
        }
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
