//! Mapper 422 — BS-400R (`boards/126_422_534.c`).
//!
//! Legacy `GenMMC3_*` board with five outer registers in `$6000-$7FFF`:
//! `EXPREGS[0]`/`[1]`/`[3]` are written directly when `A0`/`A1` select them,
//! `EXPREGS[2]` is written through a latch mask, and `EXPREGS[4]` is the
//! BS-400R outer bank that only submappers 5/6/7 build from the WRAM writes.
//! `EXPREGS[3]` also owns the mirroring override (bit 5) and the PRG slot
//! shuffles (bits 0-3); `pad` is the DIP value the reset button increments, and
//! bit 0 of `EXPREGS[1]` swaps the lowest PRG address line for that DIP bit.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 422.
pub struct Mapper422 {
    mmc3: Nes2Mmc3Core,
    /// Cartridge submapper; 1-7 select the board's outer-bank layouts.
    submapper: u8,
    /// `EXPREGS[0]`: PRG/CHR masks and the outer bank bits.
    exp0: u8,
    /// `EXPREGS[1]`: PRG OR bit 7 and the mirroring/PRG-address override.
    exp1: u8,
    /// `EXPREGS[2]`: latched outer bank bits.
    exp2: u8,
    /// `EXPREGS[3]`: slot shuffles, CHR-RAM switch, mirroring and the lock.
    exp3: u8,
    /// `EXPREGS[4]`: BS-400R outer registers 5-7.
    exp4: u8,
    /// `pad`: DIP value, incremented by the reset button.
    pad: u8,
    /// Board WRAM chip (8 KiB).
    wram: Vec<u8>,
}

impl Mapper422 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper422 {
        let mut board = Mapper422 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            exp0: 0,
            exp1: 0,
            exp2: 0,
            exp3: 0,
            exp4: 0,
            pad: 0,
            wram: vec![0u8; 8192],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
        self.exp3 = 0;
        self.exp4 = 0;
        self.pad = 0;
        self.mmc3.reset_regs();
        self.sync(cart);
    }

    /// `MMC3RegReset` plus the `X6502_Reset` IRQ-latch clear. `$A000`/`$A001`
    /// survive a reset.
    fn reset_regs(&mut self) {
        let a000b = self.mmc3.a000b;
        let a001b = self.mmc3.a001b;
        self.mmc3.reset_regs();
        self.mmc3.a000b = a000b;
        self.mmc3.a001b = a001b;
    }

    /// `126_422_534.c` `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        let exp0 = self.exp0;
        let exp1 = self.exp1;
        let exp3 = self.exp3;
        let mut prg_and = if (exp0 & 0x40) != 0 { 0x0F } else { 0x1F };
        let mut prg_or = ((i32::from(exp0) << 4) & 0x70) | ((i32::from(exp0 ^ 0x20) << 3) & 0x180);
        prg_or &= !prg_and;
        match self.submapper {
            1 => prg_or = (prg_or & 0x7F) | ((prg_or >> 1) & 0x80),
            2 => prg_or = (prg_or & 0x7F) | ((i32::from(exp1) << 5) & 0x80),
            3 => {
                if (exp0 & 0x04) != 0 {
                    prg_and &= !0x02;
                    if (exp0 & 0x20) == 0 {
                        prg_or |= 0x02;
                    }
                }
            }
            5 => prg_or |= i32::from(self.exp4) << 9,
            6 => {
                let exp4 = i32::from(self.exp4);
                prg_or = ((i32::from(exp0) << 4) & 0x10)
                    | ((exp4 << 5) & 0x20)
                    | ((exp4 << 3) & 0x40)
                    | ((exp4 << 3) & 0x80)
                    | ((exp4 << 3) & 0x700)
                    | ((i32::from(exp0) << 7) & 0x800);
                prg_or &= !prg_and;
            }
            7 => {
                let exp4 = i32::from(self.exp4);
                prg_or = ((i32::from(exp0) << 4) & 0x10)
                    | ((exp4 << 5) & 0x20)
                    | ((exp4 << 2) & 0x40)
                    | ((exp4 << 4) & 0x80)
                    | ((exp4 << 3) & 0x700)
                    | ((i32::from(exp0) << 7) & 0x800);
                prg_or &= !prg_and;
            }
            _ => {}
        }
        let slot_mask = if (exp3 & 0x0D) == 0x0D {
            2u8
        } else if (exp3 & 0x01) != 0 {
            0u8
        } else {
            3u8
        };
        for slot in 0..4u8 {
            let mut value = self.mmc3.prg_bank(slot & slot_mask);
            if (exp3 & 0x08) != 0 {
                value = match exp3 & 0x03 {
                    0 => (value & 3) | ((value << 1) & !3),
                    1 => i32::from(slot) & 3 | ((value << 1) & !1),
                    2 => (value & 3) | ((value << 2) & !3),
                    _ => i32::from(slot) & 3 | ((value << 2) & !3),
                };
            } else if (exp3 & 0x01) != 0 {
                value = i32::from(slot) & 1 | (value & !1);
                if (exp3 & 0x02) != 0 {
                    value = i32::from(slot) & 2 | (value & !2);
                }
            }
            self.mmc3.prg8[usize::from(slot)] = (value & prg_and) | (prg_or & !prg_and);
        }
        let mut chr_and = if (exp0 & 0x80) != 0 { 0x7F } else { 0xFF };
        let inv0 = !u32::from(exp0);
        let mut chr_or = if self.submapper == 4 {
            ((i32::from(exp0) << 4) & 0x080)
                | ((i32::from(exp0) << 7) & 0x100)
                | ((inv0 << 4) as i32 & 0x200)
                | ((i32::from(exp0) << 6) & 0x400)
        } else {
            ((i32::from(exp0 ^ 0x20) << 4) & 0x380) | ((i32::from(exp0) << 8) & 0x400)
        };
        chr_or &= !chr_and;
        // Early dumps place the two 512 KiB halves of CHR in reverse
        // order. Some games also read code tables through the PPU.
        if cart.chr.len() == 0x100000
            && matches!(
                cart.rom_crc32,
                0x6D61_FE21 | 0x3FF4_6175 | 0xA3FF_9D9B | 0x2BDD_0FC2
                    | 0x5789_017D | 0x46A0_1871 | 0x2466_B80A
            )
        {
            chr_or ^= 0x200;
        }
        if self.submapper == 3 && (exp0 & 0x04) != 0 {
            chr_and &= !0x10;
            if (exp0 & 0x20) == 0 {
                chr_or |= 0x10;
            }
        }
        if (exp3 & 0x10) != 0 {
            let bank = (i32::from(self.exp2) & (chr_and >> 3)) | ((chr_or & !chr_and) >> 3);
            self.mmc3.set_chr8(bank);
        } else {
            for slot in 0..8u8 {
                let bank = (self.mmc3.chr_bank(slot) & chr_and) | chr_or;
                self.mmc3.chr1k[usize::from(slot)] = ChrSrc::Chip(bank);
            }
        }
        self.sync_mirror(cart);
    }

    /// `wrapMirroring` of `126_422_534.c`.
    fn sync_mirror(&mut self, cart: &mut CartData) {
        let mirror = if (self.exp3 & 0x20) != 0 {
            if (self.mmc3.regs[6] & 0x10) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            }
        } else if (self.exp1 & 0x02) != 0 {
            match self.mmc3.a000b & 3 {
                0 => Mirroring::Vertical,
                1 => Mirroring::Horizontal,
                2 => Mirroring::SingleLow,
                _ => Mirroring::SingleHigh,
            }
        } else {
            mirror_from_a000(self.mmc3.a000b)
        };
        self.mmc3.set_mirror(cart, mirror);
    }

    fn wram_read(&self, addr: u16) -> u8 {
        if self.wram.is_empty() {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_write(&mut self, addr: u16, value: u8) {
        if self.wram.is_empty() {
            return;
        }
        let index = usize::from(addr & 0x1FFF) % self.wram.len();
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    /// `$6000-$7FFF` write: WRAM, the BS-400R outer registers 5-7, plus the
    /// `EXPREGS[2]` latch and the plain register file.
    fn write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.wram_write(addr, value);
        if self.submapper == 5
            && (addr & 3) == 0
            && (value & 0x20) != 0
            && (self.exp0 & 0x04) != 0
            && (value & 0x04) == 0
        {
            self.exp4 = (self.exp4 << 1) | ((self.exp0 >> 1) & 0x01);
        }
        if (self.submapper == 6 || self.submapper == 7)
            && (addr & 3) == 0
            && (self.exp0 & 0x04) == 0
            && (value & 0x04) != 0
        {
            self.exp4 = value & !0x06;
        }
        if (addr & 3) == 2 {
            let latch_mask =
                (if (self.exp2 & 0x80) != 0 { !0xF0 } else { 0xFF }) & !((self.exp2 >> 3) & 0x0E);
            self.exp2 = (self.exp2 & !latch_mask) | (value & latch_mask);
            self.sync(cart);
        } else if (self.exp3 & 0x80) == 0 {
            match addr & 3 {
                0 => self.exp0 = value,
                1 => self.exp1 = value,
                _ => self.exp3 = value,
            }
            self.sync(cart);
        }
    }

    /// `MMC3_CMDWriteA`, which stores the command before calling `FixMMC3PRG`.
    fn cmd_write_a(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (addr & 0xE001) == 0x8000 {
            self.mmc3.cmd = value;
            self.sync(cart);
        } else {
            self.mmc3.write_cmd(addr, value);
            if addr < 0xC000 {
                self.sync(cart);
            }
        }
    }

    /// `$8000-$FFFF` write.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (self.exp3 & 0x09) == 0x09 {
            // `EXPREGS[3]` bit 3 flattens every write onto `MMC3_CMDWriteA`.
            let a_low = if (self.exp3 & 0x08) != 0 {
                1u16
            } else {
                addr & 1
            };
            self.cmd_write_a(cart, 0x8000 | a_low, value);
        } else if addr >= 0xC000 {
            self.mmc3.write_irq(addr, value);
        } else {
            self.cmd_write_a(cart, addr, value);
        }
    }

    /// `EXPREGS[1]` bit 0 swaps the lowest PRG address line for the DIP bit.
    fn read_rom(&self, cart: &CartData, addr: u16) -> u8 {
        let mut effective = addr;
        if (self.exp1 & 1) != 0 {
            effective = (effective & !1) | u16::from(self.pad & 1);
        }
        self.mmc3.read_prg(cart, effective)
    }
}

impl Mapper for Mapper422 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3.irq_asserted = false;
        self.pad = self.pad.wrapping_add(1);
        self.exp0 = 0;
        self.exp1 = 0;
        self.exp2 = 0;
        self.exp3 = 0;
        self.exp4 = 0;
        self.reset_regs();
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad = value;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.wram_read(addr);
        }
        self.read_rom(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.wram_read(addr);
        }
        self.read_rom(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.write_wram(cart, addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_read(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_wram(cart, addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.mmc3.clock_irq_counter();
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.submapper);
        w.write_u8(self.exp0);
        w.write_u8(self.exp1);
        w.write_u8(self.exp2);
        w.write_u8(self.exp3);
        w.write_u8(self.exp4);
        w.write_u8(self.pad);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.submapper = r.read_u8()?;
        self.exp0 = r.read_u8()?;
        self.exp1 = r.read_u8()?;
        self.exp2 = r.read_u8()?;
        self.exp3 = r.read_u8()?;
        self.exp4 = r.read_u8()?;
        self.pad = r.read_u8()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
