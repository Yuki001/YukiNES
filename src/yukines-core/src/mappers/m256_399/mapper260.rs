//! Mapper 260 — HP10xx/HP20xx (`hp10xx_hp20xx.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$4020-$5FFF` register latch that
//! locks itself once D7 is written, the `BMCHPxxHiWrite` UNROM-CHR latch, the
//! reset-rotated DIP pad and the 8 KiB WRAM window are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 260.
pub struct Mapper260 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    /// `EXPREGS[8]`: `unromchr` latch of `BMCHPxxHiWrite`.
    unrom: u8,
    /// DIP pad (`BMCHPxxRead` / `BMCHPxxReset`).
    pad: u8,
    /// `flags2`: set once D7 of the `$4020-$5FFF` value is written.
    pad2: u8,
    wram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper260 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper260 {
        let mut board = Mapper260 {
            exp: [0; 8],
            unrom: 0,
            pad: 0,
            pad2: 0,
            wram: vec![0u8; 8192],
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
        let exp0 = self.exp[0];
        if (exp0 & 4) != 0 {
            let value = match exp0 & 3 {
                2 => i32::from(self.exp[2] & 0x3E) | i32::from(self.unrom & 1),
                3 => i32::from(self.exp[2] & 0x3C) | i32::from(self.unrom & 3),
                _ => i32::from(self.exp[2] & 0x3F),
            };
            self.core.set_chr8(value);
        } else {
            let (base, mask) = if (exp0 & 1) != 0 {
                (i32::from(self.exp[2] & 0x30), 0x7F)
            } else {
                (i32::from(self.exp[2] & 0x20), 0xFF)
            };
            for slot in 0..8usize {
                let bank = (self.core.chr_bank(slot as u8) & mask) | (base << 3);
                self.core.chr1k[slot] = ChrSrc::Chip(bank);
            }
        }
        if (exp0 & 4) != 0 {
            if (exp0 & 0xF) == 4 {
                let bank = i32::from(self.exp[1] & 0x1F);
                self.core.set_prg16(0x8000, bank);
                self.core.set_prg16(0xC000, bank);
            } else {
                self.core.set_prg32(i32::from(self.exp[1] & 0x1F) >> 1);
            }
        } else {
            let (base, mask) = if (exp0 & 2) != 0 {
                (i32::from(self.exp[1]) & 0x18, 0x0F)
            } else {
                (i32::from(self.exp[1]) & 0x10, 0x1F)
            };
            for slot in 0..4usize {
                let bank = (self.core.prg_bank(slot as u8) & mask) | (base << 1);
                self.core.prg8[slot] = bank;
            }
        }
        // `BMCHPxxMW`
        let mirroring = if (exp0 & 4) != 0 {
            if ((self.unrom >> 2) & 1) != 0 {
                Mirroring::Horizontal
            } else {
                Mirroring::Vertical
            }
        } else {
            mirror_from_a000(self.core.a000b)
        };
        self.core.set_mirror(cart, mirroring);
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.pad2 == 0 {
            self.exp[usize::from(addr & 3)] = value;
            self.pad2 = value & 0x80;
            self.sync(cart);
        }
    }

    fn wram_page_read(&self, addr: u16) -> u8 {
        let size = self.wram.len();
        if size == 0 {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) & (size - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_page_write(&mut self, addr: u16, value: u8) {
        let size = self.wram.len();
        if size == 0 {
            return;
        }
        let index = usize::from(addr & 0x1FFF) & (size - 1).min(0x1FFF);
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }
}

impl Mapper for Mapper260 {
    crate::mappers::private_ram!(wram);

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
        self.unrom = 0;
        self.pad = 0;
        self.pad2 = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.pad = self.pad.wrapping_add(1) & 0xF;
        self.pad2 = 0;
        self.exp = [0; 8];
        self.mmc3_reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value & 0x0F;
        self.sync(cart);
        true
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
        // `BMCHPxxHiWrite`: custom banking turns `$8000-$FFFF` into the
        // `unromchr` latch, otherwise the MMC3 core handles it.
        if (self.exp[0] & 4) != 0 {
            self.unrom = value;
            self.sync(cart);
        } else if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.core.write_irq(addr, value);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pad
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, val);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_page_read(addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.wram_page_write(addr, val);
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
        w.write_u8(self.unrom);
        w.write_u8(self.pad);
        w.write_u8(self.pad2);
        w.write_sized_bytes(&self.wram);
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        self.unrom = r.read_u8()?;
        self.pad = r.read_u8()?;
        self.pad2 = r.read_u8()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
