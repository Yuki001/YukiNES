//! Mapper 399 — BATMAP-000 (`boards/399.c`).
//!
//! Legacy MMC3 variant that ignores the bank-select registers: `$8000` and
//! `$8001` both write the MMC3 register file directly (`reg[data >> 7]` for the
//! command byte, `reg[6 + (data >> 7)]` for the two PRG banks). With submapper
//! 1 the writes are shifted by `$2000` and PRG bank `~1` is mapped at
//! `$6000-$7FFF`, otherwise that window is plain WRAM.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, LowMap, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 399.
pub struct Mapper399 {
    mmc3: Nes2Mmc3Core,
    /// Cartridge submapper; 1 enables the shifted register window and the PRG
    /// page at `$6000`.
    submapper: u8,
    /// Board WRAM chip (`NES 2.0` header size, 0 for an iNES image).
    wram: Vec<u8>,
}

impl Mapper399 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper399 {
        let wram_bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            0
        };
        let mut board = Mapper399 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, Mirroring::Horizontal),
            submapper: cart.submapper,
            wram: vec![0u8; wram_bytes],
        };
        board.mmc3.chr_writable = cart.chr_is_ram;
        board.power(cart);
        board
    }

    fn power(&mut self, cart: &mut CartData) {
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

    /// `399.c` `sync`: the window layout is a pure function of MMC3 registers
    /// 0, 1, 6 and 7.
    fn sync(&mut self, cart: &mut CartData) {
        let reg6 = i32::from(self.mmc3.regs[6]);
        let reg7 = i32::from(self.mmc3.regs[7]);
        if self.submapper == 1 {
            // `setprg8(0x6000, ~1)` maps the *PRG ROM* at `$6000`.
            self.mmc3.low = LowMap::Prg(!1);
            self.mmc3.prg8[0] = reg6 << 1;
            self.mmc3.prg8[1] = (reg6 << 1) | 1;
        } else {
            self.mmc3.prg8[0] = 0;
            self.mmc3.prg8[1] = reg6;
        }
        self.mmc3.prg8[2] = reg7;
        self.mmc3.prg8[3] = 0xFF;
        let chr0 = i32::from(self.mmc3.regs[0]);
        let chr1 = i32::from(self.mmc3.regs[1]);
        for offset in 0..4usize {
            self.mmc3.chr1k[offset] = ChrSrc::Chip(chr0 * 4 + offset as i32);
            self.mmc3.chr1k[4 + offset] = ChrSrc::Chip(chr1 * 4 + offset as i32);
        }
        self.mmc3.sync_mirror(cart);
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

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.mmc3.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            _ => self.wram_read(addr),
        }
    }

    /// `$8000-$FFFF` write: the bank-select byte itself is the register index.
    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let effective = if self.submapper == 1 {
            addr.wrapping_add(0x2000) | 0x8000
        } else {
            addr
        };
        match effective & 0xE001 {
            0x8000 => {
                self.mmc3.regs[usize::from(value >> 7)] = value;
                self.sync(cart);
            }
            0x8001 => {
                self.mmc3.regs[6 + usize::from(value >> 7)] = value;
                self.sync(cart);
            }
            0xA000 | 0xA001 => {
                self.mmc3.write_cmd(effective, value);
                self.sync(cart);
            }
            _ => self.mmc3.write_irq(effective, value),
        }
    }
}

impl Mapper for Mapper399 {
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
        self.reset_regs();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.mmc3.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            self.wram_write(addr, value);
            return;
        }
        self.write_rom(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.wram_write(addr, value);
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
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        Ok(())
    }
}
