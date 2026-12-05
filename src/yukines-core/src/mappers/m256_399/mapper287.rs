//! Mapper 287 — BMC 411120-C / K-3088 (`411120-c.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6000-$7FFF` outer address latch,
//! the reset-driven `reset_flag` that only the 411120-C 32 KiB-mode gate uses,
//! and the K-3088 (`submapper 1`) three-bit outer bank are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 287.
pub struct Mapper287 {
    submapper: u8,
    /// `EXPREGS[]`.
    exp: [u8; 8],
    /// `reset_flag`, toggled by every reset.
    pad2: u8,
    wram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper287 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper287 {
        let mut board = Mapper287 {
            submapper: cart.submapper,
            exp: [0; 8],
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

    fn wram_page_read(&self, addr: u16) -> u8 {
        let size = self.wram.len();
        if size == 0 {
            return 0;
        }
        let index = usize::from(addr & 0x1FFF) & (size - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn sync(&mut self, cart: &mut CartData) {
        let k3088 = self.submapper == 1;
        let mask = if k3088 { 0x07 } else { 0x03 };
        for slot in 0..8usize {
            let bank = self.core.chr_bank(slot as u8) | (i32::from(self.exp[0] & mask) << 7);
            self.core.chr1k[slot] = ChrSrc::Chip(bank);
        }
        let gate = if k3088 { 8 } else { 8 | self.pad2 };
        if (self.exp[0] & gate) != 0 {
            let bank = i32::from((self.exp[0] >> 4) & 3) | (i32::from(self.exp[0] & mask) << 2);
            self.core.set_prg32(bank);
        } else {
            for slot in 0..4usize {
                let bank =
                    (self.core.prg_bank(slot as u8) & 0x0F) | (i32::from(self.exp[0] & mask) << 4);
                self.core.prg8[slot] = bank;
            }
        }
        self.core.sync_mirror(cart);
    }
}

impl Mapper for Mapper287 {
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
        self.pad2 = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp[0] = 0;
        self.pad2 ^= 4;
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
        self.exp[0] = (addr & 0xFF) as u8;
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
