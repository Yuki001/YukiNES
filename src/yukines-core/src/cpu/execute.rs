//! The 256-entry opcode dispatch (official + unofficial instructions).

use super::*;

impl Cpu6502 {
    pub(crate) fn execute(&mut self, bus: &mut impl InstructionBus, op: u8) {
        match op {
            // ---------------- Row 0x00 ----------------
            0x00 => {
                let _ = self.fetch(bus);
                self.interrupt(bus, 0xFFFE, true);
            }
            0x01 => {
                let v = self.read_indx(bus);
                self.ora(v);
            }
            0x02 => self.jam(bus),
            0x03 => self.rmw_indx(bus, RmwOp::Slo),
            0x04 => {
                let _ = self.read_zp(bus);
            }
            0x05 => {
                let v = self.read_zp(bus);
                self.ora(v);
            }
            0x06 => self.rmw_zp(bus, RmwOp::Asl),
            0x07 => self.rmw_zp(bus, RmwOp::Slo),
            0x08 => {
                self.op_imp(bus);
                let p = self.p() | 0x10;
                self.push(bus, p);
            }
            0x09 => {
                let v = self.op_imm(bus);
                self.ora(v);
            }
            0x0A => {
                self.op_imp(bus);
                self.a = self.asl(self.a);
            }
            0x0B => {
                let v = self.op_imm(bus);
                self.anc(v);
            }
            0x0C => {
                let _ = self.read_abs(bus);
            }
            0x0D => {
                let v = self.read_abs(bus);
                self.ora(v);
            }
            0x0E => self.rmw_abs(bus, RmwOp::Asl),
            0x0F => self.rmw_abs(bus, RmwOp::Slo),

            // ---------------- Row 0x10 ----------------
            0x10 => {
                let cond = !self.n;
                self.branch(bus, cond);
            }
            0x11 => {
                let v = self.read_indy(bus);
                self.ora(v);
            }
            0x12 => self.jam(bus),
            0x13 => self.rmw_indy(bus, RmwOp::Slo),
            0x14 => {
                let _ = self.read_zpx(bus);
            }
            0x15 => {
                let v = self.read_zpx(bus);
                self.ora(v);
            }
            0x16 => self.rmw_zpx(bus, RmwOp::Asl),
            0x17 => self.rmw_zpx(bus, RmwOp::Slo),
            0x18 => {
                self.op_imp(bus);
                self.c = false;
            }
            0x19 => {
                let (v, _) = self.op_abs_y(bus);
                self.ora(v);
            }
            0x1A => self.op_imp(bus),
            0x1B => self.rmw_abs_y(bus, RmwOp::Slo),
            0x1C => {
                let _ = self.op_abs_x(bus);
            }
            0x1D => {
                let (v, _) = self.op_abs_x(bus);
                self.ora(v);
            }
            0x1E => self.rmw_abs_x(bus, RmwOp::Asl),
            0x1F => self.rmw_abs_x(bus, RmwOp::Slo),

            // ---------------- Row 0x20 ----------------
            0x20 => self.jsr(bus),
            0x21 => {
                let v = self.read_indx(bus);
                self.and(v);
            }
            0x22 => self.jam(bus),
            0x23 => self.rmw_indx(bus, RmwOp::Rla),
            0x24 => {
                let v = self.read_zp(bus);
                self.bit(v);
            }
            0x25 => {
                let v = self.read_zp(bus);
                self.and(v);
            }
            0x26 => self.rmw_zp(bus, RmwOp::Rol),
            0x27 => self.rmw_zp(bus, RmwOp::Rla),
            0x28 => {
                let pc = self.pc;
                let _ = self.read(bus, pc);
                let sp = 0x0100 | self.s as u16;
                let _ = self.read(bus, sp); // stack dummy read (RDY/DMA-sensitive)
                self.poll_interrupts(bus);
                let v = self.pull(bus);
                self.set_p(v);
            }
            0x29 => {
                let v = self.op_imm(bus);
                self.and(v);
            }
            0x2A => {
                self.op_imp(bus);
                self.a = self.rol(self.a);
            }
            0x2B => {
                let v = self.op_imm(bus);
                self.anc(v);
            }
            0x2C => {
                let v = self.read_abs(bus);
                self.bit(v);
            }
            0x2D => {
                let v = self.read_abs(bus);
                self.and(v);
            }
            0x2E => self.rmw_abs(bus, RmwOp::Rol),
            0x2F => self.rmw_abs(bus, RmwOp::Rla),

            // ---------------- Row 0x30 ----------------
            0x30 => {
                let cond = self.n;
                self.branch(bus, cond);
            }
            0x31 => {
                let v = self.read_indy(bus);
                self.and(v);
            }
            0x32 => self.jam(bus),
            0x33 => self.rmw_indy(bus, RmwOp::Rla),
            0x34 => {
                let _ = self.read_zpx(bus);
            }
            0x35 => {
                let v = self.read_zpx(bus);
                self.and(v);
            }
            0x36 => self.rmw_zpx(bus, RmwOp::Rol),
            0x37 => self.rmw_zpx(bus, RmwOp::Rla),
            0x38 => {
                self.op_imp(bus);
                self.c = true;
            }
            0x39 => {
                let (v, _) = self.op_abs_y(bus);
                self.and(v);
            }
            0x3A => self.op_imp(bus),
            0x3B => self.rmw_abs_y(bus, RmwOp::Rla),
            0x3C => {
                let _ = self.op_abs_x(bus);
            }
            0x3D => {
                let (v, _) = self.op_abs_x(bus);
                self.and(v);
            }
            0x3E => self.rmw_abs_x(bus, RmwOp::Rol),
            0x3F => self.rmw_abs_x(bus, RmwOp::Rla),

            // ---------------- Row 0x40 ----------------
            0x40 => {
                let pc = self.pc;
                let _ = self.read(bus, pc);
                let sp = 0x0100 | self.s as u16;
                let _ = self.read(bus, sp);
                let p = self.pull(bus);
                self.set_p(p);
                let lo = self.pull(bus);
                self.poll_interrupts(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x41 => {
                let v = self.read_indx(bus);
                self.eor(v);
            }
            0x42 => self.jam(bus),
            0x43 => self.rmw_indx(bus, RmwOp::Sre),
            0x44 => {
                let _ = self.read_zp(bus);
            }
            0x45 => {
                let v = self.read_zp(bus);
                self.eor(v);
            }
            0x46 => self.rmw_zp(bus, RmwOp::Lsr),
            0x47 => self.rmw_zp(bus, RmwOp::Sre),
            0x48 => {
                self.op_imp(bus);
                let a = self.a;
                self.push(bus, a);
            }
            0x49 => {
                let v = self.op_imm(bus);
                self.eor(v);
            }
            0x4A => {
                self.op_imp(bus);
                self.a = self.lsr(self.a);
            }
            0x4B => {
                let v = self.op_imm(bus);
                self.alr(v);
            }
            0x4C => {
                let lo = self.fetch(bus);
                self.poll_interrupts(bus);
                let hi = self.fetch(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
                self.trace.addr = self.pc;
            }
            0x4D => {
                let v = self.read_abs(bus);
                self.eor(v);
            }
            0x4E => self.rmw_abs(bus, RmwOp::Lsr),
            0x4F => self.rmw_abs(bus, RmwOp::Sre),

            // ---------------- Row 0x50 ----------------
            0x50 => {
                let cond = !self.v;
                self.branch(bus, cond);
            }
            0x51 => {
                let v = self.read_indy(bus);
                self.eor(v);
            }
            0x52 => self.jam(bus),
            0x53 => self.rmw_indy(bus, RmwOp::Sre),
            0x54 => {
                let _ = self.read_zpx(bus);
            }
            0x55 => {
                let v = self.read_zpx(bus);
                self.eor(v);
            }
            0x56 => self.rmw_zpx(bus, RmwOp::Lsr),
            0x57 => self.rmw_zpx(bus, RmwOp::Sre),
            0x58 => {
                self.op_imp(bus);
                self.i = false;
            }
            0x59 => {
                let (v, _) = self.op_abs_y(bus);
                self.eor(v);
            }
            0x5A => self.op_imp(bus),
            0x5B => self.rmw_abs_y(bus, RmwOp::Sre),
            0x5C => {
                let _ = self.op_abs_x(bus);
            }
            0x5D => {
                let (v, _) = self.op_abs_x(bus);
                self.eor(v);
            }
            0x5E => self.rmw_abs_x(bus, RmwOp::Lsr),
            0x5F => self.rmw_abs_x(bus, RmwOp::Sre),

            // ---------------- Row 0x60 ----------------
            0x60 => {
                let pc = self.pc;
                let _ = self.read(bus, pc);
                let sp = 0x0100 | self.s as u16;
                let _ = self.read(bus, sp);
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.poll_interrupts(bus);
                let ret = u16::from_le_bytes([lo, hi]);
                let _ = self.read(bus, ret); // final dummy read before incrementing PC
                self.pc = ret.wrapping_add(1);
            }
            0x61 => {
                let v = self.read_indx(bus);
                self.adc(v);
            }
            0x62 => self.jam(bus),
            0x63 => self.rmw_indx(bus, RmwOp::Rra),
            0x64 => {
                let _ = self.read_zp(bus);
            }
            0x65 => {
                let v = self.read_zp(bus);
                self.adc(v);
            }
            0x66 => self.rmw_zp(bus, RmwOp::Ror),
            0x67 => self.rmw_zp(bus, RmwOp::Rra),
            0x68 => {
                let pc = self.pc;
                let _ = self.read(bus, pc);
                let sp = 0x0100 | self.s as u16;
                let _ = self.read(bus, sp); // stack dummy read (RDY/DMA-sensitive)
                self.poll_interrupts(bus);
                self.a = self.pull(bus);
                self.set_nz(self.a);
            }
            0x69 => {
                let v = self.op_imm(bus);
                self.adc(v);
            }
            0x6A => {
                self.op_imp(bus);
                self.a = self.ror(self.a);
            }
            0x6B => {
                let v = self.op_imm(bus);
                self.arr(v);
            }
            0x6C => {
                let p = self.addr_abs(bus);
                let lo = self.read(bus, p);
                self.poll_interrupts(bus);
                let hi_addr = (p & 0xFF00) | (p.wrapping_add(1) & 0x00FF);
                let hi = self.read(bus, hi_addr);
                if p == 0xFFFC {
                    bus.observe_reset_jump(self.pc);
                }
                self.pc = u16::from_le_bytes([lo, hi]);
                self.trace.ptr_target = self.pc;
            }
            0x6D => {
                let v = self.read_abs(bus);
                self.adc(v);
            }
            0x6E => self.rmw_abs(bus, RmwOp::Ror),
            0x6F => self.rmw_abs(bus, RmwOp::Rra),

            // ---------------- Row 0x70 ----------------
            0x70 => {
                let cond = self.v;
                self.branch(bus, cond);
            }
            0x71 => {
                let v = self.read_indy(bus);
                self.adc(v);
            }
            0x72 => self.jam(bus),
            0x73 => self.rmw_indy(bus, RmwOp::Rra),
            0x74 => {
                let _ = self.read_zpx(bus);
            }
            0x75 => {
                let v = self.read_zpx(bus);
                self.adc(v);
            }
            0x76 => self.rmw_zpx(bus, RmwOp::Ror),
            0x77 => self.rmw_zpx(bus, RmwOp::Rra),
            0x78 => {
                self.op_imp(bus);
                self.i = true;
            }
            0x79 => {
                let (v, _) = self.op_abs_y(bus);
                self.adc(v);
            }
            0x7A => self.op_imp(bus),
            0x7B => self.rmw_abs_y(bus, RmwOp::Rra),
            0x7C => {
                let _ = self.op_abs_x(bus);
            }
            0x7D => {
                let (v, _) = self.op_abs_x(bus);
                self.adc(v);
            }
            0x7E => self.rmw_abs_x(bus, RmwOp::Ror),
            0x7F => self.rmw_abs_x(bus, RmwOp::Rra),

            // ---------------- Row 0x80 ----------------
            0x80 => {
                let _ = self.op_imm(bus);
            }
            0x81 => {
                let a = self.a;
                self.st_indx(bus, a);
            }
            0x82 => {
                let _ = self.op_imm(bus);
            }
            0x83 => {
                let v = self.a & self.x;
                self.st_indx(bus, v);
            }
            0x84 => {
                let y = self.y;
                self.st_zp(bus, y);
            }
            0x85 => {
                let a = self.a;
                self.st_zp(bus, a);
            }
            0x86 => {
                let x = self.x;
                self.st_zp(bus, x);
            }
            0x87 => {
                let v = self.a & self.x;
                self.st_zp(bus, v);
            }
            0x88 => {
                self.op_imp(bus);
                self.y = self.y.wrapping_sub(1);
                self.set_nz(self.y);
            }
            0x89 => {
                let _ = self.op_imm(bus);
            }
            0x8A => {
                self.op_imp(bus);
                self.a = self.x;
                self.set_nz(self.a);
            }
            0x8B => {
                let v = self.op_imm(bus);
                self.a = self.x & v;
                self.set_nz(self.a);
            }
            0x8C => {
                let y = self.y;
                self.st_abs(bus, y);
            }
            0x8D => {
                let a = self.a;
                self.st_abs(bus, a);
            }
            0x8E => {
                let x = self.x;
                self.st_abs(bus, x);
            }
            0x8F => {
                let v = self.a & self.x;
                self.st_abs(bus, v);
            }

            // ---------------- Row 0x90 ----------------
            0x90 => {
                let cond = !self.c;
                self.branch(bus, cond);
            }
            0x91 => {
                let a = self.a;
                self.st_indy(bus, a);
            }
            0x92 => self.jam(bus),
            0x93 => self.unoff_store_ind_y(bus),
            0x94 => {
                let y = self.y;
                self.st_zpx(bus, y);
            }
            0x95 => {
                let a = self.a;
                self.st_zpx(bus, a);
            }
            0x96 => {
                let x = self.x;
                self.st_zpy(bus, x);
            }
            0x97 => {
                let v = self.a & self.x;
                self.st_zpy(bus, v);
            }
            0x98 => {
                self.op_imp(bus);
                self.a = self.y;
                self.set_nz(self.a);
            }
            0x99 => {
                let a = self.a;
                self.st_abs_y(bus, a);
            }
            0x9A => {
                self.op_imp(bus);
                self.s = self.x;
            }
            0x9B => {
                self.s = self.a & self.x;
                let s = self.s;
                self.unoff_store_abs_y(bus, s, true);
            }
            0x9C => {
                let y = self.y;
                self.unoff_store_abs_x(bus, y);
            }
            0x9D => {
                let a = self.a;
                self.st_abs_x(bus, a);
            }
            0x9E => {
                let x = self.x;
                self.unoff_store_abs_y(bus, x, false);
            }
            0x9F => {
                let v = self.a & self.x;
                self.unoff_store_abs_y(bus, v, true);
            }

            // ---------------- Row 0xA0 ----------------
            0xA0 => {
                self.y = self.op_imm(bus);
                self.set_nz(self.y);
            }
            0xA1 => {
                self.a = self.read_indx(bus);
                self.set_nz(self.a);
            }
            0xA2 => {
                self.x = self.op_imm(bus);
                self.set_nz(self.x);
            }
            0xA3 => {
                let v = self.read_indx(bus);
                self.lax(v);
            }
            0xA4 => {
                self.y = self.read_zp(bus);
                self.set_nz(self.y);
            }
            0xA5 => {
                self.a = self.read_zp(bus);
                self.set_nz(self.a);
            }
            0xA6 => {
                self.x = self.read_zp(bus);
                self.set_nz(self.x);
            }
            0xA7 => {
                let v = self.read_zp(bus);
                self.lax(v);
            }
            0xA8 => {
                self.op_imp(bus);
                self.y = self.a;
                self.set_nz(self.y);
            }
            0xA9 => {
                self.a = self.op_imm(bus);
                self.set_nz(self.a);
            }
            0xAA => {
                self.op_imp(bus);
                self.x = self.a;
                self.set_nz(self.x);
            }
            0xAB => {
                let v = self.op_imm(bus);
                self.a = v;
                self.x = v;
                self.set_nz(v);
            }
            0xAC => {
                self.y = self.read_abs(bus);
                self.set_nz(self.y);
            }
            0xAD => {
                self.a = self.read_abs(bus);
                self.set_nz(self.a);
            }
            0xAE => {
                self.x = self.read_abs(bus);
                self.set_nz(self.x);
            }
            0xAF => {
                let v = self.read_abs(bus);
                self.lax(v);
            }

            // ---------------- Row 0xB0 ----------------
            0xB0 => {
                let cond = self.c;
                self.branch(bus, cond);
            }
            0xB1 => {
                self.a = self.read_indy(bus);
                self.set_nz(self.a);
            }
            0xB2 => self.jam(bus),
            0xB3 => {
                let v = self.read_indy(bus);
                self.lax(v);
            }
            0xB4 => {
                self.y = self.read_zpx(bus);
                self.set_nz(self.y);
            }
            0xB5 => {
                self.a = self.read_zpx(bus);
                self.set_nz(self.a);
            }
            0xB6 => {
                self.x = self.read_zpy(bus);
                self.set_nz(self.x);
            }
            0xB7 => {
                let v = self.read_zpy(bus);
                self.lax(v);
            }
            0xB8 => {
                self.op_imp(bus);
                self.v = false;
            }
            0xB9 => {
                let (v, _) = self.op_abs_y(bus);
                self.a = v;
                self.set_nz(self.a);
            }
            0xBA => {
                self.op_imp(bus);
                self.x = self.s;
                self.set_nz(self.x);
            }
            0xBB => {
                let (v, _) = self.op_abs_y(bus);
                let t = v & self.s;
                self.a = t;
                self.x = t;
                self.s = t;
                self.set_nz(t);
            }
            0xBC => {
                let (v, _) = self.op_abs_x(bus);
                self.y = v;
                self.set_nz(self.y);
            }
            0xBD => {
                let (v, _) = self.op_abs_x(bus);
                self.a = v;
                self.set_nz(self.a);
            }
            0xBE => {
                let (v, _) = self.op_abs_y(bus);
                self.x = v;
                self.set_nz(self.x);
            }
            0xBF => {
                let (v, _) = self.op_abs_y(bus);
                self.lax(v);
            }

            // ---------------- Row 0xC0 ----------------
            0xC0 => {
                let v = self.op_imm(bus);
                let y = self.y;
                self.cmp(y, v);
            }
            0xC1 => {
                let v = self.read_indx(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xC2 => {
                let _ = self.op_imm(bus);
            }
            0xC3 => self.rmw_indx(bus, RmwOp::Dcp),
            0xC4 => {
                let v = self.read_zp(bus);
                let y = self.y;
                self.cmp(y, v);
            }
            0xC5 => {
                let v = self.read_zp(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xC6 => self.rmw_zp(bus, RmwOp::Dec),
            0xC7 => self.rmw_zp(bus, RmwOp::Dcp),
            0xC8 => {
                self.op_imp(bus);
                self.y = self.y.wrapping_add(1);
                self.set_nz(self.y);
            }
            0xC9 => {
                let v = self.op_imm(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xCA => {
                self.op_imp(bus);
                self.x = self.x.wrapping_sub(1);
                self.set_nz(self.x);
            }
            0xCB => {
                let v = self.op_imm(bus);
                let t = self.a & self.x;
                self.c = t >= v;
                self.x = t.wrapping_sub(v);
                self.set_nz(self.x);
            }
            0xCC => {
                let v = self.read_abs(bus);
                let y = self.y;
                self.cmp(y, v);
            }
            0xCD => {
                let v = self.read_abs(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xCE => self.rmw_abs(bus, RmwOp::Dec),
            0xCF => self.rmw_abs(bus, RmwOp::Dcp),

            // ---------------- Row 0xD0 ----------------
            0xD0 => {
                let cond = !self.z;
                self.branch(bus, cond);
            }
            0xD1 => {
                let v = self.read_indy(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xD2 => self.jam(bus),
            0xD3 => self.rmw_indy(bus, RmwOp::Dcp),
            0xD4 => {
                let _ = self.read_zpx(bus);
            }
            0xD5 => {
                let v = self.read_zpx(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xD6 => self.rmw_zpx(bus, RmwOp::Dec),
            0xD7 => self.rmw_zpx(bus, RmwOp::Dcp),
            0xD8 => {
                self.op_imp(bus);
                self.d = false;
            }
            0xD9 => {
                let (v, _) = self.op_abs_y(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xDA => self.op_imp(bus),
            0xDB => self.rmw_abs_y(bus, RmwOp::Dcp),
            0xDC => {
                let _ = self.op_abs_x(bus);
            }
            0xDD => {
                let (v, _) = self.op_abs_x(bus);
                let a = self.a;
                self.cmp(a, v);
            }
            0xDE => self.rmw_abs_x(bus, RmwOp::Dec),
            0xDF => self.rmw_abs_x(bus, RmwOp::Dcp),

            // ---------------- Row 0xE0 ----------------
            0xE0 => {
                let v = self.op_imm(bus);
                let x = self.x;
                self.cmp(x, v);
            }
            0xE1 => {
                let v = self.read_indx(bus);
                self.sbc(v);
            }
            0xE2 => {
                let _ = self.op_imm(bus);
            }
            0xE3 => self.rmw_indx(bus, RmwOp::Isb),
            0xE4 => {
                let v = self.read_zp(bus);
                let x = self.x;
                self.cmp(x, v);
            }
            0xE5 => {
                let v = self.read_zp(bus);
                self.sbc(v);
            }
            0xE6 => self.rmw_zp(bus, RmwOp::Inc),
            0xE7 => self.rmw_zp(bus, RmwOp::Isb),
            0xE8 => {
                self.op_imp(bus);
                self.x = self.x.wrapping_add(1);
                self.set_nz(self.x);
            }
            0xE9 => {
                let v = self.op_imm(bus);
                self.sbc(v);
            }
            0xEA => self.op_imp(bus),
            0xEB => {
                let v = self.op_imm(bus);
                self.sbc(v);
            }
            0xEC => {
                let v = self.read_abs(bus);
                let x = self.x;
                self.cmp(x, v);
            }
            0xED => {
                let v = self.read_abs(bus);
                self.sbc(v);
            }
            0xEE => self.rmw_abs(bus, RmwOp::Inc),
            0xEF => self.rmw_abs(bus, RmwOp::Isb),

            // ---------------- Row 0xF0 ----------------
            0xF0 => {
                let cond = self.z;
                self.branch(bus, cond);
            }
            0xF1 => {
                let v = self.read_indy(bus);
                self.sbc(v);
            }
            0xF2 => self.jam(bus),
            0xF3 => self.rmw_indy(bus, RmwOp::Isb),
            0xF4 => {
                let _ = self.read_zpx(bus);
            }
            0xF5 => {
                let v = self.read_zpx(bus);
                self.sbc(v);
            }
            0xF6 => self.rmw_zpx(bus, RmwOp::Inc),
            0xF7 => self.rmw_zpx(bus, RmwOp::Isb),
            0xF8 => {
                self.op_imp(bus);
                self.d = true;
            }
            0xF9 => {
                let (v, _) = self.op_abs_y(bus);
                self.sbc(v);
            }
            0xFA => self.op_imp(bus),
            0xFB => self.rmw_abs_y(bus, RmwOp::Isb),
            0xFC => {
                let _ = self.op_abs_x(bus);
            }
            0xFD => {
                let (v, _) = self.op_abs_x(bus);
                self.sbc(v);
            }
            0xFE => self.rmw_abs_x(bus, RmwOp::Inc),
            0xFF => self.rmw_abs_x(bus, RmwOp::Isb),
        }
    }

    fn lax(&mut self, v: u8) {
        self.a = v;
        self.x = v;
        self.set_nz(v);
    }
}
