//! Mapper 258 — UNL-8237 / 8237A multicart (`8237.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the loose address/data permutation
//! tables, the `$4020-$5FFF` protection reads and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Loose 4x8 address/data permutation tables of `8237.c`.
const REGPERM: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 2, 6, 1, 7, 3, 4, 5],
    [0, 5, 4, 1, 7, 2, 6, 3],
    [0, 6, 3, 7, 5, 2, 4, 1],
    [0, 2, 5, 3, 6, 1, 7, 4],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];

const ADRPERM: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [5, 0, 1, 2, 3, 7, 6, 4],
    [3, 1, 0, 5, 2, 4, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];

const PROTARRAY: [[u8; 8]; 8] = [
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x03, 0x04, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x01, 0x00, 0x04, 0x05, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    [0x00, 0x00, 0x00, 0x01, 0x02, 0x04, 0x0F, 0x00],
];

/// Mapper 258.
pub struct Mapper258 {
    submapper: u8,
    /// `EXPREGS[]`.
    exp: [u8; 8],
    core: Nes2Mmc3Core,
}

impl Mapper258 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper258 {
        let mut board = Mapper258 {
            submapper: cart.submapper,
            exp: [0; 8],
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `MMC3RegReset`: leaves the `$A000`/`$A001` latches (and therefore the
    /// mirroring / WRAM-control state) alone.
    fn mmc3_reset_regs(&mut self) {
        let (a000b, a001b) = (self.core.a000b, self.core.a001b);
        self.core.reset_regs();
        self.core.a000b = a000b;
        self.core.a001b = a001b;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let sub = self.submapper;
        let outer8 = i32::from((self.exp[1] & 3) << 5)
            | if sub == 1 {
                i32::from((self.exp[1] & 8) << 4)
            } else {
                0
            };
        let exp0 = self.exp[0];
        for slot in 0..4usize {
            let value = self.core.prg_bank(slot as u8);
            if (exp0 & 0x40) != 0 {
                let sbank = i32::from(self.exp[1] & 0x10);
                if (exp0 & 0x80) != 0 {
                    let bank = (outer8 >> 1) | i32::from(exp0 & 0x7) | (sbank >> 1);
                    if (exp0 & 0x20) != 0 {
                        if slot == 0 {
                            self.core.set_prg32(bank >> 1);
                        }
                    } else if slot == 0 {
                        self.core.set_prg16(0x8000, bank);
                    } else if slot == 2 {
                        self.core.set_prg16(0xC000, bank);
                    }
                } else {
                    self.core.prg8[slot] = outer8 | (value & 0x0F) | sbank;
                }
            } else if (exp0 & 0x80) != 0 {
                let bank = (outer8 >> 1) | i32::from(exp0 & 0xF);
                if (exp0 & 0x20) != 0 {
                    if slot == 0 {
                        self.core.set_prg32(bank >> 1);
                    }
                } else if slot == 0 {
                    self.core.set_prg16(0x8000, bank);
                } else if slot == 2 {
                    self.core.set_prg16(0xC000, bank);
                }
            } else {
                self.core.prg8[slot] = outer8 | (value & 0x1F);
            }
        }
        let outer16 = if sub == 1 {
            i32::from(self.exp[1] & 0xE) << 7
        } else {
            i32::from(self.exp[1] & 0xC) << 6
        };
        for slot in 0..8usize {
            let value = self.core.chr_bank(slot as u8);
            let bank = if (self.exp[0] & 0x40) != 0 {
                outer16 | (value & 0x7F) | (i32::from(self.exp[1] & 0x20) << 2)
            } else {
                outer16 | value
            };
            self.core.chr1k[slot] = ChrSrc::Chip(bank);
        }
        self.core.sync_mirror(cart);
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xF007 {
            0x5000 => self.exp[0] = value,
            0x5001 => self.exp[1] = value,
            0x5002 => self.exp[3] = value,
            0x5007 => self.exp[2] = value,
            _ => return,
        }
        self.sync(cart);
    }

    fn read_exp(&self, addr: u16) -> u8 {
        let index = usize::from(self.exp[3] & 7);
        let slot = usize::from(addr & 7);
        (PROTARRAY[index][slot] & 0x0F) | 0x50
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from(self.exp[2] & 7);
        let slot = usize::from(((addr >> 12) & 6) | (addr & 1));
        let adr = ADRPERM[index][slot];
        let target = u16::from(adr & 1) | (u16::from(adr & 6) << 12) | 0x8000;
        if adr < 4 {
            let mut data = value;
            if adr == 0 {
                data = (data & 0xC0) | REGPERM[index][usize::from(data & 7)];
            }
            self.core.write_cmd(target, data);
            self.sync(cart);
        } else {
            self.core.write_irq(target, value);
        }
    }
}

impl Mapper for Mapper258 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp = [0; 8];
        self.exp[1] = 0x0F;
        self.exp[3] = 7;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.exp[0] = 0;
        self.exp[1] = 0x0F;
        self.exp[2] = 0;
        self.exp[3] = 7;
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, val);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.exp);
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
