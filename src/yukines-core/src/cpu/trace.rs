//! nestest.log-compatible instruction tracing.

use super::ops::{MNEMONICS, M_ABX, M_ABY, M_ABS, M_ACC, M_IMM, M_IND, M_INDX, M_INDY, M_JMP, M_JSR,
    M_REL, M_ZP, M_ZPX, M_ZPY, OP_MODES};
use super::Cpu6502;
use crate::bus::Bus;

/// Registers captured before an instruction executes.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TraceState {
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub p: u8,
    pub cycle: i64,
    pub scanline: i32,
    pub dot: i32,
    pub op: u8,
    pub len: u8,
    pub b1: u8,
    pub b2: u8,
    pub addr: u16,
    pub val: u8,
    pub ptr_zp: u16,
    pub ptr_target: u16,
}

impl TraceState {
    /// Captures the pre-instruction register state.
    pub(super) fn begin(cpu: &Cpu6502, bus: &Bus) -> TraceState {
        TraceState {
            pc: cpu.pc,
            a: cpu.a,
            x: cpu.x,
            y: cpu.y,
            s: cpu.s,
            p: cpu.p(),
            cycle: cpu.cycle,
            scanline: bus.ppu.scanline,
            dot: bus.ppu.dot,
            op: 0,
            len: 0,
            b1: 0,
            b2: 0,
            addr: 0,
            val: 0,
            ptr_zp: 0,
            ptr_target: 0,
        }
    }

    /// Formats the post-instruction trace line (nestest layout).
    pub(super) fn format(&mut self, bus: &Bus) -> String {
        let len = self.len;
        if len >= 2 {
            self.b1 = bus.peek(self.pc.wrapping_add(1));
        }
        if len >= 3 {
            self.b2 = bus.peek(self.pc.wrapping_add(2));
        }

        let m = MNEMONICS[self.op as usize];
        let mode = OP_MODES[self.op as usize];
        let operand = match mode {
            M_IMM => format!("#${:02X}", self.val),
            M_ZP => format!("${:02X} = {:02X}", self.addr, self.val),
            M_ZPX => format!("${:02X},X @ {:02X} = {:02X}", self.b1, self.addr, self.val),
            M_ZPY => format!("${:02X},Y @ {:02X} = {:02X}", self.b1, self.addr, self.val),
            M_ABS => format!("${:04X} = {:02X}", self.addr, self.val),
            M_ABX => format!(
                "${:04X},X @ {:04X} = {:02X}",
                self.addr.wrapping_sub(self.x as u16),
                self.addr,
                self.val
            ),
            M_ABY => format!(
                "${:04X},Y @ {:04X} = {:02X}",
                self.addr.wrapping_sub(self.y as u16),
                self.addr,
                self.val
            ),
            M_INDX => format!(
                "(${:02X},X) @ {:02X} = {:04X} = {:02X}",
                self.b1, self.ptr_zp, self.ptr_target, self.val
            ),
            M_INDY => format!(
                "(${:02X}),Y = {:04X} @ {:04X} = {:02X}",
                self.b1, self.ptr_target, self.addr, self.val
            ),
            M_IND => format!("(${:04X}) = {:04X}", self.addr, self.ptr_target),
            M_JMP | M_JSR | M_REL => format!("${:04X}", self.addr),
            M_ACC => "A".to_string(),
            _ => String::new(),
        };

        let disasm = if operand.is_empty() {
            m.to_string()
        } else {
            format!("{m} {operand}")
        };

        let mut bytes_field = match len {
            1 => format!("{:02X}", self.op),
            2 => format!("{:02X} {:02X}", self.op, self.b1),
            _ => format!("{:02X} {:02X} {:02X}", self.op, self.b1, self.b2),
        };
        let width = if m.starts_with('*') { 9 } else { 10 };
        while bytes_field.len() < width {
            bytes_field.push(' ');
        }

        let mut left = format!("{:04X}  {bytes_field}{disasm}", self.pc);
        while left.len() < 48 {
            left.push(' ');
        }

        format!(
            "{left}A:{:02X} X:{:02X} Y:{:02X} P:{:02X} SP:{:02X} PPU:{:>3},{:>3} CYC:{}",
            self.a, self.x, self.y, self.p, self.s, self.scanline, self.dot, self.cycle
        )
    }
}
