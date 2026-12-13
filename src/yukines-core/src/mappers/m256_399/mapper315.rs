//! Mapper 315 — BMC 830134C (`830134C.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6800-$68FF` outer address latch,
//! the `$32`-or'd upper PRG windows of the special mode and the 1 KiB WRAM
//! window are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 315.
pub struct Mapper315 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    wram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper315 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper315 {
        let mut board = Mapper315 {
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
        let exp0 = self.exp[0];
        for slot in 0..8usize {
            let mut bank = self.core.chr_bank(slot as u8);
            bank |= i32::from(exp0 & 0x01) << 8;
            bank |= i32::from(exp0 & 0x02) << 6;
            bank |= i32::from(exp0 & 0x08) << 3;
            self.core.chr1k[slot] = ChrSrc::Chip(bank);
        }
        let special = (exp0 & 0x08) != 0;
        let base = i32::from(exp0 & 0x06) << 3;
        if special {
            let bank0 = (self.core.prg_bank(0) & 0x0F) | base;
            self.core.prg8[0] = bank0;
            self.core.prg8[2] = (self.core.prg_bank(0) & 0x0F) | 0x32;
            let bank1 = (self.core.prg_bank(1) & 0x0F) | base;
            self.core.prg8[1] = bank1;
            self.core.prg8[3] = (self.core.prg_bank(1) & 0x0F) | 0x32;
        } else {
            for slot in 0..4usize {
                let bank = (self.core.prg_bank(slot as u8) & 0x0F) | base;
                self.core.prg8[slot] = bank;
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

impl Mapper for Mapper315 {
    crate::mappers::private_ram!(wram);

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
        self.exp[0] = 0;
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

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        // 830134C decodes the outer register inside the WRAM window.
        if (0x6800..0x6900).contains(&addr) {
            self.exp[0] = (addr & 0xFF) as u8;
            self.sync(cart);
        } else {
            self.wram_page_write(addr, val);
        }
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
