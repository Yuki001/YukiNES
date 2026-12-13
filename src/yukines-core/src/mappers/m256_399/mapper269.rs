//! Mapper 269 — Games Xplosion 121-in-1 (`269.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the CHR image unscrambled out of PRG
//! ROM (which also makes the CHR windows read-only), the rotating `$4020-$5FFF`
//! register file and the 8 KiB WRAM window are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// `unscrambleCHR` of `269.c`.
fn unscramble_chr(data: u8) -> u8 {
    ((data & 0x01) << 6)
        | ((data & 0x02) << 3)
        | (data & 0x04)
        | ((data & 0x08) >> 3)
        | ((data & 0x10) >> 3)
        | ((data & 0x20) >> 2)
        | ((data & 0x40) >> 1)
        | (data & 0x80)
}

/// Mapper 269.
pub struct Mapper269 {
    /// `EXPREGS[]`; `EXPREGS[4]` is the rotating write pointer.
    exp: [u8; 8],
    wram: Vec<u8>,
    /// CHR image unscrambled from PRG.
    chr_image: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper269 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper269 {
        let mut board = Mapper269 {
            exp: [0; 8],
            wram: vec![0u8; 8192],
            chr_image: cart.prg.iter().map(|&byte| unscramble_chr(byte)).collect(),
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
        for slot in 0..8usize {
            let mut value = self.core.chr_bank(slot as u8);
            if (self.exp[2] & 8) != 0 {
                value &= (1 << ((self.exp[2] & 7) + 1)) - 1;
            }
            value |= i32::from(self.exp[0]) | (i32::from(self.exp[2] & 0xF0) << 4);
            self.core.chr1k[slot] = ChrSrc::Chip(value);
        }
        for slot in 0..4usize {
            let mut value = self.core.prg_bank(slot as u8) & (i32::from(self.exp[3] & 0x3F) ^ 0x3F);
            value |= i32::from(self.exp[1]);
            value |= i32::from(self.exp[3] & 0x40) << 2;
            self.core.prg8[slot] = value;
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

impl Mapper for Mapper269 {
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
        self.exp[2] = 0x0F;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp[0] = 0;
        self.exp[1] = 0;
        self.exp[2] = 0x0F;
        self.exp[3] = 0;
        self.exp[4] = 0;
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

    fn cpu_write_exp(&mut self, cart: &mut CartData, _addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (self.exp[3] & 0x80) == 0 {
            let index = usize::from(self.exp[4] & 3);
            self.exp[index] = val;
            self.exp[4] = (self.exp[4] + 1) & 3;
            self.sync(cart);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_page_read(addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        // `M269Write5` lives in `$5000-$5FFF`; the window itself stays ordinary
        // WRAM.
        self.wram_page_write(addr, val);
    }

    fn ppu_read(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let slot = usize::from((addr >> 10) & 7);
        let offset = usize::from(addr & 0x3FF);
        let bank = match self.core.chr1k[slot] {
            ChrSrc::Chip(bank) => bank,
            ChrSrc::Ram(_) => return 0,
        };
        let banks = i32::max(1, self.chr_image.len() as i32 / 1024);
        let bank = bank.rem_euclid(banks) as usize;
        self.chr_image
            .get(bank * 1024 + offset)
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &PpuBusCtx) {
        // The CHR image lives in PRG ROM: every CHR write is dropped.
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
