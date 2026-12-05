//! Mapper 322 — BMC K-3033 (`bmck3033.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6000-$7FFF` address-decoded outer
//! register file and the 4-bit/5-bit wide bank layouts are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 322.
pub struct Mapper322 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    wram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper322 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper322 {
        let mut board = Mapper322 {
            exp: [0; 8],
            wram: vec![0u8; 1024],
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
        let exp = self.exp;
        if (exp[2] & 0x20) != 0 {
            let wide = (exp[3] & 0x80) != 0;
            let base = if wide {
                i32::from(exp[1]) << 5
            } else {
                i32::from(exp[1]) << 4
            };
            let mask = if wide { 0x1F } else { 0x0F };
            for slot in 0..4usize {
                self.core.prg8[slot] = base | (self.core.prg_bank(slot as u8) & mask);
            }
            let chr_base = if wide {
                i32::from(exp[1]) << 8
            } else {
                i32::from(exp[1]) << 7
            };
            let chr_mask = if wide { 0xFF } else { 0x7F };
            for slot in 0..8usize {
                let bank = chr_base | (self.core.chr_bank(slot as u8) & chr_mask);
                self.core.chr1k[slot] = ChrSrc::Chip(bank);
            }
        } else {
            let base = i32::from(exp[1] & 0x1F) << 3;
            let mode = i32::from(exp[0] & 0x07);
            if (mode & 0x03) != 0 {
                self.core.set_prg32(base | (mode >> 1));
            } else {
                let bank = base | mode;
                self.core.set_prg16(0x8000, bank);
                self.core.set_prg16(0xC000, bank);
            }
            for slot in 0..8usize {
                let bank = self.core.chr_bank(slot as u8) & 0x7F;
                self.core.chr1k[slot] = ChrSrc::Chip(bank);
            }
        }
        self.core.sync_mirror(cart);
    }

    fn wram_page_read(&self, addr: u16) -> u8 {
        let size = self.wram.len();
        if size == 0 {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) & (size - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }
}

impl Mapper for Mapper322 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp = [0; 8];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp = [0; 8];
        self.mmc3_reset_regs();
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
        if addr < 0xC000 {
            self.core.write_cmd(addr, value);
            self.sync(cart);
        } else {
            self.core.write_irq(addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_page_read(addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, _val: u8, _ctx: &CpuBusCtx) {
        self.exp[0] = (addr & 7) as u8;
        self.exp[1] = (((addr & 0x18) >> 3) | ((addr & 0x40) >> 4)) as u8;
        self.exp[2] = (addr & 0x20) as u8;
        self.exp[3] = (addr & 0x80) as u8;
        self.sync(cart);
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
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
