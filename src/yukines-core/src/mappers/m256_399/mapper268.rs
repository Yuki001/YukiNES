//! Mapper 268 — COOLBOY / MINDKIDS (`268.c`).
//!
//! Split out of `mappers/nes2_w5a.rs`; the `$6000` outer register file with its
//! `$A001` write gates, the per-submapper PRG/CHR wrappers (`GNROM`/`MMC3`
//! masks), the `$6000`-window open-bus policy and the save-state round-trip are
//! unchanged.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 268.
pub struct Mapper268 {
    submapper: u8,
    /// `EXPREGS[]`.
    exp: [u8; 8],
    wram: Vec<u8>,
    /// Board-private CHR RAM (`setchr1r(0x10, ...)`).
    chr_ram: Vec<u8>,
    core: Nes2Mmc3Core,
}

impl Mapper268 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper268 {
        // 268 takes the NES 2.0 PRG-RAM declaration verbatim.
        let wram_bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            0
        };
        // NES 2.0 headers only expose CHR RAM when CHR ROM is declared; a UNIF
        // COOLBOY/MINDKIDS image has no MMC3 CHR ROM chunk and carries the
        // 256 KiB RAM in `chr_ram_size` alone.
        let chr_ram_bytes = if cart.chr_rom_size != 0 || cart.from_unif {
            cart.chr_ram_size
        } else {
            0
        };
        let mut board = Mapper268 {
            submapper: cart.submapper,
            exp: [0; 8],
            wram: vec![0u8; wram_bytes],
            chr_ram: vec![0u8; chr_ram_bytes],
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
        const ALL_PRG: [usize; 4] = [0, 1, 2, 3];
        const ALL_CHR: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
        self.sync_prg_slots(cart, &ALL_PRG);
        self.sync_chr_slots(&ALL_CHR);
        self.update_chr_writable();
        // `Mapper268_MirrorWrap`
        let sub = self.submapper & !1;
        let exp0 = self.exp[0];
        let mirroring = if sub == 10 && (exp0 & 0x20) == 0 {
            if (exp0 & 0x10) != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            }
        } else {
            mirror_from_a000(self.core.a000b)
        };
        self.core.set_mirror(cart, mirroring);
    }

    /// `Mapper268_PRGWrap` for a subset of the four PRG windows.
    fn sync_prg_slots(&mut self, cart: &CartData, slots: &[usize]) {
        let sub = self.submapper & !1;
        let exp0 = self.exp[0];
        let exp1 = self.exp[1];
        let exp3 = self.exp[3];
        let gnrom_mask = if (exp3 & 0x10) == 0 {
            0x00
        } else if sub == 2 {
            if (exp1 & 0x10) != 0 {
                0x01
            } else {
                0x03
            }
        } else if (exp1 & 0x02) != 0 {
            0x03
        } else {
            0x01
        };
        let prg_mask_mmc3 = (if (exp3 & 0x10) != 0 { 0 } else { 0x0F })
            | (if (exp0 & 0x40) != 0 { 0 } else { 0x10 })
            | (if (exp1 & 0x80) != 0 { 0 } else { 0x20 })
            | (if (exp1 & 0x40) != 0 { 0x40 } else { 0 })
            | (if (exp1 & 0x20) != 0 { 0x80 } else { 0 });
        let mut prg_offset = match sub {
            2 => {
                i32::from(exp3 & 0x0E)
                    | ((i32::from(exp0) << 4) & 0x070)
                    | ((i32::from(exp1) << 4) & 0x080)
                    | ((i32::from(exp1) << 6) & 0x100)
                    | ((i32::from(exp1) << 8) & 0x200)
                    | ((i32::from(exp0) << 6) & 0xC00)
            }
            4 => {
                i32::from(exp3 & 0x0E)
                    | ((i32::from(exp0) << 4) & 0x070)
                    | ((i32::from(exp0) << 3) & 0x180)
            }
            6 => {
                i32::from(exp3 & 0x0E)
                    | ((i32::from(exp0) << 4) & 0x070)
                    | ((i32::from(exp1) << 3) & 0x080)
                    | ((i32::from(exp1) << 6) & 0x300)
                    | ((i32::from(exp0) << 6) & 0xC00)
            }
            8 => {
                i32::from(exp3 & 0x0E)
                    | ((i32::from(exp0) << 4) & 0x070)
                    | ((i32::from(exp1) << 3) & 0x080)
                    | ((i32::from(self.exp[6]) << 8) & 0x300)
                    | ((i32::from(self.exp[6]) << 6) & 0xC00)
            }
            _ => {
                i32::from(exp3 & 0x000E)
                    | ((i32::from(exp0) << 4) & 0x0070)
                    | ((i32::from(exp1) << 3) & 0x0080)
                    | ((i32::from(exp1) << 6) & 0x0300)
                    | (i32::from(exp0) << 6 & 0x0C00)
                    | (if (exp1 & 1) == 0 { 0x1000 } else { 0 })
            }
        };
        if sub == 6 {
            let chunks = self.rom16k(cart);
            prg_offset &= chunks - 1;
            let second_chip = if (exp0 & 0x80) != 0 {
                (exp0 & 0x08) != 0
            } else {
                (self.core.regs[0] & 0x80) != 0
            };
            if second_chip {
                prg_offset |= chunks;
            }
        }
        // Remove unwired high lines before folding a partially populated
        // chip. In particular, the inverted A25 must never move the reset
        // vector on a short, non-power-of-two image.
        let address_mask = cart.prg.len().div_ceil(8192).next_power_of_two() as i32 - 1;
        prg_offset &= address_mask & !(prg_mask_mmc3 | gnrom_mask);
        for &index in slots {
            let bank = (self.core.prg_bank(index as u8) & prg_mask_mmc3)
                | prg_offset
                | (index as i32 & gnrom_mask);
            self.core.prg8[index] = bank;
        }
    }

    /// `Mapper268_CHRWrap` for a subset of the eight CHR windows.
    fn sync_chr_slots(&mut self, slots: &[usize]) {
        let exp0 = self.exp[0];
        let exp3 = self.exp[3];
        let chr_mask_mmc3 = if (exp3 & 0x10) != 0 {
            0x00
        } else if (exp0 & 0x80) != 0 {
            0x7F
        } else {
            0xFF
        };
        let chr_mask_gnrom = if (exp3 & 0x10) != 0 { 0x07 } else { 0x00 };
        let chr_offset = ((i32::from(exp0) << 9) & 0xC00)
            | ((i32::from(exp0) << 4) & 0x380)
            | ((i32::from(self.exp[2]) << 3) & 0x078);
        let chr_offset = chr_offset & !(chr_mask_mmc3 | chr_mask_gnrom);
        let use_ram = !self.chr_ram.is_empty() && (self.exp[4] & 0x01) != 0;
        for &index in slots {
            let value = self.core.chr_bank(index as u8);
            let bank = (value & chr_mask_mmc3) | chr_offset | (index as i32 & chr_mask_gnrom);
            if use_ram && (value & 0xFE) == i32::from(self.exp[4] & 0xFE) {
                self.core.chr1k[index] = ChrSrc::Ram(bank);
            } else {
                self.core.chr1k[index] = ChrSrc::Chip(bank);
            }
        }
    }

    /// `SetupCartCHRMapping(..., ram)` of `Mapper268_PRGWrap`.
    fn update_chr_writable(&mut self) {
        self.core.chr_writable = !((self.submapper & !1) == 8 && (self.exp[0] & 0x10) != 0);
    }

    fn rom16k(&self, cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 16384)
    }

    /// `Mapper268_WriteReg`'s `$8000-$BFFF` dispatch: only the touched windows
    /// are re-pushed, which matters because `submapper 6`'s PRG offset is
    /// derived from `DRegBuf[0]`.
    fn rom_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        const ALL_PRG: [usize; 4] = [0, 1, 2, 3];
        const ALL_CHR: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
        match addr & 0xE001 {
            0x8000 => {
                let old = self.core.cmd;
                self.core.write_cmd(addr, value);
                if (value & 0x40) != (old & 0x40) {
                    self.sync_prg_slots(cart, &ALL_PRG);
                    self.update_chr_writable();
                }
                if (value & 0x80) != (old & 0x80) {
                    self.sync_chr_slots(&ALL_CHR);
                }
            }
            0x8001 => {
                let index = usize::from(self.core.cmd & 7);
                self.core.write_cmd(addr, value);
                let base = if (self.core.cmd & 0x80) != 0 {
                    4usize
                } else {
                    0
                };
                match index {
                    0 => self.sync_chr_slots(&[base, base ^ 1]),
                    1 => self.sync_chr_slots(&[base ^ 2, base ^ 3]),
                    2 => self.sync_chr_slots(&[base ^ 4]),
                    3 => self.sync_chr_slots(&[base ^ 5]),
                    4 => self.sync_chr_slots(&[base ^ 6]),
                    5 => self.sync_chr_slots(&[base ^ 7]),
                    6 => {
                        let slot = if (self.core.cmd & 0x40) != 0 { 2 } else { 0 };
                        self.sync_prg_slots(cart, &[slot]);
                        self.update_chr_writable();
                    }
                    _ => {
                        self.sync_prg_slots(cart, &[1]);
                        self.update_chr_writable();
                    }
                }
            }
            _ => {
                if addr >= 0xC000 {
                    self.core.write_irq(addr, value);
                } else {
                    self.core.write_cmd(addr, value);
                    self.sync(cart);
                }
            }
        }
    }

    /// `$6000-$7FFF` outer register file (even submappers).
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from(addr & 7);
        if (self.core.a001b & 0x80) != 0 && (self.core.a001b & 0x40) == 0
            || (self.core.a001b & 0x20) != 0
        {
            self.wram_page_write(addr, value);
        }
        if (self.exp[3] & 0x80) != 0 && index != 2 {
            return;
        }
        let mut data = value;
        if index == 2 {
            if (self.exp[2] & 0x80) != 0 {
                data = (data & 0x0F) | (self.exp[2] & !0x0F);
            }
            let mask = ((!(i32::from(self.exp[2])) >> 3) & 0xE) | 0xF1;
            data &= mask as u8;
        }
        if (self.submapper & !1) == 8 && index == 1 && (data & 0x04) != 0 && (data & 0x08) != 0 {
            // Latch clocking another latch; `EXPREGS[1]` is still updated below.
            self.exp[6] = data;
        }
        if index <= 5 {
            self.exp[index] = data;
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

impl Mapper for Mapper268 {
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
        self.rom_write(cart, addr, value);
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (self.submapper & 1) != 0 {
            self.write_reg(cart, addr, val);
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        // The `$6000` window only answers when `$A001` enables it.
        if (self.core.a001b & 0xA0) != 0 {
            return self.wram_page_read(addr);
        }
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (self.submapper & 1) != 0 {
            if (self.core.a001b & 0x80) != 0 && (self.core.a001b & 0x40) == 0
                || (self.core.a001b & 0x20) != 0
            {
                self.wram_page_write(addr, val);
            }
        } else {
            self.write_reg(cart, addr, val);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn clocks_only_on_hblank(&self) -> bool {
        true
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
