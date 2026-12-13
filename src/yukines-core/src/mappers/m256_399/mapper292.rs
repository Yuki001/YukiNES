//! Mapper 292 — Dragon Fighter (`BMW8544.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6000-$6FFF` protection port that
//! latches data from the CPU RAM snapshot (and re-syncs CHR with the `$8000`
//! bit cleared), the `EXPREGS[0]` low PRG window and the `cwrap` CHR halves are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 292.
pub struct Mapper292 {
    /// `EXPREGS[]`.
    exp: [u8; 8],
    /// CPU RAM snapshot for the `$6000` protection port.
    cpu_ram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper292 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper292 {
        let mut board = Mapper292 {
            exp: [0; 8],
            cpu_ram: vec![0u8; 0x800],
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
        for slot in 0..4usize {
            let bank = if slot == 0 {
                i32::from(self.exp[0] & 0x1F)
            } else {
                self.core.prg_bank(slot as u8)
            };
            self.core.prg8[slot] = bank;
        }
        self.sync_chr();
        self.core.sync_mirror(cart);
    }

    /// `292.c`'s `cwrap`.
    fn sync_chr(&mut self) {
        let low = (self.core.chr_bank(0) >> 1) ^ i32::from(self.exp[1]);
        self.core.set_chr2(0x0000, low);
        let mid = (self.core.chr_bank(2) >> 1) | (i32::from(self.exp[2] & 0x40) << 1);
        self.core.set_chr2(0x0800, mid);
        self.core.set_chr4(0x1000, i32::from(self.exp[2] & 0x3F));
    }
}

impl Mapper for Mapper292 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn wants_cpu_ram(&self) -> bool {
        true
    }

    fn set_cpu_ram(&mut self, ram: &[u8]) {
        let len = ram.len().min(self.cpu_ram.len());
        self.cpu_ram[..len].copy_from_slice(&ram[..len]);
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.mmc3_reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.exp = [0; 8];
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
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
        if (0x6000..0x7000).contains(&addr) {
            return 0;
        }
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

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x6000..0x7000).contains(&addr) {
            0
        } else {
            ctx.open_bus
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x6000..0x7000).contains(&addr) {
            if (addr & 1) == 0 {
                if (self.exp[0] & 0xE0) == 0xC0 {
                    self.exp[1] = self.cpu_ram.get(0x6A).copied().unwrap_or(0);
                } else {
                    self.exp[2] = self.cpu_ram.get(0xFF).copied().unwrap_or(0);
                }
                let saved = self.core.cmd;
                self.core.cmd &= 0x7F;
                self.sync_chr();
                self.core.cmd = saved;
            }
            return 0;
        }
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (0x6000..0x7000).contains(&addr) && (addr & 1) == 0 {
            self.exp[0] = val;
            self.sync(cart);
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
        w.write_sized_bytes(&self.cpu_ram);
        self.core.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.exp)?;
        let cpu_ram = r.read_sized_bytes()?.to_vec();
        if !self.cpu_ram.is_empty() {
            self.cpu_ram = cpu_ram;
        }
        self.core.load(cart, r)?;
        self.sync(cart);
        Ok(())
    }
}
