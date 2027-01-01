//! Mapper 342 — COOLGIRL flash multicart register model.
//!
//! Split out of `mappers/nes2_w5a.rs`. The board keeps its own one-chip CIRAM
//! (`nt_ram`/`nt_pages`) and its `Coolgirl` register file with the two-cycle
//! write blocker (`lreset`).

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, LowMap, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

mod flash;
/// Maximum growth of a state or battery payload as Flash sectors are programmed.
pub use flash::MAX_FLASH_PAYLOAD;
mod inner;
mod timer;

use flash::Flash;
use inner::Inner;

#[derive(Clone, Copy, Debug, Default)]
struct Coolgirl {
    sram_enabled: bool,
    sram_page: u8,
    can_write_chr: bool,
    map_rom_on_6000: bool,
    flags: u8,
    mapper: u8,
    mirroring: u8,
    four_screen: bool,
    lockout: bool,
    prg_base: u32,
    prg_mask: u32,
    prg_mode: u8,
    prg_bank_6000: u8,
    prg: [u8; 4],
    chr_mask: u32,
    chr_mode: u8,
    chr: [u16; 8],
    tk_smir: [u8; 8],
    ppu_latch0: u8,
    mmc3_internal: u8,
}

/// Mapper 342 — COOLGIRL.
pub struct Mapper342 {
    core: Nes2Mmc3Core,
    wram: Vec<u8>,
    nt_ram: Vec<u8>,
    /// Per-quadrant CIRAM pages.
    nt_pages: [u8; 4],
    /// Effective CHR bank mask (`COOLGIRL_sync`).
    cg_chr_mask: i32,
    /// Last accepted write cycle (`COOLGIRL_WRITE`'s two-cycle blocker).
    lreset: i64,
    /// CPU cycle of the current write (`timestampbase + timestamp`).
    now: i64,
    cg: Coolgirl,
    inner: Inner,
    flash: Flash,
}

impl Mapper342 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper342 {
        let declared = cart.prg_ram_size + cart.prg_ram_save_size;
        let mut board = Mapper342 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            wram: vec![0u8; if declared != 0 { declared } else { 32 * 1024 }],
            nt_ram: vec![0u8; 4096],
            nt_pages: [0, 1, 0, 1],
            cg_chr_mask: i32::MAX,
            lreset: -8,
            now: 0,
            cg: Coolgirl::default(),
            inner: Inner::default(),
            flash: Flash::default(),
        };
        Mapper::power_on(&mut board, cart);
        board
    }
    fn restore_storage<B: AsRef<[u8]>>(&mut self, blocks: &[B]) {
        if let Some(block) = blocks.first() {
            let data = block.as_ref();
            let n = self.wram.len().min(data.len());
            self.wram[..n].copy_from_slice(&data[..n]);
        }
        self.flash.restore(blocks.get(1).map_or(&[], AsRef::as_ref));
    }


    // ------------------------------------------------------------------
    // Window helpers
    // ------------------------------------------------------------------

    fn set_prg8(&mut self, slot: usize, bank: i32) {
        self.core.prg8[slot & 3] = bank;
    }

    fn set_prg16(&mut self, first_slot: usize, bank: i32) {
        for offset in 0..2usize {
            self.set_prg8(first_slot + offset, bank * 2 + offset as i32);
        }
    }

    fn set_prg32(&mut self, bank: i32) {
        for slot in 0..4usize {
            self.set_prg8(slot, bank * 4 + slot as i32);
        }
    }

    fn set_chr_chip(&mut self, slot: usize, bank: i32) {
        self.core.chr1k[slot & 7] = ChrSrc::Chip(bank);
    }

    fn set_chr2(&mut self, first_slot: usize, bank: i32) {
        for offset in 0..2usize {
            self.set_chr_chip(first_slot + offset, bank * 2 + offset as i32);
        }
    }

    fn set_chr4(&mut self, first_slot: usize, bank: i32) {
        for offset in 0..4usize {
            self.set_chr_chip(first_slot + offset, bank * 4 + offset as i32);
        }
    }

    fn set_chr8(&mut self, bank: i32) {
        for offset in 0..8usize {
            self.set_chr_chip(offset, bank * 8 + offset as i32);
        }
    }

    // ------------------------------------------------------------------
    // COOLGIRL registers
    // ------------------------------------------------------------------

    /// `COOLGIRL_sync`: PRG/CHR windows and mirroring from the register file.
    fn sync(&mut self, cart: &mut CartData) {
        let mask_bits = ((!(self.cg.prg_mask >> 13)) & 0xFE) | 1;
        let prg_a_mapped = (self.cg.prg_base >> 13) | (u32::from(self.cg.prg[0]) & mask_bits);
        let prg_b_mapped = (self.cg.prg_base >> 13) | (u32::from(self.cg.prg[1]) & mask_bits);
        let prg_c_mapped = (self.cg.prg_base >> 13) | (u32::from(self.cg.prg[2]) & mask_bits);
        let prg_d_mapped = (self.cg.prg_base >> 13) | (u32::from(self.cg.prg[3]) & mask_bits);
        let bank_6000 = (self.cg.prg_base >> 13) | (u32::from(self.cg.prg_bank_6000) & mask_bits);
        match self.cg.prg_mode & 7 {
            1 => {
                self.set_prg16(0, (prg_c_mapped >> 1) as i32);
                self.set_prg16(2, (prg_a_mapped >> 1) as i32);
            }
            4 => {
                self.set_prg8(0, prg_a_mapped as i32);
                self.set_prg8(1, prg_b_mapped as i32);
                self.set_prg8(2, prg_c_mapped as i32);
                self.set_prg8(3, prg_d_mapped as i32);
            }
            5 => {
                self.set_prg8(0, prg_c_mapped as i32);
                self.set_prg8(1, prg_b_mapped as i32);
                self.set_prg8(2, prg_a_mapped as i32);
                self.set_prg8(3, prg_d_mapped as i32);
            }
            6 => self.set_prg32((prg_b_mapped >> 2) as i32),
            7 => self.set_prg32((prg_a_mapped >> 2) as i32),
            _ => {
                self.set_prg16(0, (prg_a_mapped >> 1) as i32);
                self.set_prg16(2, (prg_c_mapped >> 1) as i32);
            }
        }
        self.core.low = if self.cg.map_rom_on_6000 {
            LowMap::Prg(bank_6000 as i32)
        } else {
            LowMap::Nothing
        };
        // CHR: the register file selects a region of the cartridge CHR chip.
        let shift_right = if self.cg.mapper == 0x18 && (self.cg.flags & 2) != 0 {
            1
        } else {
            0
        };
        let region = ((!(self.cg.chr_mask >> 13)) & 0x3F) + 1;
        let span = (region.wrapping_mul(0x2000).wrapping_sub(1)) as usize;
        let chr_size = (span & (i32::max(1, cart.chr.len() as i32) as usize - 1)) + 1;
        self.cg_chr_mask = i32::max(1, (chr_size >> 10) as i32) - 1;
        self.core.chr_writable = self.cg.can_write_chr;
        let chr_mask = self.cg_chr_mask;
        let b = move |bank: u16| -> i32 { (i32::from(bank) >> shift_right) & chr_mask };
        match self.cg.chr_mode & 7 {
            1 => {
                let bank = i32::from(self.cg.ppu_latch0);
                self.set_chr4(0, bank);
                self.set_chr4(4, bank);
            }
            2 => {
                // MMC3 stores 1 KiB bank numbers even for the aligned 2 KiB pairs.
                self.set_chr2(0, b(self.cg.chr[0]) >> 1);
                self.cg.tk_smir[0] = (self.cg.chr[0] >> 7) as u8;
                self.cg.tk_smir[1] = self.cg.tk_smir[0];
                self.set_chr2(2, b(self.cg.chr[2]) >> 1);
                self.cg.tk_smir[2] = (self.cg.chr[2] >> 7) as u8;
                self.cg.tk_smir[3] = self.cg.tk_smir[2];
                let e = b(self.cg.chr[4]);
                self.set_chr_chip(4, e);
                self.cg.tk_smir[4] = (self.cg.chr[4] >> 7) as u8;
                let f = b(self.cg.chr[5]);
                self.set_chr_chip(5, f);
                self.cg.tk_smir[5] = (self.cg.chr[5] >> 7) as u8;
                let g = b(self.cg.chr[6]);
                self.set_chr_chip(6, g);
                self.cg.tk_smir[6] = (self.cg.chr[6] >> 7) as u8;
                let h = b(self.cg.chr[7]);
                self.set_chr_chip(7, h);
                self.cg.tk_smir[7] = (self.cg.chr[7] >> 7) as u8;
            }
            3 => {
                let e = b(self.cg.chr[4]);
                self.set_chr_chip(0, e);
                self.cg.tk_smir[0] = (self.cg.chr[4] >> 7) as u8;
                let f = b(self.cg.chr[5]);
                self.set_chr_chip(1, f);
                self.cg.tk_smir[1] = (self.cg.chr[5] >> 7) as u8;
                let g = b(self.cg.chr[6]);
                self.set_chr_chip(2, g);
                self.cg.tk_smir[2] = (self.cg.chr[6] >> 7) as u8;
                let h = b(self.cg.chr[7]);
                self.set_chr_chip(3, h);
                self.cg.tk_smir[3] = (self.cg.chr[7] >> 7) as u8;
                self.set_chr2(4, b(self.cg.chr[0]) >> 1);
                self.cg.tk_smir[4] = (self.cg.chr[0] >> 7) as u8;
                self.cg.tk_smir[5] = self.cg.tk_smir[4];
                self.set_chr2(6, b(self.cg.chr[2]) >> 1);
                self.cg.tk_smir[6] = (self.cg.chr[2] >> 7) as u8;
                self.cg.tk_smir[7] = self.cg.tk_smir[6];
            }
            4 => {
                self.set_chr4(0, b(self.cg.chr[0]) >> 2);
                self.set_chr4(4, b(self.cg.chr[4]) >> 2);
            }
            5 => {
                let low = if self.cg.ppu_latch0 == 0 {
                    self.cg.chr[0]
                } else {
                    self.cg.chr[1]
                };
                self.set_chr4(0, b(low) >> 2);
                self.set_chr4(
                    4,
                    b(self.cg.chr[4 + usize::from(self.inner.upper_latch)]) >> 2,
                );
            }
            6 => {
                self.set_chr2(0, b(self.cg.chr[0]) >> 1);
                self.set_chr2(2, b(self.cg.chr[2]) >> 1);
                self.set_chr2(4, b(self.cg.chr[4]) >> 1);
                self.set_chr2(6, b(self.cg.chr[6]) >> 1);
            }
            7 => {
                let banks = self.cg.chr;
                for (slot, bank) in banks.iter().enumerate() {
                    self.set_chr_chip(slot, b(*bank));
                }
            }
            _ => self.set_chr8(b(self.cg.chr[0]) >> 3),
        }
        if self.cg.four_screen {
            cart.mirroring = Mirroring::FourScreen;
            self.nt_pages = [0, 1, 2, 3];
        } else if !(self.cg.mapper == 0x14 && (self.cg.flags & 1) != 0) {
            cart.mirroring = match self.cg.mirroring {
                0 => Mirroring::Vertical,
                1 => Mirroring::Horizontal,
                2 => Mirroring::SingleLow,
                _ => Mirroring::SingleHigh,
            };
            self.nt_pages = pages_from_mirroring(cart.mirroring);
        }
    }

    /// `COOLGIRL_Reset`'s register defaults.
    fn coolgirl_clear(&mut self) {
        self.inner = Inner::default();
        self.flash.reset();
        self.cg = Coolgirl {
            prg_mask: 0xF8 << 14,
            prg: [0, 1, 0xfe, 0xff],
            chr: [0, 1, 2, 3, 4, 5, 6, 7],
            ..Coolgirl::default()
        };
        self.core.irq_latch = 0;
        self.core.irq_count = 0;
        self.core.irq_reload = false;
        self.core.irq_enabled = false;
        self.core.irq_asserted = false;
        self.lreset = -8;
    }

    /// COOLGIRL's own scanline counter (no rev-B zero-count suppression).
    fn clock_scanline(&mut self) {
        if self.core.irq_reload || self.core.irq_count == 0 {
            self.core.irq_count = self.core.irq_latch;
            self.core.irq_reload = false;
        } else {
            self.core.irq_count = self.core.irq_count.wrapping_sub(1);
        }
        if self.core.irq_count == 0 && self.core.irq_enabled {
            self.core.irq_asserted = true;
        }
    }

    /// `COOLGIRL_WRITE`, reached from `$4020-$FFFF`.
    fn coolgirl_write(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.cg.sram_enabled && (0x6000..0x8000).contains(&addr) && !self.cg.map_rom_on_6000 {
            self.sram_write(addr, value);
        }
        // `timestampbase + timestamp` of `COOLGIRL_WRITE`: writes closer than
        // two CPU cycles are dropped.
        let cycle = self.now;
        if cycle < self.lreset + 2 {
            return;
        }
        self.lreset = cycle;
        if (0x5000..0x6000).contains(&addr) && !self.cg.lockout {
            match addr & 7 {
                0 => set_bits(
                    &mut self.cg.prg_base,
                    &[29, 28, 27, 26, 25, 24, 23, 22],
                    u32::from(value),
                ),
                1 => set_bits(
                    &mut self.cg.prg_base,
                    &[21, 20, 19, 18, 17, 16, 15, 14],
                    u32::from(value),
                ),
                2 => {
                    let mask = u32::from(value);
                    set_bits(&mut self.cg.chr_mask, &[18], mask >> 7);
                    set_bits(&mut self.cg.prg_mask, &[20, 19, 18, 17, 16, 15, 14], mask);
                }
                3 => {
                    let bits = u32::from(value);
                    set_bits(&mut self.cg.prg_mode, &[2, 1, 0], bits >> 5);
                    set_bits(&mut self.cg.chr[0], &[7, 6, 5, 4, 3], bits & 0x1F);
                }
                4 => {
                    let bits = u32::from(value);
                    set_bits(&mut self.cg.chr_mode, &[2, 1, 0], bits >> 5);
                    set_bits(&mut self.cg.chr_mask, &[17, 16, 15, 14, 13], bits & 0x1F);
                }
                5 => {
                    let bits = u32::from(value);
                    set_bits(&mut self.cg.chr[0], &[8], bits >> 7);
                    set_bits(&mut self.cg.prg[0], &[5, 4, 3, 2, 1], bits >> 2);
                    set_bits(&mut self.cg.sram_page, &[1, 0], bits);
                }
                6 => {
                    let bits = u32::from(value);
                    set_bits(&mut self.cg.flags, &[2, 1, 0], bits >> 5);
                    set_bits(&mut self.cg.mapper, &[4, 3, 2, 1, 0], bits & 0x1F);
                }
                _ => {
                    let bits = u32::from(value);
                    self.cg.lockout = (bits >> 7) & 1 != 0;
                    set_bits(&mut self.cg.mapper, &[5], bits >> 6);
                    self.cg.four_screen = (bits >> 5) & 1 != 0;
                    set_bits(&mut self.cg.mirroring, &[1, 0], bits >> 3);
                    self.flash.set_enabled(bits & 4 != 0);
                    self.cg.can_write_chr = (bits >> 1) & 1 != 0;
                    self.cg.sram_enabled = bits & 1 != 0;
                    if self.cg.mapper == 0x11 {
                        self.cg.prg[1] = !2;
                    }
                    if self.cg.mapper == 0x17 {
                        self.cg.map_rom_on_6000 = true;
                    }
                    if self.cg.mapper == 0x0E {
                        self.cg.prg[1] = 1;
                    }
                }
            }
        }
        if addr < 0x8000 {
            self.write_low_register(addr, value);
        } else if self.flash.enabled {
            self.flash
                .write(self.core.prg8[usize::from(addr >> 13) & 3], addr, value);
        }
        // Mapper #189: low-window PRG nibble OR.
        if self.cg.mapper == 0x14 && (self.cg.flags & 2) != 0 && (0x4120..0x8000).contains(&addr) {
            let low = u32::from(value & 0x0F);
            let high = u32::from(value >> 4);
            set_bits(&mut self.cg.prg[0], &[5, 4, 3, 2], high | low);
        }
        // The inner mapper registers remain writable after the outer registers lock.
        if addr >= 0x8000 {
            let bits = u32::from(value);
            match self.cg.mapper {
                0x01 => {
                    if self.cg.flags & 1 != 0 && addr & 0x7000 == 0x1000 {
                        // The Camerica variant uses $9000-$9FFF for single-screen mirroring.
                        self.cg.mirroring = 2 | ((value >> 4) & 1);
                    } else {
                        set_bits(&mut self.cg.prg[0], &[5, 4, 3, 2, 1], bits);
                        // The legacy UNROM-512 profile shares UxROM's selector
                        // but declares exactly four writable 8 KiB CHR pages.
                        if self.cg.flags & 2 != 0
                            || (self.cg.flags == 0
                                && self.cg.can_write_chr
                                && self.cg_chr_mask == 31
                                && self.cg.chr_mode == 0)
                        {
                            // CHR mode 0 indexes 8 KiB pages, unlike the 1 KiB layout.
                            if self.cg.chr_mode == 0 {
                                set_bits(&mut self.cg.chr[0], &[4, 3], bits >> 5);
                            } else {
                                set_bits(&mut self.cg.chr[0], &[1, 0], bits >> 5);
                            }
                            if self.cg.flags & 2 != 0 {
                                self.cg.mirroring = 2 | (value >> 7);
                            }
                        }
                    }
                }
                0x02 => set_bits(&mut self.cg.chr[0], &[7, 6, 5, 4, 3], bits),
                // AxROM / BNROM. BNROM keeps the mirroring set by the outer register.
                0x08 => {
                    set_bits(&mut self.cg.prg[0], &[5, 4, 3, 2], bits);
                    if self.cg.flags & 1 == 0 {
                        self.cg.mirroring = 2 | ((value >> 4) & 1);
                    }
                }
                // GxROM latches both the 32 KiB PRG bank and the 8 KiB CHR bank.
                0x0B => {
                    set_bits(&mut self.cg.prg[0], &[3, 2], bits >> 4);
                    set_bits(&mut self.cg.chr[0], &[4, 3], bits);
                }
                _ => self.write_high_register(addr, value),
            }
        }
        // MMC3 personality of mapper `$14`.
        if addr >= 0x8000 && self.cg.mapper == 0x14 {
            let selector = ((addr >> 13) & 3) << 1 | (addr & 1);
            match selector {
                0 => {
                    set_bits(
                        &mut self.cg.mmc3_internal,
                        &[2, 1, 0],
                        u32::from(value & 0x07),
                    );
                    if (self.cg.flags & 2) == 0 && (self.cg.flags & 4) == 0 {
                        self.cg.prg_mode = if (value & 0x40) != 0 { 0x05 } else { 0x04 };
                    }
                    if (self.cg.flags & 4) == 0 {
                        self.cg.chr_mode = if (value & 0x80) != 0 { 0x03 } else { 0x02 };
                    }
                }
                1 => match self.cg.mmc3_internal & 7 {
                    0 => set_bits(
                        &mut self.cg.chr[0],
                        &[7, 6, 5, 4, 3, 2, 1, 0],
                        u32::from(value),
                    ),
                    1 => set_bits(
                        &mut self.cg.chr[2],
                        &[7, 6, 5, 4, 3, 2, 1, 0],
                        u32::from(value),
                    ),
                    2 => set_bits(
                        &mut self.cg.chr[4],
                        &[7, 6, 5, 4, 3, 2, 1, 0],
                        u32::from(value),
                    ),
                    3 => set_bits(
                        &mut self.cg.chr[5],
                        &[7, 6, 5, 4, 3, 2, 1, 0],
                        u32::from(value),
                    ),
                    4 => set_bits(
                        &mut self.cg.chr[6],
                        &[7, 6, 5, 4, 3, 2, 1, 0],
                        u32::from(value),
                    ),
                    5 => set_bits(
                        &mut self.cg.chr[7],
                        &[7, 6, 5, 4, 3, 2, 1, 0],
                        u32::from(value),
                    ),
                    6 => {
                        if (self.cg.flags & 2) == 0 {
                            set_bits(
                                &mut self.cg.prg[0],
                                &[7, 6, 5, 4, 3, 2, 1, 0],
                                u32::from(value),
                            );
                        }
                    }
                    _ => {
                        if (self.cg.flags & 2) == 0 {
                            set_bits(
                                &mut self.cg.prg[1],
                                &[7, 6, 5, 4, 3, 2, 1, 0],
                                u32::from(value),
                            );
                        }
                    }
                },
                2 => {
                    if (self.cg.flags & 4) == 0 {
                        self.cg.mirroring = value & 1;
                    }
                }
                4 => self.core.irq_latch = value,
                5 => self.core.irq_reload = true,
                6 => {
                    self.core.irq_asserted = false;
                    self.core.irq_enabled = false;
                }
                7 => {
                    if (self.cg.flags & 4) == 0 {
                        self.core.irq_enabled = true;
                    }
                }
                _ => {}
            }
        }
        self.sync(cart);
    }

    /// `COOLGIRL_WRITE`'s SRAM window (`setprg8r(WRAM_CHIP, 0x6000, sram_page)`).
    fn sram_write(&mut self, addr: u16, value: u8) {
        let size = self.wram.len();
        if size == 0 {
            return;
        }
        let offset = usize::from(addr & 0x1FFF);
        let index = (usize::from(self.cg.sram_page) * 0x2000 + offset) % size;
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    fn read_low(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.cg.map_rom_on_6000 {
            return self.read_bank(cart, addr);
        }
        if !self.cg.sram_enabled {
            return ctx.open_bus;
        }
        let size = self.wram.len();
        if size == 0 {
            return 0;
        }
        let offset = usize::from(addr & 0x1FFF);
        let index = (usize::from(self.cg.sram_page) * 0x2000 + offset) % size;
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn read_exp(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.inner
            .read(&self.cg, addr, ctx.open_bus, self.core.irq_asserted)
    }
    fn read_exp_live(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let value = self.read_exp(addr, ctx);
        if self.cg.mapper == 0x0f && addr == 0x5204 {
            self.core.irq_asserted = false;
        }
        value
    }

    fn read_chr_slot(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = usize::from((addr >> 10) & 7);
        let offset = usize::from(addr & 0x3FF);
        match self.core.chr1k[slot] {
            ChrSrc::Chip(bank) => {
                let bank = (bank & self.cg_chr_mask).max(0) as usize;
                cart.chr.get(bank * 1024 + offset).copied().unwrap_or(0)
            }
            // COOLGIRL never selects the board-private CHR chip.
            ChrSrc::Ram(_) => 0,
        }
    }

    fn nt_read_page(&self, addr: u16) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        self.nt_ram.get(index).copied().unwrap_or(0)
    }

    fn nt_write_page(&mut self, addr: u16, value: u8) {
        let page = usize::from((addr >> 10) & 3);
        let index = usize::from(self.nt_pages[page]) * 0x400 + usize::from(addr & 0x3FF);
        if let Some(cell) = self.nt_ram.get_mut(index) {
            *cell = value;
        }
    }
}

impl Mapper for Mapper342 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.inner
            .timer
            .tick(self.cg.mapper, &mut self.core.irq_asserted);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        vec![self.wram.clone(), self.flash.encode()]
    }
    fn write_battery_blocks(&self, writer: Option<&mut StateWriter>) -> usize {
        if let Some(w) = writer {
            w.write_sized_bytes(&self.wram);
            self.flash.write_payload(w);
        }
        2
    }
    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        self.restore_storage(blocks);
    }
    fn set_battery_slices(&mut self, blocks: &[&[u8]]) {
        self.restore_storage(blocks);
    }
    fn wants_cpu_tick(&self) -> bool {
        self.inner.timer.control != 0
    }

    fn switches_ppu_clock(&self) -> bool {
        true
    }

    fn clocks_only_on_hblank(&self) -> bool {
        // $5204 tracks rendering even between IRQ edges. TkSROM uses the
        // current CHR page for CIRAM A10. MMC2/MMC4 update in ppu_read,
        // after the pattern byte is read, independently of this callback.
        self.cg.mapper != 0x0f && !(self.cg.mapper == 0x14 && self.cg.flags & 1 != 0)
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        // Battery-equipped boards store the entire SRAM alongside the flash.
        if !cart.battery && cart.prg_ram_save_size == 0 {
            self.wram.fill(0);
        }
        self.nt_ram.fill(0);
        self.core.reset_regs();
        self.core.a000b = 0;
        self.core.a001b = 0;
        self.core.low = LowMap::Nothing;
        self.nt_pages = [0, 1, 0, 1];
        self.coolgirl_clear();
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.coolgirl_clear();
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp_live(addr, ctx);
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr, ctx);
        }
        self.read_bank(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(addr, ctx);
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr, ctx);
        }
        self.read_bank(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.now = ctx.cpu_cycle;
        self.coolgirl_write(cart, addr, value);
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp_live(addr, ctx)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, val: u8, ctx: &CpuBusCtx) {
        self.now = ctx.cpu_cycle;
        self.coolgirl_write(cart, addr, val);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, ctx: &CpuBusCtx) {
        self.now = ctx.cpu_cycle;
        self.coolgirl_write(cart, addr, val);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let value = self.read_chr_slot(cart, addr);
        if !ctx.display_only && self.cg.mapper == 0x11 && self.cg.chr_mode == 5 {
            let high = addr & 0x1000 != 0;
            let mask = if high || self.cg.flags & 1 != 0 {
                0xff8
            } else {
                0xfff
            };
            let latch = match addr & mask {
                0xfd8 => false,
                0xfe8 => true,
                _ => return value,
            };
            if high {
                self.inner.upper_latch = latch;
            } else {
                self.cg.ppu_latch0 = u8::from(latch);
            }
            let slot = if high { 4 } else { 0 };
            let bank = i32::from(self.cg.chr[slot + usize::from(latch)]) & self.cg_chr_mask;
            self.set_chr4(slot, bank >> 2);
        }
        value
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        let page = usize::from((addr_bus & 0x1FFF) >> 10);
        if self.cg.mapper == 0x0f {
            self.inner.rendering = ctx.render_enabled && (0..240).contains(&ctx.scanline);
        }
        if self.cg.mapper == 0x14 && (self.cg.flags & 1) != 0 {
            let mirroring = if self.cg.tk_smir[page & 7] != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
            cart.mirroring = mirroring;
            self.nt_pages = pages_from_mirroring(mirroring);
        }
        if ctx.rendered_hblank() {
            match self.cg.mapper {
                0x06 if matches!(ctx.scanline, 127 | 239) => {
                    self.cg.ppu_latch0 = u8::from(ctx.scanline == 127);
                    if self.cg.chr_mode == 1 {
                        self.sync(cart);
                    }
                }
                0x0f if self.inner.timer.control != 0
                    && ctx.scanline + 1 == i32::from(self.inner.timer.latch) =>
                {
                    self.core.irq_asserted = true
                }
                0x14 | 0x16 | 0x0d => self.clock_scanline(),
                _ => {}
            }
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read_page(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_read_page(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.nt_write_page(addr, value);
    }

    fn state_size_lower_bound(&self) -> usize {
        self.wram.len() + self.nt_ram.len() + self.flash.payload_len()
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_i32(self.cg_chr_mask);
        w.write_i64(self.lreset);
        w.write_sized_bytes(&self.wram);
        w.write_sized_bytes(&self.nt_ram);
        w.write_bytes(&self.nt_pages);
        w.write_u8(u8::from(self.cg.sram_enabled));
        w.write_u8(self.cg.sram_page);
        w.write_u8(u8::from(self.cg.can_write_chr));
        w.write_u8(u8::from(self.cg.map_rom_on_6000));
        w.write_u8(self.cg.flags);
        w.write_u8(self.cg.mapper);
        w.write_u8(self.cg.mirroring);
        w.write_u8(u8::from(self.cg.four_screen));
        w.write_u8(u8::from(self.cg.lockout));
        w.write_u32(self.cg.prg_base);
        w.write_u32(self.cg.prg_mask);
        w.write_u8(self.cg.prg_mode);
        w.write_u8(self.cg.prg_bank_6000);
        w.write_bytes(&self.cg.prg);
        w.write_u32(self.cg.chr_mask);
        w.write_u8(self.cg.chr_mode);
        for bank in self.cg.chr {
            w.write_u16(bank);
        }
        w.write_bytes(&self.cg.tk_smir);
        w.write_u8(self.cg.ppu_latch0);
        // Bit 7 is outside the three-bit MMC3 selector. Older states end here.
        w.write_u8(self.cg.mmc3_internal | 0x80);
        self.inner.save(w);
        self.flash.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        self.cg_chr_mask = r.read_i32()?;
        self.lreset = r.read_i64()?;
        let wram = r.read_sized_bytes()?.to_vec();
        if !self.wram.is_empty() {
            self.wram = wram;
        }
        let nt_ram = r.read_sized_bytes()?.to_vec();
        if !self.nt_ram.is_empty() {
            self.nt_ram = nt_ram;
        }
        r.read_into(&mut self.nt_pages)?;
        self.cg.sram_enabled = r.read_u8()? != 0;
        self.cg.sram_page = r.read_u8()?;
        self.cg.can_write_chr = r.read_u8()? != 0;
        self.cg.map_rom_on_6000 = r.read_u8()? != 0;
        self.cg.flags = r.read_u8()?;
        self.cg.mapper = r.read_u8()?;
        self.cg.mirroring = r.read_u8()?;
        self.cg.four_screen = r.read_u8()? != 0;
        self.cg.lockout = r.read_u8()? != 0;
        self.cg.prg_base = r.read_u32()?;
        self.cg.prg_mask = r.read_u32()?;
        self.cg.prg_mode = r.read_u8()?;
        self.cg.prg_bank_6000 = r.read_u8()?;
        r.read_into(&mut self.cg.prg)?;
        self.cg.chr_mask = r.read_u32()?;
        self.cg.chr_mode = r.read_u8()?;
        for bank in &mut self.cg.chr {
            *bank = r.read_u16()?;
        }
        r.read_into(&mut self.cg.tk_smir)?;
        self.cg.ppu_latch0 = r.read_u8()?;
        let selector = r.read_u8()?;
        self.cg.mmc3_internal = selector & 7;
        if selector & 0x80 != 0 {
            self.inner = Inner::load(r)?;
            self.flash.load(r)?;
        } else {
            self.inner = Inner::default();
            self.flash.reset();
            self.cg.ppu_latch0 = 0;
        }
        self.sync(cart);
        Ok(())
    }
}

/// CIRAM pages selected by a [`Mirroring`] value.
fn pages_from_mirroring(mirroring: Mirroring) -> [u8; 4] {
    match mirroring {
        Mirroring::Horizontal => [0, 0, 1, 1],
        Mirroring::Vertical => [0, 1, 0, 1],
        Mirroring::SingleLow => [0, 0, 0, 0],
        Mirroring::SingleHigh => [1, 1, 1, 1],
        Mirroring::FourScreen => [0, 1, 2, 3],
    }
}

/// COOLGIRL's bit-field write: `bits[i]` takes bit `count - 1 - i` of `source`.
fn set_bits<T: BitField>(target: &mut T, bits: &[u8], source: u32) {
    let mut value = target.to_u32();
    let count = bits.len() as u32;
    for (i, bit) in bits.iter().enumerate() {
        let new_bit = (source >> (count - i as u32 - 1)) & 1;
        if new_bit != 0 {
            value |= 1 << bit;
        } else {
            value &= !(1 << bit);
        }
    }
    *target = T::from_u32(value);
}

/// Integer field helper for COOLGIRL's bit-field writes.
trait BitField: Copy {
    fn to_u32(self) -> u32;
    fn from_u32(value: u32) -> Self;
}

impl BitField for u8 {
    fn to_u32(self) -> u32 {
        u32::from(self)
    }
    fn from_u32(value: u32) -> u8 {
        value as u8
    }
}

impl BitField for u16 {
    fn to_u32(self) -> u32 {
        u32::from(self)
    }
    fn from_u32(value: u32) -> u16 {
        value as u16
    }
}

impl BitField for u32 {
    fn to_u32(self) -> u32 {
        self
    }
    fn from_u32(value: u32) -> u32 {
        value
    }
}
