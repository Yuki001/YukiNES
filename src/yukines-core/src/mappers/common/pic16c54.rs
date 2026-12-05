//! PIC16C54 interpreter for the 3D-BLOCK board (mapper 355).
//!
//! Minimal PIC16C54 microcontroller core (BSD-3-Clause, Tony La Porta) reduced
//! to the single model this board uses: 9-bit program ROM, 5-bit register
//! RAM, ports A/B (C is plain RAM on the 16C54). Everything the original
//! keeps in `m_*` statics lives in [`Pic16c54`] so the board can serialize it.
//!
//! Timing matters: the board calls [`Pic16c54::run`] once per CPU cycle and
//! the original divides that clock by four before advancing one instruction
//! cycle. Its `m_icount` accumulator is allowed to go negative, and a
//! two-cycle instruction started with `m_icount == 1` therefore takes eight
//! CPU cycles; the mapper-355 cases pin this behaviour exactly, so the
//! accumulator arithmetic is reproduced verbatim instead of "fixed".

use crate::savestate::{StateReader, StateWriter};

/// `m_picRAMmask` for the 16C54 (`(1 << 5) - 1`).
const RAM_MASK: u8 = 0x1F;
/// `m_picROMmask` for the 16C54 (`(1 << 9) - 1`).
const ROM_MASK: u16 = 0x01FF;
/// Five-bit register file size.
const RAM_LEN: usize = 128;

const BIT_CLR: [u8; 8] = [0xFE, 0xFD, 0xFB, 0xF7, 0xEF, 0xDF, 0xBF, 0x7F];
const BIT_SET: [u8; 8] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80];

const PA_REG: u8 = 0xE0;
const TO_FLAG: u8 = 0x10;
const PD_FLAG: u8 = 0x08;
const Z_FLAG: u8 = 0x04;
const DC_FLAG: u8 = 0x02;
const C_FLAG: u8 = 0x01;

const T0CS_FLAG: u8 = 0x20;
const PSA_FLAG: u8 = 0x08;
const PS_REG: u8 = 0x07;

/// The board's PIC16C54 with its complete execution state.
#[derive(Clone)]
pub(crate) struct Pic16c54 {
    pc: u16,
    w: u8,
    option: u8,
    alu: u8,
    tris_a: u8,
    tris_b: u8,
    tris_c: u8,
    stack: [u16; 2],
    prescaler: u16,
    opcode: u16,
    ram: [u8; RAM_LEN],
    icount: i32,
    delay_timer: i32,
    old_data: u8,
    inst_cycles: i32,
    clock2cycle: i32,
    /// Output level driven on RA0 (which the board turns into `/IRQ`).
    irq: bool,
}

impl Pic16c54 {
    /// `PIC16C5x(...)` for the 16C54 configuration.
    pub(crate) fn new() -> Pic16c54 {
        Pic16c54 {
            pc: 0,
            w: 0,
            option: 0,
            alu: 0,
            tris_a: 0,
            tris_b: 0,
            tris_c: 0,
            stack: [0; 2],
            prescaler: 0,
            opcode: 0,
            ram: [0; RAM_LEN],
            icount: 0,
            delay_timer: 0,
            old_data: 0,
            inst_cycles: 0,
            clock2cycle: 0,
            irq: false,
        }
    }

    /// Current `/IRQ` output level driven by the firmware.
    pub(crate) fn irq(&self) -> bool {
        self.irq
    }

    /// Drops the latched `/IRQ` line without touching the firmware state
    /// (the 6502 `/RESET` input clears the external IRQ latch).
    pub(crate) fn clear_irq(&mut self) {
        self.irq = false;
    }

    /// `pic16c5x_reset(hard)`.
    pub(crate) fn reset(&mut self, hard: bool) {
        if hard {
            self.ram = [0; RAM_LEN];
            self.reset_regs();
            self.status_clr(PA_REG);
            self.status_set(TO_FLAG | PD_FLAG);
            self.icount = 0;
            self.clock2cycle = 0;
        } else {
            self.status_set(TO_FLAG | PD_FLAG | Z_FLAG | DC_FLAG | C_FLAG);
            self.reset_regs();
        }
    }

    fn reset_regs(&mut self) {
        self.pc = ROM_MASK;
        self.tris_a = 0xFF;
        self.tris_b = 0xFF;
        self.tris_c = 0xFF;
        self.option = T0CS_FLAG | 0x10 | PSA_FLAG | PS_REG;
        self.ram[2] = 0xFF; // PCL
        self.ram[4] |= !RAM_MASK; // FSR keeps its upper bits set
        self.prescaler = 0;
        self.delay_timer = 0;
        self.inst_cycles = 0;
    }

    // ---- status helpers -------------------------------------------------

    fn status(&self) -> u8 {
        self.ram[3]
    }

    fn set_status(&mut self, value: u8) {
        self.ram[3] = value;
    }

    fn status_set(&mut self, flag: u8) {
        let value = self.status() | flag;
        self.set_status(value);
    }

    fn status_clr(&mut self, flag: u8) {
        let value = self.status() & !flag;
        self.set_status(value);
    }

    fn set_pcl(&mut self, value: u8) {
        self.ram[2] = value;
    }

    fn porta(&self) -> u8 {
        self.ram[5]
    }

    fn set_porta(&mut self, value: u8) {
        self.ram[5] = value;
    }

    fn portb(&self) -> u8 {
        self.ram[6]
    }

    fn set_portb(&mut self, value: u8) {
        self.ram[6] = value;
    }

    fn portc(&self) -> u8 {
        self.ram[7]
    }

    fn set_portc(&mut self, value: u8) {
        self.ram[7] = value;
    }

    fn tmr0(&self) -> u8 {
        self.ram[1]
    }

    fn set_tmr0(&mut self, value: u8) {
        self.ram[1] = value;
    }

    // ---- register file --------------------------------------------------

    /// `GET_REGFILE` for the 16C54 (no banking, port C is plain RAM).
    fn get_reg(&self, mut addr: u32, address: u16) -> u8 {
        if addr == 0 {
            addr = u32::from(self.ram[4] & RAM_MASK);
        }
        if (addr & 0x10) == 0 {
            addr &= 0x0F;
        }
        let index = (addr as usize) & RAM_MASK as usize;
        match addr {
            0 => 0,
            4 => self.ram[4] | !RAM_MASK,
            5 => {
                let mut data = self.read_port_a(address);
                data &= self.tris_a;
                data |= !self.tris_a & self.porta();
                data & 0x0F
            }
            6 => {
                let mut data = self.read_port_b(address);
                data &= self.tris_b;
                data |= !self.tris_b & self.portb();
                data
            }
            _ => self.ram[index],
        }
    }

    /// `STORE_REGFILE` for the 16C54.
    fn store_reg(&mut self, mut addr: u32, data: u8) {
        if addr == 0 {
            addr = u32::from(self.ram[4] & RAM_MASK);
        }
        if (addr & 0x10) == 0 {
            addr &= 0x0F;
        }
        let index = (addr as usize) & RAM_MASK as usize;
        match addr {
            0 => {}
            1 => {
                self.delay_timer = 2;
                if (self.option & PSA_FLAG) == 0 {
                    self.prescaler = 0;
                }
                self.set_tmr0(data);
            }
            2 => {
                self.set_pcl(data);
                self.pc = (u16::from(self.status() & PA_REG) << 4) | u16::from(data);
            }
            3 => {
                let kept = self.status() & (TO_FLAG | PD_FLAG);
                self.set_status(kept | (data & !(TO_FLAG | PD_FLAG)));
            }
            4 => self.ram[4] = data | !RAM_MASK,
            5 => {
                let data = data & 0x0F;
                self.write_port_a(u16::from(data & !self.tris_a));
                self.set_porta(data);
            }
            6 => {
                self.write_port_b(u16::from(data & !self.tris_b));
                self.set_portb(data);
            }
            7 => {
                self.write_port_c(u16::from(data & !self.tris_c));
                self.set_portc(data);
            }
            8 => {
                self.write_port_d(u16::from(data));
                self.set_portc(data);
            }
            _ => self.ram[index] = data,
        }
    }

    /// `STORE_RESULT` (`f` bit of the opcode selects the destination).
    fn store_result(&mut self, addr: u32, data: u8) {
        if (self.opcode & 0x20) != 0 {
            self.store_reg(addr, data);
        } else {
            self.w = data;
        }
    }

    fn calc_z(&mut self) {
        if self.alu == 0 {
            self.status_set(Z_FLAG);
        } else {
            self.status_clr(Z_FLAG);
        }
    }

    // ---- board callbacks ------------------------------------------------

    /// `pci16c5x_read(PORTA)`: `1 | A6<<1 | A5<<2 | A4<<3`.
    fn read_port_a(&self, address: u16) -> u8 {
        1 | if (address & 0x0040) != 0 { 0x02 } else { 0 }
            | if (address & 0x0020) != 0 { 0x04 } else { 0 }
            | if (address & 0x0010) != 0 { 0x08 } else { 0 }
    }

    /// `pci16c5x_read(PORTB)`: A12/A7/A10/A11/A9/A8/A13/A14 -> RB0..RB7.
    fn read_port_b(&self, address: u16) -> u8 {
        let bits = [
            (0x1000u16, 0x01u8), // A12 -> RB0
            (0x0080, 0x02),      // A7 -> RB1
            (0x0400, 0x04),      // A10 -> RB2
            (0x0800, 0x08),      // A11 -> RB3
            (0x0200, 0x10),      // A9 -> RB4
            (0x0100, 0x20),      // A8 -> RB5
            (0x2000, 0x40),      // A13 -> RB6
            (0x4000, 0x80),      // A14 -> RB7
        ];
        let mut value = 0u8;
        for (mask, bit) in bits {
            if (address & mask) != 0 {
                value |= bit;
            }
        }
        value
    }

    /// `pci16c5x_write(PORTA, ...)`: RA0 is `/IRQ`, active low.
    fn write_port_a(&mut self, value: u16) {
        // The `tris` instruction passes `0x1000 | ...`, which keeps the line
        // released just like the original `val & 0x1001` test.
        self.irq = (value & 0x1001) == 0;
    }

    fn write_port_b(&mut self, _value: u16) {}

    fn write_port_c(&mut self, _value: u16) {}

    fn write_port_d(&mut self, _value: u16) {}

    // ---- timer ----------------------------------------------------------

    fn update_timer(&mut self, counts: i32) {
        if (self.option & PSA_FLAG) == 0 {
            self.prescaler = self.prescaler.wrapping_add(counts as u16);
            let rate = 2u16 << (self.option & PS_REG);
            if self.prescaler >= rate {
                let ticks = self.prescaler / rate;
                let value = self.tmr0().wrapping_add(ticks as u8);
                self.set_tmr0(value);
                self.prescaler %= rate;
            }
        } else {
            let value = self.tmr0().wrapping_add(counts as u8);
            self.set_tmr0(value);
        }
    }

    // ---- execution ------------------------------------------------------

    /// `pic16c5x_run()`: one CPU cycle of the PIC's divided clock.
    pub(crate) fn run(&mut self, rom: &[u8], address: u16) {
        self.clock2cycle = self.clock2cycle.wrapping_add(1);
        if (self.clock2cycle & 3) == 0 {
            self.icount += 1;
        }
        while self.icount > 0 {
            if (self.status() & PD_FLAG) == 0 {
                // Sleep mode: the watchdog timer is disabled on this board.
                self.inst_cycles = 1;
            } else {
                self.opcode = read_opcode(rom, self.pc);
                self.pc = self.pc.wrapping_add(1);
                let pcl = self.ram[2].wrapping_add(1);
                self.set_pcl(pcl);
                self.execute(address);
                if (self.option & T0CS_FLAG) == 0 {
                    if self.delay_timer != 0 {
                        self.delay_timer -= 1;
                    } else {
                        let cycles = self.inst_cycles;
                        self.update_timer(cycles);
                    }
                }
            }
            self.icount -= self.inst_cycles;
        }
    }

    fn execute(&mut self, address: u16) {
        let opcode = self.opcode;
        let b0 = (opcode & 0xFF) as u8;
        let high = ((opcode >> 4) & 0xFF) as u8;
        let addr = u32::from(b0 & 0x1F);
        let pos = usize::from((b0 >> 5) & 7);
        if (opcode & 0xFF0) != 0 {
            // Call/goto/retlw are two-cycle instructions, everything else in
            // the main table is one cycle (`s_opcode_main_cycles`).
            self.inst_cycles = if (0x80..=0xBF).contains(&high) { 2 } else { 1 };
            match high {
                0x02 | 0x03 => self.store_reg(addr, self.w),
                0x04 => {
                    self.w = 0;
                    self.status_set(Z_FLAG);
                }
                0x06 | 0x07 => {
                    self.store_reg(addr, 0);
                    self.status_set(Z_FLAG);
                }
                0x08..=0x0B => {
                    let old = self.get_reg(addr, address);
                    self.old_data = old;
                    self.alu = old.wrapping_sub(self.w);
                    let alu = self.alu;
                    self.store_result(addr, alu);
                    self.calc_z();
                    if old < alu {
                        self.status_clr(C_FLAG);
                    } else {
                        self.status_set(C_FLAG);
                    }
                    if (old & 0x0F) < (alu & 0x0F) {
                        self.status_clr(DC_FLAG);
                    } else {
                        self.status_set(DC_FLAG);
                    }
                }
                0x0C..=0x0F => {
                    let value = self.get_reg(addr, address).wrapping_sub(1);
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x10..=0x13 => {
                    let value = self.get_reg(addr, address) | self.w;
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x14..=0x17 => {
                    let value = self.get_reg(addr, address) & self.w;
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x18..=0x1B => {
                    let value = self.get_reg(addr, address) ^ self.w;
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x1C..=0x1F => {
                    let old = self.get_reg(addr, address);
                    self.old_data = old;
                    self.alu = old.wrapping_add(self.w);
                    let alu = self.alu;
                    self.store_result(addr, alu);
                    self.calc_z();
                    if old > alu {
                        self.status_set(C_FLAG);
                    } else {
                        self.status_clr(C_FLAG);
                    }
                    if (old & 0x0F) > (alu & 0x0F) {
                        self.status_set(DC_FLAG);
                    } else {
                        self.status_clr(DC_FLAG);
                    }
                }
                0x20..=0x23 => {
                    let value = self.get_reg(addr, address);
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x24..=0x27 => {
                    let value = !self.get_reg(addr, address);
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x28..=0x2B => {
                    let value = self.get_reg(addr, address).wrapping_add(1);
                    self.alu = value;
                    self.store_result(addr, value);
                    self.calc_z();
                }
                0x2C..=0x2F => {
                    let value = self.get_reg(addr, address).wrapping_sub(1);
                    self.alu = value;
                    self.store_result(addr, value);
                    if self.alu == 0 {
                        self.skip();
                    }
                }
                0x30..=0x33 => {
                    let value = self.get_reg(addr, address);
                    let bit7 = value & 0x80;
                    let mut rotated = value << 1;
                    if (self.status() & C_FLAG) != 0 {
                        rotated |= 1;
                    }
                    self.alu = rotated;
                    self.store_result(addr, rotated);
                    if bit7 != 0 {
                        self.status_set(C_FLAG);
                    } else {
                        self.status_clr(C_FLAG);
                    }
                }
                0x34..=0x37 => {
                    let value = self.get_reg(addr, address);
                    let bit0 = value & 1;
                    let mut rotated = value >> 1;
                    if (self.status() & C_FLAG) != 0 {
                        rotated |= 0x80;
                    }
                    self.alu = rotated;
                    self.store_result(addr, rotated);
                    if bit0 != 0 {
                        self.status_set(C_FLAG);
                    } else {
                        self.status_clr(C_FLAG);
                    }
                }
                0x38..=0x3B => {
                    let value = self.get_reg(addr, address);
                    self.alu = ((value << 4) & 0xF0) | ((value >> 4) & 0x0F);
                    let alu = self.alu;
                    self.store_result(addr, alu);
                }
                0x3C..=0x3F => {
                    let value = self.get_reg(addr, address).wrapping_add(1);
                    self.alu = value;
                    self.store_result(addr, value);
                    if self.alu == 0 {
                        self.skip();
                    }
                }
                0x40..=0x4F => {
                    let alu = self.get_reg(addr, address) & BIT_CLR[pos];
                    self.alu = alu;
                    self.store_reg(addr, alu);
                }
                0x50..=0x5F => {
                    let alu = self.get_reg(addr, address) | BIT_SET[pos];
                    self.alu = alu;
                    self.store_reg(addr, alu);
                }
                0x60..=0x6F => {
                    if (self.get_reg(addr, address) & BIT_SET[pos]) == 0 {
                        self.skip();
                    }
                }
                0x70..=0x7F => {
                    if (self.get_reg(addr, address) & BIT_SET[pos]) == BIT_SET[pos] {
                        self.skip();
                    }
                }
                0x80..=0x8F => {
                    self.w = b0;
                    self.pc = self.stack[1] & 0x07FF;
                    self.stack[1] = self.stack[0];
                    let pcl = (self.pc & 0xFF) as u8;
                    self.set_pcl(pcl);
                }
                0x90..=0x9F => {
                    self.stack[0] = self.stack[1];
                    self.stack[1] = self.pc & 0x07FF;
                    self.pc = ((u16::from(self.status() & PA_REG) << 4) | u16::from(b0)) & 0x06FF;
                    let pcl = (self.pc & 0xFF) as u8;
                    self.set_pcl(pcl);
                }
                0xA0..=0xBF => {
                    self.pc = ((u16::from(self.status() & PA_REG) << 4) | (opcode & 0x01FF)) & 0x07FF;
                    let pcl = (self.pc & 0xFF) as u8;
                    self.set_pcl(pcl);
                }
                0xC0..=0xCF => self.w = b0,
                0xD0..=0xDF => {
                    let alu = self.w | b0;
                    self.alu = alu;
                    self.w = alu;
                    self.calc_z();
                }
                0xE0..=0xEF => {
                    let alu = self.w & b0;
                    self.alu = alu;
                    self.w = alu;
                    self.calc_z();
                }
                _ => {
                    let alu = self.w ^ b0;
                    self.alu = alu;
                    self.w = alu;
                    self.calc_z();
                }
            }
        } else {
            // `0x00?` opcodes: nop/option/sleep/clrwdt/tris.
            self.inst_cycles = 1;
            match b0 & 0x1F {
                0x02 => self.option = self.w & (T0CS_FLAG | 0x10 | PSA_FLAG | PS_REG),
                0x03 => {
                    self.status_set(TO_FLAG);
                    self.status_clr(PD_FLAG);
                }
                0x04 => {
                    if (self.option & PSA_FLAG) != 0 {
                        self.prescaler = 0;
                    }
                    self.status_set(TO_FLAG | PD_FLAG);
                }
                0x05 => {
                    let tris = self.w;
                    if self.tris_a != tris {
                        self.tris_a = tris | 0xF0;
                        let value = 0x1000u16 | u16::from(self.porta() & !self.tris_a & 0x0F);
                        self.write_port_a(value);
                    }
                }
                0x06 => {
                    let tris = self.w;
                    if self.tris_b != tris {
                        self.tris_b = tris;
                        let value = 0x1000u16 | u16::from(self.portb() & !self.tris_b);
                        self.write_port_b(value);
                    }
                }
                0x07 => {
                    let tris = self.w;
                    if self.tris_c != tris {
                        self.tris_c = tris;
                        let value = 0x1000u16 | u16::from(self.portc() & !self.tris_c);
                        self.write_port_c(value);
                    }
                }
                _ => {}
            }
        }
    }

    fn skip(&mut self) {
        self.pc = self.pc.wrapping_add(1);
        let pcl = (self.pc & 0xFF) as u8;
        self.set_pcl(pcl);
        self.inst_cycles += 1;
    }

    // ---- persistence ----------------------------------------------------

    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_u16(self.pc);
        w.write_u8(self.w);
        w.write_u8(self.option);
        w.write_u8(self.alu);
        w.write_u8(self.tris_a);
        w.write_u8(self.tris_b);
        w.write_u8(self.tris_c);
        w.write_u16(self.stack[0]);
        w.write_u16(self.stack[1]);
        w.write_u16(self.prescaler);
        w.write_u16(self.opcode);
        w.write_bytes(&self.ram);
        w.write_i32(self.icount);
        w.write_i32(self.delay_timer);
        w.write_u8(self.old_data);
        w.write_i32(self.inst_cycles);
        w.write_i32(self.clock2cycle);
        w.write_bool(self.irq);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        self.pc = r.read_u16()?;
        self.w = r.read_u8()?;
        self.option = r.read_u8()?;
        self.alu = r.read_u8()?;
        self.tris_a = r.read_u8()?;
        self.tris_b = r.read_u8()?;
        self.tris_c = r.read_u8()?;
        self.stack[0] = r.read_u16()?;
        self.stack[1] = r.read_u16()?;
        self.prescaler = r.read_u16()?;
        self.opcode = r.read_u16()?;
        r.read_into(&mut self.ram)?;
        self.icount = r.read_i32()?;
        self.delay_timer = r.read_i32()?;
        self.old_data = r.read_u8()?;
        self.inst_cycles = r.read_i32()?;
        self.clock2cycle = r.read_i32()?;
        self.irq = r.read_bool()?;
        Ok(())
    }
}

/// `M_RDOP(A)`: one little-endian program word, masked by the 9-bit ROM size.
fn read_opcode(rom: &[u8], addr: u16) -> u16 {
    let index = usize::from(addr & ROM_MASK) * 2;
    let low = rom.get(index).copied().unwrap_or(0);
    let high = rom.get(index + 1).copied().unwrap_or(0);
    u16::from(low) | (u16::from(high) << 8)
}
