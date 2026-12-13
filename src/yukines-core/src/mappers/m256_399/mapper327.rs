//! Mapper 327 — 10-24-C-A1 ET-100 (`et-100.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6000-$7FFF` outer latch gated by
//! `$A001`, submapper 1's CHR-bank mirroring and the switchable 8 KiB
//! board-private CHR RAM are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 327.
pub struct Mapper327 {
    submapper: u8,
    /// `EXPREGS[]`.
    exp: [u8; 8],
    wram: Vec<u8>,
    /// Board-private CHR RAM (`setchr1r(0x10, ...)`).
    chr_ram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper327 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper327 {
        let mut board = Mapper327 {
            submapper: cart.submapper,
            exp: [0; 8],
            wram: vec![0u8; 8192],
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
        let exp0 = self.exp[0];
        for slot in 0..8usize {
            let value = self.core.chr_bank(slot as u8);
            if (exp0 & 0x10) != 0 {
                self.core.chr1k[slot] = ChrSrc::Ram(value);
            } else if (exp0 & 0x20) != 0 && (exp0 & 0x08) != 0 {
                self.core.chr1k[slot] = ChrSrc::Chip(value | ((i32::from(exp0) & 7) << 7));
            } else {
                self.core.chr1k[slot] = ChrSrc::Chip((value & 0x7F) | ((i32::from(exp0) & 7) << 7));
            }
        }
        let mask = if (exp0 & 0x08) != 0 { 0x1F } else { 0x0F };
        for slot in 0..4usize {
            let bank = (self.core.prg_bank(slot as u8) & mask) | ((i32::from(exp0) & 7) << 4);
            self.core.prg8[slot] = bank;
        }
        let mirroring = if self.submapper == 1 && (exp0 & 0x08) != 0 {
            let reg = if (self.core.cmd & 0x80) != 0 {
                self.core.regs[2]
            } else {
                self.core.regs[0]
            };
            if (reg & 0x80) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            }
        } else {
            mirror_from_a000(self.core.a000b)
        };
        self.core.set_mirror(cart, mirroring);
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

impl Mapper for Mapper327 {
    crate::mappers::private_ram!(wram);
    crate::mappers::private_ram!(chr_ram);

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
        if (self.core.a001b & 0xC0) == 0x80 && (self.exp[0] & 7) == 0 {
            self.exp[0] = (addr & 0x3F) as u8;
            self.sync(cart);
        } else {
            self.wram_page_write(addr, val);
        }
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
        w.write_sized_bytes(&self.wram);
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
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !self.chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
