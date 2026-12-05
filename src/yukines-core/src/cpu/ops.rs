//! Opcode metadata: addressing modes, instruction lengths and nestest mnemonic
//! names (including the stable unofficial mnemonics).

/// Addressed operand shapes used by the nestest trace formatter.
pub const M_IMP: u8 = 0;
pub const M_IMM: u8 = 1;
pub const M_ZP: u8 = 2;
pub const M_ZPX: u8 = 3;
pub const M_ZPY: u8 = 4;
pub const M_ABS: u8 = 5;
pub const M_ABX: u8 = 6;
pub const M_ABY: u8 = 7;
pub const M_INDX: u8 = 8;
pub const M_INDY: u8 = 9;
pub const M_IND: u8 = 10;
pub const M_REL: u8 = 11;
pub const M_ACC: u8 = 12;
pub const M_JMP: u8 = 13;
pub const M_JSR: u8 = 14;

/// Addressing mode per opcode (mirrors `Cpu6502.BuildModes`).
pub const OP_MODES: [u8; 256] = build_modes();

/// Instruction length per opcode in bytes.
pub const OP_LENGTHS: [u8; 256] = build_lengths();

/// nestest-compatible mnemonic per opcode.
pub const MNEMONICS: [&str; 256] = [
    "BRK", "ORA", "*JAM", "*SLO", "*NOP", "ORA", "ASL", "*SLO", "PHP", "ORA", "ASL", "*ANC",
    "*NOP", "ORA", "ASL", "*SLO", "BPL", "ORA", "*JAM", "*SLO", "*NOP", "ORA", "ASL", "*SLO", "CLC",
    "ORA", "*NOP", "*SLO", "*NOP", "ORA", "ASL", "*SLO", "JSR", "AND", "*JAM", "*RLA", "BIT", "AND",
    "ROL", "*RLA", "PLP", "AND", "ROL", "*ANC", "BIT", "AND", "ROL", "*RLA", "BMI", "AND", "*JAM",
    "*RLA", "*NOP", "AND", "ROL", "*RLA", "SEC", "AND", "*NOP", "*RLA", "*NOP", "AND", "ROL",
    "*RLA", "RTI", "EOR", "*JAM", "*SRE", "*NOP", "EOR", "LSR", "*SRE", "PHA", "EOR", "LSR",
    "*ALR", "JMP", "EOR", "LSR", "*SRE", "BVC", "EOR", "*JAM", "*SRE", "*NOP", "EOR", "LSR", "*SRE",
    "CLI", "EOR", "*NOP", "*SRE", "*NOP", "EOR", "LSR", "*SRE", "RTS", "ADC", "*JAM", "*RRA", "*NOP",
    "ADC", "ROR", "*RRA", "PLA", "ADC", "ROR", "*ARR", "JMP", "ADC", "ROR", "*RRA", "BVS", "ADC",
    "*JAM", "*RRA", "*NOP", "ADC", "ROR", "*RRA", "SEI", "ADC", "*NOP", "*RRA", "*NOP", "ADC", "ROR",
    "*RRA", "*NOP", "STA", "*JAM", "*SAX", "STY", "STA", "STX", "*SAX", "DEY", "*NOP", "TXA", "*XAA",
    "STY", "STA", "STX", "*SAX", "BCC", "STA", "*JAM", "*SHA", "STY", "STA", "STX", "*SAX", "TYA",
    "STA", "TXS", "*TAS", "*SHY", "STA", "*SHX", "*SHA", "LDY", "LDA", "LDX", "*LAX", "LDY", "LDA",
    "LDX", "*LAX", "TAY", "LDA", "TAX", "*LXA", "LDY", "LDA", "LDX", "*LAX", "BCS", "LDA", "*JAM",
    "*LAX", "LDY", "LDA", "LDX", "*LAX", "CLV", "LDA", "TSX", "*LAS", "LDY", "LDA", "LDX", "*LAX",
    "CPY", "CMP", "*NOP", "*DCP", "CPY", "CMP", "DEC", "*DCP", "INY", "CMP", "DEX", "*AXS", "CPY",
    "CMP", "DEC", "*DCP", "BNE", "CMP", "*JAM", "*DCP", "*NOP", "CMP", "DEC", "*DCP", "CLD", "CMP",
    "*NOP", "*DCP", "*NOP", "CMP", "DEC", "*DCP", "CPX", "SBC", "*NOP", "*ISB", "CPX", "SBC", "INC",
    "*ISB", "INX", "SBC", "NOP", "*SBC", "CPX", "SBC", "INC", "*ISB", "BEQ", "SBC", "*JAM", "*ISB",
    "*NOP", "SBC", "INC", "*ISB", "SED", "SBC", "*NOP", "*ISB", "*NOP", "SBC", "INC", "*ISB",
];

const fn build_modes() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut op = 0usize;
    while op < 256 {
        let hi = (op >> 4) as u8;
        let lo = (op & 0x0F) as u8;
        let mut v;
        if (hi & 1) == 0 {
            // even rows
            v = match lo {
                0x00 => {
                    if hi == 8 || hi == 10 || hi == 12 || hi == 14 {
                        M_IMM
                    } else {
                        M_IMP
                    }
                }
                0x01 => M_INDX,
                0x02 => {
                    if op == 0xA2 {
                        M_IMM
                    } else {
                        M_IMP
                    }
                }
                0x03 => M_INDX,
                0x04..=0x07 => M_ZP,
                0x08 => M_IMP,
                0x09 => M_IMM,
                0x0A => {
                    if hi <= 6 {
                        M_ACC
                    } else {
                        M_IMP
                    }
                }
                0x0B => M_IMM,
                0x0C => {
                    if hi == 6 {
                        M_IND
                    } else {
                        M_ABS
                    }
                }
                0x0D..=0x0F => M_ABS,
                _ => M_IMP,
            };
            if op == 0x20 {
                v = M_JSR;
            }
            if op == 0x4C {
                v = M_JMP;
            }
        } else {
            // odd rows
            v = match lo {
                0x00 => M_REL,
                0x01 => M_INDY,
                0x02 => M_IMP,
                0x03 => M_INDY,
                0x04..=0x07 => M_ZPX,
                0x08 => M_IMP,
                0x09 => M_ABY,
                0x0A => M_IMP,
                0x0B => M_ABY,
                0x0C..=0x0F => M_ABX,
                _ => M_IMP,
            };
            if (lo == 0x06 || lo == 0x07) && (hi == 9 || hi == 11) {
                v = M_ZPY; // STX/LDX/SAX/LAX zp,Y
            }
            if lo == 0x0B && hi == 9 {
                v = M_ABY; // TAS abs,Y
            }
            if lo == 0x0E && hi == 9 {
                v = M_ABY; // SHX abs,Y
            }
            if lo == 0x0F && hi == 9 {
                v = M_ABY; // SHA abs,Y
            }
            if lo == 0x0C && hi == 9 {
                v = M_ABX; // SHY abs,X
            }
            if (lo == 0x0E || lo == 0x0F || lo == 0x0B) && hi == 11 {
                v = M_ABY; // LDX/LAX/LAS abs,Y
            }
        }
        t[op] = v;
        op += 1;
    }
    t
}

const fn build_lengths() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut op = 0usize;
    while op < 256 {
        t[op] = match OP_MODES[op] {
            M_IMP | M_ACC => 1,
            M_IMM | M_ZP | M_ZPX | M_ZPY | M_INDX | M_INDY | M_REL => 2,
            _ => 3,
        };
        op += 1;
    }
    t
}
