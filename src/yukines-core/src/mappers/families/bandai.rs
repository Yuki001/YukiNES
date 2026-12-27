//! Bandai mappers — iNES 16 (submappers 1-5), 153, 157, 159.
//!
//!
//! - 16 Bandai LZ93D50 + 24C02 EEPROM (submapper 5)
//! - 153 Bandai FCG-1/2 with 8 KiB battery-backed SRAM instead of EEPROM
//! - 157 Bandai Datach: LZ93D50 + 24C01 + 24C02 + barcode reader port
//! - 159 Bandai LZ93D50 + 24C01 EEPROM

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

// ----------------------------------------------------------------------
// 24C01/24C02 I2C serial EEPROM (in-file implementation from bandai.c)
// ----------------------------------------------------------------------
const ST_STANDBY: i32 = 0;
const ST_ADDRESS: i32 = 1;
const ST_WORD: i32 = 2;
const ST_READ: i32 = 3;
const ST_WRITE: i32 = 4;

struct X24c0x {
    is02: bool,
    ofs: usize,
    state: i32,
    addr: i32,
    word: i32,
    latch: i32,
    bitcount: i32,
    sda: i32,
    scl: i32,
    out: i32,
}

impl X24c0x {
    fn new(is02: bool, ofs: usize) -> X24c0x {
        X24c0x {
            is02,
            ofs,
            state: ST_STANDBY,
            addr: 0,
            word: 0,
            latch: 0,
            bitcount: 0,
            sda: 0,
            scl: 0,
            out: 0,
        }
    }

    fn write(&mut self, data: &mut [u8], value: u8) {
        let scl = i32::from((value >> 5) & 1);
        let sda = i32::from((value >> 6) & 1);

        if self.scl != 0 && scl != 0 {
            if self.sda != 0 && sda == 0 {
                // START
                self.state = ST_ADDRESS;
                self.bitcount = 0;
                self.addr = 0;
            } else if self.sda == 0 && sda != 0 {
                // STOP
                self.state = ST_STANDBY;
            }
        } else if self.scl == 0 && scl != 0 {
            // rising edge
            match self.state {
                ST_ADDRESS => {
                    if self.bitcount < 7 {
                        self.addr = (self.addr << 1) | sda;
                    } else if !self.is02 {
                        self.word = self.addr;
                        self.state = if sda != 0 { ST_READ } else { ST_WRITE };
                    } else {
                        self.state = if sda != 0 { ST_READ } else { ST_WORD };
                    }
                    self.bitcount += 1;
                }
                ST_WORD => {
                    // 24C02 only: word-address input phase
                    if self.bitcount == 8 {
                        // ACK
                        self.word = 0;
                        self.out = 0;
                    } else {
                        self.word = (self.word << 1) | sda;
                        if self.bitcount == 16 {
                            self.bitcount = 7;
                            self.state = ST_WRITE;
                        }
                    }
                    self.bitcount += 1;
                }
                ST_READ => {
                    if self.bitcount == 8 {
                        // ACK
                        self.out = 0;
                        self.latch = i32::from(data[self.ofs + self.word as usize]);
                        self.bitcount = 0;
                    } else {
                        self.out = self.latch >> 7;
                        self.latch <<= 1;
                        self.bitcount += 1;
                        if self.bitcount == 8 {
                            self.word = (self.word + 1) & 0xFF;
                        }
                    }
                }
                ST_WRITE => {
                    if self.bitcount == 8 {
                        // ACK
                        self.out = 0;
                        self.latch = 0;
                        self.bitcount = 0;
                    } else {
                        self.latch = (self.latch << 1) | sda;
                        self.bitcount += 1;
                        if self.bitcount == 8 {
                            data[self.ofs + self.word as usize] = self.latch as u8;
                            self.word = (self.word + 1) & 0xFF;
                        }
                    }
                }
                // Idle clocks do not shift in data before a START.
                _ => {}
            }
        }

        self.sda = sda;
        self.scl = scl;
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_i32(self.state);
        w.write_i32(self.addr);
        w.write_i32(self.word);
        w.write_i32(self.latch);
        w.write_i32(self.bitcount);
        w.write_i32(self.sda);
        w.write_i32(self.scl);
        w.write_i32(self.out);
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.state = r.read_i32()?;
        self.addr = r.read_i32()?;
        self.word = r.read_i32()?;
        self.latch = r.read_i32()?;
        self.bitcount = r.read_i32()?;
        self.sda = r.read_i32()?;
        self.scl = r.read_i32()?;
        self.out = r.read_i32()?;
        Ok(())
    }
}

// ----------------------------------------------------------------------
// Shared Bandai base: 16 registers, CPU-cycle IRQ counter
// ----------------------------------------------------------------------
/// Which Bandai board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandaiKind {
    /// Mapper 16 (LZ93D50 + 24C02).
    Lz16,
    /// NES 2.0 submapper 4 (FCG-1/2, registers at `$6000-$7FFF`).
    Fcg12,
    /// Mapper 153 / submapper 3 (FCG-1/2 with 8 KiB battery SRAM).
    Fcg,
    /// Mapper 159 / submapper 1 (LZ93D50 + 24C01).
    Lz159,
    /// Mapper 157 / submapper 2 (Datach barcode system).
    Datach,
}

/// Bandai LZ93D50/FCG family.
pub struct MapperBandai {
    kind: BandaiKind,
    reg: [u8; 16],
    irq_a: bool,
    irq_count: u16,
    irq_latch: u16,
    irq_asserted: bool,
    eeprom_data: Vec<u8>,
    eeprom01: X24c0x,
    eeprom02: X24c0x,
    barcode_data: Vec<u8>,
    barcode_read_pos: usize,
    barcode_cycle_count: i32,
    barcode_out: u8,
}

impl MapperBandai {
    /// Creates the board.
    pub fn new(kind: BandaiKind, cart: &mut CartData) -> MapperBandai {
        let mut board = MapperBandai {
            kind,
            reg: [0; 16],
            irq_a: false,
            irq_count: 0,
            irq_latch: 0,
            irq_asserted: false,
            eeprom_data: vec![0u8; 512],
            eeprom01: X24c0x::new(false, 0),
            eeprom02: X24c0x::new(true, 256),
            barcode_data: vec![0u8; 256],
            barcode_read_pos: 0,
            barcode_cycle_count: 0,
            barcode_out: 0,
        };
        board.barcode_data[0] = 0xFF;
        board.power_on(cart);
        board
    }

    fn is_24c02(&self) -> bool {
        self.kind == BandaiKind::Lz16
    }

    fn sync_mirror(&self, cart: &mut CartData) {
        cart.mirroring = match self.reg[9] & 3 {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }

    fn prg_banks16(&self, cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 16384)
    }

    fn prg_bank16(&self, cart: &CartData, bank: i32) -> i32 {
        // ~0 maps to the last bank regardless of size
        if (bank as u32) > 0x4000_0000 {
            return self.prg_banks16(cart) - 1;
        }
        bank & (self.prg_banks16(cart) - 1)
    }

    fn chr_banks1(&self, cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 1024)
    }

    fn irq_hook(&mut self) {
        if !self.irq_a {
            return;
        }
        // A zero counter asserts on the following CPU cycle.
        if self.irq_count == 0 {
            self.irq_asserted = true;
        } else {
            self.irq_count -= 1;
        }
    }

    fn write_irq_regs(&mut self, addr: u16, value: u8) {
        match addr {
            0x0A => {
                self.irq_a = (value & 1) != 0;
                self.irq_count = self.irq_latch;
                self.irq_asserted = false;
            }
            0x0B => self.irq_latch = (self.irq_latch & 0xFF00) | u16::from(value),
            0x0C => self.irq_latch = (self.irq_latch & 0x00FF) | (u16::from(value) << 8),
            _ => {}
        }
    }

    fn chr_bank_index(&self, cart: &CartData, addr: u16) -> usize {
        let banks = self.chr_banks1(cart);
        let bank = i32::from(self.reg[usize::from((addr & 0x1FFF) >> 10)]) % banks;
        (bank * 1024) as usize | usize::from(addr & 0x3FF)
    }

    /// Feed an EAN/UPC code to the Datach barcode reader
    /// Parses and loads a Datach barcode string. Returns false on invalid input.
    pub fn set_barcode(&mut self, rcode: &[u8]) -> bool {
        const PREFIX_PARITY: [[i32; 6]; 10] = [
            [0, 0, 0, 0, 0, 0],
            [0, 0, 1, 0, 1, 1],
            [0, 0, 1, 1, 0, 1],
            [0, 0, 1, 1, 1, 0],
            [0, 1, 0, 0, 1, 1],
            [0, 1, 1, 0, 0, 1],
            [0, 1, 1, 1, 0, 0],
            [0, 1, 0, 1, 0, 1],
            [0, 1, 0, 1, 1, 0],
            [0, 1, 1, 0, 1, 0],
        ];
        const DATA_LEFT_ODD: [[i32; 7]; 10] = [
            [0, 0, 0, 1, 1, 0, 1],
            [0, 0, 1, 1, 0, 0, 1],
            [0, 0, 1, 0, 0, 1, 1],
            [0, 1, 1, 1, 1, 0, 1],
            [0, 1, 0, 0, 0, 1, 1],
            [0, 1, 1, 0, 0, 0, 1],
            [0, 1, 0, 1, 1, 1, 1],
            [0, 1, 1, 1, 0, 1, 1],
            [0, 1, 1, 0, 1, 1, 1],
            [0, 0, 0, 1, 0, 1, 1],
        ];
        const DATA_LEFT_EVEN: [[i32; 7]; 10] = [
            [0, 1, 0, 0, 1, 1, 1],
            [0, 1, 1, 0, 0, 1, 1],
            [0, 0, 1, 1, 0, 1, 1],
            [0, 1, 0, 0, 0, 0, 1],
            [0, 0, 1, 1, 1, 0, 1],
            [0, 1, 1, 1, 0, 0, 1],
            [0, 0, 0, 0, 1, 0, 1],
            [0, 0, 1, 0, 0, 0, 1],
            [0, 0, 0, 1, 0, 0, 1],
            [0, 0, 1, 0, 1, 1, 1],
        ];
        const DATA_RIGHT: [[i32; 7]; 10] = [
            [1, 1, 1, 0, 0, 1, 0],
            [1, 1, 0, 0, 1, 1, 0],
            [1, 1, 0, 1, 1, 0, 0],
            [1, 0, 0, 0, 0, 1, 0],
            [1, 0, 1, 1, 1, 0, 0],
            [1, 0, 0, 1, 1, 1, 0],
            [1, 0, 1, 0, 0, 0, 0],
            [1, 0, 0, 0, 1, 0, 0],
            [1, 0, 0, 1, 0, 0, 0],
            [1, 1, 1, 0, 1, 0, 0],
        ];

        let mut code = [0i32; 13];
        let mut len = 0;
        for i in 0..13 {
            if i >= rcode.len() || rcode[i] == 0 {
                break;
            }
            let digit = i32::from(rcode[i]) - i32::from(b'0');
            if !(0..=9).contains(&digit) {
                return false;
            }
            code[i] = digit;
            len += 1;
        }
        if len != 13 && len != 12 && len != 8 && len != 7 {
            return false;
        }

        let mut buf = Vec::with_capacity(256);
        buf.resize(32, 0u8); // delay before sending a code
        // left guard bars
        buf.extend_from_slice(&[1, 0, 1]);

        if len == 13 || len == 12 {
            for i in 0..6 {
                let table = if PREFIX_PARITY[code[0] as usize][i] != 0 {
                    DATA_LEFT_EVEN[code[i + 1] as usize]
                } else {
                    DATA_LEFT_ODD[code[i + 1] as usize]
                };
                for v in table {
                    buf.push(v as u8);
                }
            }
            // center guard bars
            buf.extend_from_slice(&[0, 1, 0, 1, 0]);
            for i in 7..12 {
                for v in DATA_RIGHT[code[i] as usize] {
                    buf.push(v as u8);
                }
            }
            // compute control code if not given (Battle Rush sends as-is)
            if len == 12 {
                let mut csum = 0;
                for (i, c) in code.iter().take(12).enumerate() {
                    csum += c * if i % 2 != 0 { 3 } else { 1 };
                }
                code[12] = (10 - (csum % 10)) % 10;
            }
            for v in DATA_RIGHT[code[12] as usize] {
                buf.push(v as u8);
            }
        } else {
            // len 8 or 7
            for i in 0..4 {
                for v in DATA_LEFT_ODD[code[i] as usize] {
                    buf.push(v as u8);
                }
            }
            // center guard bars
            buf.extend_from_slice(&[0, 1, 0, 1, 0]);
            for i in 4..7 {
                for v in DATA_RIGHT[code[i] as usize] {
                    buf.push(v as u8);
                }
            }
            let mut csum = 0;
            for (i, c) in code.iter().take(7).enumerate() {
                csum += if i % 2 != 0 { *c } else { c * 3 };
            }
            let csum = (10 - (csum % 10)) % 10;
            for v in DATA_RIGHT[csum as usize] {
                buf.push(v as u8);
            }
        }

        // right guard bars
        buf.extend_from_slice(&[1, 0, 1]);
        buf.resize(buf.len() + 32, 0x00);
        buf.push(0xFF);

        self.barcode_data[..buf.len()].copy_from_slice(&buf);
        self.barcode_read_pos = 0;
        self.barcode_out = 0x8;
        self.barcode_cycle_count = 0;
        true
    }
}

impl Mapper for MapperBandai {
    fn has_barcode_reader(&self) -> bool {
        self.kind == BandaiKind::Datach
    }

    fn set_barcode(&mut self, code: &str) -> bool {
        self.has_barcode_reader()
            && matches!(code.len(), 8 | 13)
            && code.bytes().all(|digit| digit.is_ascii_digit())
            && MapperBandai::set_barcode(self, code.as_bytes())
    }

    fn wram_enabled(&self) -> bool {
        // EEPROM/registers live in $6000-$7FFF; mapper 153 has its own SRAM
        self.kind == BandaiKind::Fcg
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0; 16];
        for (i, r) in self.reg.iter_mut().enumerate().skip(1).take(7) {
            *r = i as u8;
        }
        self.irq_a = false;
        self.irq_count = 0;
        self.irq_latch = 0;
        self.irq_asserted = false;
        // A power loss releases the serial bus and stops a scan in progress.
        // EEPROM cells retain their contents independently of the interface.
        self.eeprom01 = X24c0x::new(false, 0);
        self.eeprom02 = X24c0x::new(true, 256);
        self.barcode_data[0] = 0xFF;
        self.barcode_read_pos = 0;
        self.barcode_cycle_count = 0;
        self.barcode_out = 0;
        self.sync_mirror(cart);
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.irq_a = false;
        self.irq_count = 0;
        self.irq_asserted = false;
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.irq_hook();

        if self.kind == BandaiKind::Datach {
            self.barcode_cycle_count += 1;
            if self.barcode_cycle_count >= 1000 {
                self.barcode_cycle_count -= 1000;
                if self.barcode_data[self.barcode_read_pos] == 0xFF {
                    self.barcode_out = 0;
                } else {
                    self.barcode_out = (self.barcode_data[self.barcode_read_pos] ^ 1) << 3;
                    if self.barcode_read_pos < 255 {
                        self.barcode_read_pos += 1;
                    }
                }
            }
        }
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match self.kind {
            BandaiKind::Fcg => {
                let base = i32::from(self.reg[0] & 1) << 4;
                if addr < 0xC000 {
                    (i32::from(self.reg[8] & 0x0F)) | base
                } else {
                    0x0F | base
                }
            }
            BandaiKind::Datach => {
                if addr < 0xC000 {
                    i32::from(self.reg[8] & 0x0F)
                } else {
                    0x0F
                }
            }
            _ => {
                if addr < 0xC000 {
                    i32::from(self.reg[8])
                } else {
                    -1 // ~0
                }
            }
        };
        let index = (self.prg_bank16(cart, bank) * 16384) as usize | usize::from(addr & 0x3FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match self.kind {
            BandaiKind::Fcg => {
                let base = i32::from(self.reg[0] & 1) << 4;
                if addr < 0xC000 {
                    (i32::from(self.reg[8] & 0x0F)) | base
                } else {
                    0x0F | base
                }
            }
            BandaiKind::Datach => {
                if addr < 0xC000 {
                    i32::from(self.reg[8] & 0x0F)
                } else {
                    0x0F
                }
            }
            _ => {
                if addr < 0xC000 {
                    i32::from(self.reg[8])
                } else {
                    -1
                }
            }
        };
        let index = (self.prg_bank16(cart, bank) * 16384) as usize | usize::from(addr & 0x3FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        // (X.DB & 0xEF) | (out << 4); open bus approximated by the address high byte
        let db = (addr >> 8) as u8;
        match self.kind {
            BandaiKind::Fcg => db,
            BandaiKind::Datach => {
                (db & 0xE7)
                    | (((self.eeprom02.out | self.eeprom01.out) as u8) << 4 & 0x10)
                    | self.barcode_out
            }
            BandaiKind::Lz159 => (db & 0xEF) | ((self.eeprom01.out as u8) << 4),
            _ => (db & 0xEF) | ((self.eeprom02.out as u8) << 4),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match self.kind {
            BandaiKind::Fcg12 => {} // FCG chips only latch at $6000-$7FFF
            BandaiKind::Fcg => {
                let a = addr & 0x0F;
                if a < 0x0A {
                    self.reg[usize::from(a)] = value;
                    self.sync_mirror(cart);
                } else {
                    self.write_irq_regs(a, value);
                }
            }
            BandaiKind::Datach => self.datach_write(addr, value, cart),
            _ => self.lz_write(addr, value, cart),
        }
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match self.kind {
            // FCG-1/2 SRAM: plain battery-backed RAM, writes fall through
            BandaiKind::Fcg => {}
            BandaiKind::Fcg12 => {
                let a = addr & 0x0F;
                if a < 0x0A {
                    self.reg[usize::from(a)] = value;
                    self.sync_mirror(cart);
                } else if a == 0x0A {
                    self.irq_a = (value & 1) != 0;
                    self.irq_asserted = false;
                } else if a == 0x0B {
                    // FCG-1/2 writes the counter directly (no latch)
                    self.irq_count = (self.irq_count & 0xFF00) | u16::from(value);
                } else if a == 0x0C {
                    self.irq_count = (self.irq_count & 0x00FF) | (u16::from(value) << 8);
                }
            }
            BandaiKind::Datach => self.datach_write(addr, value, cart),
            // Unspecified mapper 16 accepts either register window.
            BandaiKind::Lz16 if cart.submapper == 0 => self.lz_write(addr, value, cart),
            BandaiKind::Lz16 | BandaiKind::Lz159 => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = match self.kind {
            // setchr8(0)
            BandaiKind::Fcg | BandaiKind::Datach => usize::from(addr & 0x1FFF),
            _ => self.chr_bank_index(cart, addr),
        };
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let index = match self.kind {
            BandaiKind::Fcg | BandaiKind::Datach => usize::from(addr & 0x1FFF),
            _ => self.chr_bank_index(cart, addr),
        };
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_bool(self.irq_a);
        w.write_u16(self.irq_count);
        w.write_u16(self.irq_latch);
        w.write_bool(self.irq_asserted);
        match self.kind {
            BandaiKind::Fcg | BandaiKind::Fcg12 => {}
            BandaiKind::Lz159 => {
                w.write_bytes(&self.eeprom_data);
                self.eeprom01.save(w);
            }
            BandaiKind::Lz16 => {
                w.write_bytes(&self.eeprom_data);
                self.eeprom02.save(w);
            }
            BandaiKind::Datach => {
                w.write_bytes(&self.eeprom_data);
                self.eeprom01.save(w);
                self.eeprom02.save(w);
                w.write_bytes(&self.barcode_data);
                w.write_i32(self.barcode_read_pos as i32);
                w.write_i32(self.barcode_cycle_count);
                w.write_i32(i32::from(self.barcode_out));
            }
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        self.irq_a = r.read_bool()?;
        self.irq_count = r.read_u16()?;
        self.irq_latch = r.read_u16()?;
        self.irq_asserted = r.read_bool()?;
        match self.kind {
            BandaiKind::Fcg | BandaiKind::Fcg12 => {}
            BandaiKind::Lz159 => {
                r.read_into(&mut self.eeprom_data)?;
                self.eeprom01.load(r)?;
            }
            BandaiKind::Lz16 => {
                r.read_into(&mut self.eeprom_data)?;
                self.eeprom02.load(r)?;
            }
            BandaiKind::Datach => {
                r.read_into(&mut self.eeprom_data)?;
                self.eeprom01.load(r)?;
                self.eeprom02.load(r)?;
                r.read_into(&mut self.barcode_data)?;
                self.barcode_read_pos = r.read_i32()? as usize;
                self.barcode_cycle_count = r.read_i32()?;
                self.barcode_out = r.read_i32()? as u8;
            }
        }
        self.sync_mirror(cart);
        Ok(())
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        match self.kind {
            // battery .sav: 24C02 contents at [256..511], 24C01 at [0..127]
            BandaiKind::Lz16 => vec![self.eeprom_data[256..512].to_vec()],
            BandaiKind::Lz159 => vec![self.eeprom_data[0..128].to_vec()],
            // both EEPROMs persist as 512 bytes of x24c0x data
            BandaiKind::Datach => vec![self.eeprom_data.clone()],
            // mapper 153 keeps a real 8 KiB SRAM block handled by the bus
            BandaiKind::Fcg | BandaiKind::Fcg12 => Vec::new(),
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        let Some(block) = blocks.first() else {
            return;
        };
        let (ofs, len) = match self.kind {
            BandaiKind::Lz16 => (256, 256),
            BandaiKind::Lz159 => (0, 128),
            BandaiKind::Datach => (0, 512),
            BandaiKind::Fcg | BandaiKind::Fcg12 => return,
        };
        let n = block.len().min(len);
        self.eeprom_data[ofs..ofs + n].copy_from_slice(&block[..n]);
    }
}

impl MapperBandai {
    fn lz_write(&mut self, addr: u16, value: u8, cart: &mut CartData) {
        let a = addr & 0x0F;
        if a < 0x0A {
            self.reg[usize::from(a)] = value;
            self.sync_mirror(cart);
        } else if a == 0x0D {
            if self.is_24c02() {
                self.eeprom02.write(&mut self.eeprom_data, value);
            } else {
                self.eeprom01.write(&mut self.eeprom_data, value);
            }
        } else {
            self.write_irq_regs(a, value);
        }
    }

    fn datach_write(&mut self, addr: u16, value: u8, cart: &mut CartData) {
        match addr & 0x0F {
            0x00 => {
                // extra 24C01 in the Battle Rush mini-cart
                self.reg[0] = (value & 8) << 2;
                let v = self.reg[0x0D] | self.reg[0];
                self.eeprom01.write(&mut self.eeprom_data, v);
            }
            0x08 | 0x09 => {
                self.reg[usize::from(addr & 0x0F)] = value;
                self.sync_mirror(cart);
            }
            0x0D => {
                self.reg[0x0D] = value & !0x20;
                let v = self.reg[0x0D] | self.reg[0];
                self.eeprom01.write(&mut self.eeprom_data, v);
                self.eeprom02.write(&mut self.eeprom_data, value);
            }
            a => self.write_irq_regs(a, value),
        }
    }
}
