//! Mapper 262 — Sheroes (`sheroes.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$4100` outer latch, the toggle-only
//! DIP pad, the switchable 8 KiB board-private CHR RAM and the save-state
//! round-trip are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 262.
pub struct Mapper262 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    /// `tekker` DIP latch (`M262Read`).
    pad2: u8,
    /// Board-private CHR RAM (`setchr1r(0x10, ...)`).
    chr_ram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper262 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper262 {
        let mut board = Mapper262 {
            exp: [0; 8],
            pad2: 0,
            chr_ram: vec![0u8; 8192],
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
        self.core.sync_prg(0x7F, 0);
        let exp0 = self.exp[0];
        if (exp0 & 0x40) != 0 {
            for slot in 0..8usize {
                self.core.chr1k[slot] = ChrSrc::Ram(slot as i32);
            }
        } else {
            for slot in 0..8usize {
                let value = self.core.chr_bank(slot as u8);
                let bank = match slot {
                    0 | 1 => value | (i32::from(exp0 & 8) << 5),
                    2 | 3 => value | (i32::from(exp0 & 4) << 6),
                    4 | 5 => value | (i32::from(exp0 & 1) << 8),
                    _ => value | (i32::from(exp0 & 2) << 7),
                };
                self.core.chr1k[slot] = ChrSrc::Chip(bank);
            }
        }
        self.core.sync_mirror(cart);
    }
}

impl Mapper for Mapper262 {
    crate::mappers::private_ram!(aux_chr_ram);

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
        self.pad2 = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.pad2 ^= 0xFF;
        self.sync(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.pad2 = value;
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
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.core.write_irq(addr, value);
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, _addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pad2
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr == 0x4100 {
            self.exp[0] = val;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, _addr: u16, ctx: &CpuBusCtx) -> u8 {
        ctx.open_bus
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.exp);
        w.write_u8(self.pad2);
        w.write_sized_bytes(&self.chr_ram);
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        self.pad2 = r.read_u8()?;
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
