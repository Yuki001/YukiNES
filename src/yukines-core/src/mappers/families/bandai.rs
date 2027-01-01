//! Bandai FCG-1/2 and LZ93D50 boards.
//!
//! - 16.4 FCG-1/2, 16.5 LZ93D50 with optional 24C02
//! - 153 LZ93D50 with 8 KiB of battery-backed SRAM
//! - 157 Datach with internal 24C02, optional X24C01 and barcode reader
//! - 159 LZ93D50 with X24C01

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

// ----------------------------------------------------------------------
// X24C01/24C02 I²C serial EEPROM
// ----------------------------------------------------------------------
const ST_STANDBY: i32 = 0;
const ST_ADDRESS: i32 = 1;
const ST_WORD: i32 = 2;
const ST_READ: i32 = 3;
const ST_WRITE: i32 = 4;
const ST_READ_NEXT: i32 = 5;

struct X24c0x {
    is02: bool,
    ofs: usize,
    state: i32,
    addr: u8,
    word: u8,
    latch: u8,
    bitcount: u8,
    sda: u8,
    scl: u8,
    out: u8,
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
            out: 1,
        }
    }

    fn write(&mut self, data: &mut [u8], value: u8) {
        let scl = (value >> 5) & 1;
        let sda = (value >> 6) & 1;

        if self.scl != 0 && scl != 0 {
            if self.sda != 0 && sda == 0 {
                // START
                self.state = ST_ADDRESS;
                self.bitcount = 0;
                self.addr = 0;
                self.out = 1;
            } else if self.sda == 0 && sda != 0 {
                // STOP
                self.state = ST_STANDBY;
                self.out = 1;
            }
        } else if self.scl == 0 && scl != 0 {
            // A device that is neither acknowledging nor sending a bit releases SDA.
            self.out = 1;
            match self.state {
                ST_ADDRESS => {
                    if self.bitcount < 7 {
                        self.addr = (self.addr << 1) | sda;
                    } else if !self.is02 {
                        self.word = self.addr;
                        self.state = if sda != 0 { ST_READ } else { ST_WRITE };
                    } else if self.addr == 0x50 {
                        self.state = if sda != 0 { ST_READ } else { ST_WORD };
                    } else {
                        // A0–A2 are grounded. Other device addresses receive no ACK.
                        self.state = ST_STANDBY;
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
                ST_READ | ST_READ_NEXT => {
                    if self.bitcount == 8 {
                        // The chip acknowledges the read command. Between data
                        // bytes the master acknowledges, or sends a NACK to end.
                        if self.state == ST_READ_NEXT && sda != 0 {
                            self.state = ST_STANDBY;
                        } else {
                            self.out = 0;
                            self.latch = data[self.ofs + usize::from(self.word)];
                            self.state = ST_READ;
                        }
                        self.bitcount = 0;
                    } else {
                        self.out = self.latch >> 7;
                        self.latch <<= 1;
                        self.bitcount += 1;
                        if self.bitcount == 8 {
                            self.word = self.word.wrapping_add(1) & self.address_mask();
                            self.state = ST_READ_NEXT;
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
                            data[self.ofs + usize::from(self.word)] = self.latch;
                            // Page writes advance within 16 bytes on X24C02
                            // and four bytes on X24C01. Reads span the chip.
                            let mask = if self.is02 { 0x0F } else { 0x03 };
                            self.word = (self.word & !mask) | (self.word.wrapping_add(1) & mask);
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

    fn address_mask(&self) -> u8 {
        if self.is02 {
            0xFF
        } else {
            0x7F
        }
    }

    fn save(&self, w: &mut StateWriter) {
        // Keep the original eight 32-bit fields on disk.
        w.write_i32(self.state);
        for v in [
            self.addr,
            self.word,
            self.latch,
            self.bitcount,
            self.sda,
            self.scl,
            self.out,
        ] {
            w.write_i32(i32::from(v));
        }
    }

    fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.state = r.read_i32()?;
        self.addr = r.read_i32()? as u8 & 0x7F;
        self.word = r.read_i32()? as u8 & self.address_mask();
        self.latch = r.read_i32()? as u8;
        let count = r.read_i32()?;
        self.bitcount = if self.state == ST_WORD {
            count.clamp(8, 16)
        } else {
            count.clamp(0, 8)
        } as u8;
        self.sda = r.read_i32()? as u8 & 1;
        self.scl = r.read_i32()? as u8 & 1;
        self.out = r.read_i32()? as u8 & 1;
        if self.state == ST_STANDBY {
            self.out = 1;
        }
        Ok(())
    }
}

// ----------------------------------------------------------------------
// Shared Bandai base: 16 registers, CPU-cycle IRQ counter
// ----------------------------------------------------------------------
/// Which Bandai board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandaiKind {
    /// Mapper 16 (LZ93D50 with optional 24C02).
    Lz16,
    /// NES 2.0 submapper 4 (FCG-1/2, registers at `$6000-$7FFF`).
    Fcg12,
    /// Mapper 153 / submapper 3 (LZ93D50 with 8 KiB battery SRAM).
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
    chr_select: u8,
    has_24c02: bool,
    has_external_24c01: bool,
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
            chr_select: 0,
            // Legacy headers do not distinguish an absent EEPROM.
            has_24c02: kind == BandaiKind::Datach
                || (kind == BandaiKind::Lz16
                    && (cart.submapper != 5
                        || !cart.nes2
                        || cart.battery
                        || cart.prg_ram_save_size != 0)),
            has_external_24c01: kind == BandaiKind::Datach
                && (!cart.nes2 || cart.prg_ram_save_size != 0),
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
            // FCG-1/2 have a live counter. Acknowledging the IRQ does
            // not reload it, so the next period starts at $FFFF.
            if self.kind == BandaiKind::Fcg12 {
                self.irq_count = u16::MAX;
            }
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
        self.kind == BandaiKind::Fcg && self.reg[0x0D] & 0x20 != 0
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reg = [0; 16];
        self.chr_select = 0;
        if !matches!(self.kind, BandaiKind::Fcg | BandaiKind::Datach) {
            for (i, r) in self.reg.iter_mut().enumerate().skip(1).take(7) {
                *r = i as u8;
            }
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

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = match self.kind {
            BandaiKind::Fcg => {
                let base = i32::from(self.reg[usize::from(self.chr_select)] & 1) << 4;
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

    fn peek_cpu_wram(&self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        let db = ctx.open_bus;
        match self.kind {
            BandaiKind::Datach => {
                // Both open-drain outputs share D4. An absent chip releases the line.
                let external = if self.has_external_24c01 {
                    self.eeprom01.out
                } else {
                    1
                };
                (db & 0xE7) | ((self.eeprom02.out & external) << 4) | self.barcode_out
            }
            BandaiKind::Lz159 => (db & 0xEF) | (self.eeprom01.out << 4),
            BandaiKind::Lz16 if self.has_24c02 => (db & 0xEF) | (self.eeprom02.out << 4),
            _ => db,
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
                } else if a == 0x0D {
                    self.reg[0x0D] = value & 0x20;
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
            // SRAM writes are handled by the CPU bus while CE is asserted.
            BandaiKind::Fcg | BandaiKind::Datach => {}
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
            // Unspecified mapper 16 accepts either register window.
            BandaiKind::Lz16 if cart.submapper == 0 => self.lz_write(addr, value, cart),
            BandaiKind::Lz16 | BandaiKind::Lz159 => {}
        }
    }

    fn observes_ppu_bus(&self) -> bool {
        self.kind == BandaiKind::Fcg || self.has_external_24c01
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr: u16, _ctx: &PpuBusCtx) {
        // PA12 and PA13 are grounded on these CHR-RAM boards. PA10/11
        // select which register drives the outer PRG bit or the serial clock.
        let slot = ((addr >> 10) & 3) as u8;
        if self.chr_select != slot {
            self.chr_select = slot;
            self.update_external_pins();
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
        if matches!(self.kind, BandaiKind::Fcg | BandaiKind::Datach) {
            w.write_bytes(b"PA10");
            w.write_u8(self.chr_select);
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
                self.barcode_read_pos = (r.read_i32()? as usize).min(self.barcode_data.len() - 1);
                self.barcode_cycle_count = r.read_i32()?;
                self.barcode_out = r.read_i32()? as u8 & 8;
            }
        }
        if matches!(self.kind, BandaiKind::Fcg | BandaiKind::Datach) {
            if r.consume_prefix(b"PA10") {
                self.chr_select = r.read_u8()? & 3;
            } else {
                // Older states had one outer-bank/clock latch and always-on SRAM.
                self.chr_select = 0;
                let value = if self.kind == BandaiKind::Fcg {
                    self.reg[0x0D] = 0x20;
                    self.reg[0] & 1
                } else {
                    (self.reg[0] >> 2) & 8
                };
                self.reg[..4].fill(value);
            }
        }
        self.sync_mirror(cart);
        Ok(())
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        match self.kind {
            // battery .sav: 24C02 contents at [256..511], 24C01 at [0..127]
            BandaiKind::Lz16 if self.has_24c02 => vec![self.eeprom_data[256..512].to_vec()],
            BandaiKind::Lz159 => vec![self.eeprom_data[0..128].to_vec()],
            // both EEPROMs persist as 512 bytes of x24c0x data
            BandaiKind::Datach => vec![self.eeprom_data.clone()],
            // mapper 153 keeps a real 8 KiB SRAM block handled by the bus
            BandaiKind::Fcg | BandaiKind::Fcg12 | BandaiKind::Lz16 => Vec::new(),
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        let Some(block) = blocks.first() else {
            return;
        };
        let (ofs, len) = match self.kind {
            BandaiKind::Lz16 if self.has_24c02 => (256, 256),
            BandaiKind::Lz159 => (0, 128),
            BandaiKind::Datach => (0, 512),
            BandaiKind::Fcg | BandaiKind::Fcg12 | BandaiKind::Lz16 => return,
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
            if self.has_24c02 {
                self.eeprom02.write(&mut self.eeprom_data, value);
            } else if self.kind == BandaiKind::Lz159 {
                self.eeprom01.write(&mut self.eeprom_data, value);
            }
        } else {
            self.write_irq_regs(a, value);
        }
    }

    fn update_external_pins(&mut self) {
        if self.has_external_24c01 {
            let scl = (self.reg[usize::from(self.chr_select)] & 8) << 2;
            let sda = self.reg[0x0D] & 0x40;
            self.eeprom01.write(&mut self.eeprom_data, scl | sda);
        }
    }

    fn datach_write(&mut self, addr: u16, value: u8, cart: &mut CartData) {
        match addr & 0x0F {
            a @ 0..=3 => {
                self.reg[usize::from(a)] = value & 8;
                self.update_external_pins();
            }
            0x08 | 0x09 => {
                self.reg[usize::from(addr & 0x0F)] = value;
                self.sync_mirror(cart);
            }
            0x0D => {
                self.reg[0x0D] = value & 0x40;
                self.update_external_pins();
                self.eeprom02.write(&mut self.eeprom_data, value);
            }
            a => self.write_irq_regs(a, value),
        }
    }
}
