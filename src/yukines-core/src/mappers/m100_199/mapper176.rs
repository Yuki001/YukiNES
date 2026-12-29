//! Mapper 176: BMC-FK23C / FK23CA — enhanced MMC3 with outer PRG/CHR bank
//! registers, NROM/UNROM modes, CNROM latch, extended MMC3 mode, optional
//! DIP-switch address mask and (FS005) extended WRAM banking.
//!
//! The IRQ counter uses filtered PPU A12 pulses, including those generated
//! by software while rendering is off.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

/// Mapper 176.
pub struct Mapper176 {
    fk: [u8; 8],  // fk23_regs (JX9003B uses all 8)
    m3: [u8; 12], // mmc3_regs
    m3_ctrl: u8,
    m3_mirr: u8,
    m3_wram: u8,
    irq_count: u8,
    irq_latch: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_asserted: bool,
    latch: u8, // CNROM/UNROM data latch
    dipswitch: i32,
    sub_type: i32, // NES 2.0 submapper / iNES heuristic
    // Some 1 MiB single-game RPG boards were assigned 176.1. They expose
    // seven MMC3 PRG bits and have no FK23 outer registers.
    wide_mmc3: bool,
    // These YH multicarts use the RAM at $6000 even with $A001.7 clear.
    fixed_wram: bool,
    dipsw_enable: bool,
    after_power: bool,
    wram: Vec<u8>,
    /// Separate pattern RAM on boards populated with both CHR ROM and RAM.
    chr_ram: Vec<u8>,
    a12_filter: u8,
}

impl Mapper176 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper176 {
        let rom16 = cart.prg.len() / 16384; // ROM_size (16 KiB units)
        let vrom8 = if cart.chr_is_ram {
            0
        } else {
            cart.chr.len() / 8192 // VROM_size (8 KiB units)
        };
        let (sub_type, after_power, wram_size) = if cart.quirk == RomQuirk::Fs005Mmc3Mirroring {
            (2, false, 32 * 1024)
        } else if cart.nes2 {
            // Only FS005/FS006 banks 32 KiB of battery RAM via $A001.
            // Some early headers describe the chips but omit submapper 2.
            let sub_type = if cart.submapper == 0
                && cart.battery
                && cart.chr_is_ram
                && cart.prg_ram_size == 0
                && cart.prg_ram_save_size == 32768
            {
                2
            } else {
                i32::from(cart.submapper)
            };
            // FS005 never has DIP switches
            let after_power = sub_type != 2;
            // NES 2.0 PRG-RAM size fields, 8 KiB minimum
            let wram = usize::max(8192, cart.prg_ram_size + cart.prg_ram_save_size);
            (sub_type, after_power, wram)
        } else if cart.from_unif {
            // UNIF `fk23c.c` entry points: the board name selects the PCB
            // variant (`submapper`) and its WRAM size is fixed by the
            // corresponding `*_Init` function.
            let sub_type = i32::from(cart.submapper);
            let after_power = sub_type != 2;
            (sub_type, after_power, cart.prg_ram_size)
        } else if cart.battery {
            // Waixing boards have 32 KiB battery backed WRAM
            (2, false, 32768)
        } else {
            // always enable WRAM for iNES-headered files
            // Multicart PRG/CHR shape heuristic (2048+2048 / 2048+1024 /
            // 2048+512 / 2048+0 / 1024+512 KiB dumps)
            let known_shape = rom16 == 128 && matches!(vrom8, 0 | 64 | 128 | 256)
                || (rom16 == 64 && vrom8 == 64);
            let st = i32::from(!known_shape && cart.quirk != RomQuirk::Fk23NromMenu);
            (st, true, 8192)
        };
        // UNIF Super24 has no WRAM. The 2 MiB + 512 KiB Rockman FK23C
        // also has 8 KiB of pattern RAM alongside its CHR ROM.
        let chr_ram_size = if cart.from_unif && sub_type == 2 {
            if rom16 >= 4096 / 16 {
                256 * 1024
            } else {
                8 * 1024
            }
        } else if cart.from_unif && sub_type == 0 && !cart.chr_is_ram
            && (wram_size == 0 || (rom16 == 128 && vrom8 == 64))
        {
            8192
        } else if cart.nes2 && !cart.chr_is_ram {
            cart.chr_ram_size
        } else {
            0
        };
        let mut board = Mapper176 {
            fk: [0; 8],
            m3: [0; 12],
            m3_ctrl: 0,
            m3_mirr: 0,
            m3_wram: 0,
            irq_count: 0,
            irq_latch: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_asserted: false,
            latch: 0,
            dipswitch: 0,
            sub_type,
            wide_mmc3: sub_type == 1 && cart.battery && cart.chr_is_ram
                && cart.prg.len() == 1024 * 1024 && wram_size == 8192,
            fixed_wram: sub_type == 0 && cart.quirk == RomQuirk::FixedWorkRam,
            dipsw_enable: false,
            after_power,
            wram: vec![0u8; wram_size],
            chr_ram: vec![0u8; chr_ram_size],
            a12_filter: 0,
        };
        board.power_on(cart);
        board
    }

    fn invert_prg(&self) -> bool {
        (self.m3_ctrl & 0x40) != 0
    }

    fn invert_chr(&self) -> bool {
        (self.m3_ctrl & 0x80) != 0
    }

    fn wram_on(&self) -> bool {
        !self.wram.is_empty() && (self.fixed_wram || (self.m3_wram & 0x80) != 0)
    }

    fn wram_ext(&self) -> bool {
        (self.m3_wram & 0x20) != 0 && self.sub_type == 2 // FS005 only
    }

    fn fk23_on(&self) -> bool {
        (self.m3_wram & 0x40) != 0 || !self.wram_ext()
    }

    fn prg_mode(&self) -> u8 {
        self.fk[0] & 0x07
    }

    fn mmc3_ext(&self) -> bool {
        (self.fk[3] & 0x02) != 0
    }

    fn chr8k_mode(&self) -> bool {
        (self.fk[0] & 0x40) != 0
    }

    fn chr_cnrom_mode(&self) -> bool {
        (self.fk[0] & 0x20) == 0 && (self.sub_type == 1 || self.sub_type == 5)
    }

    fn chr_outer_size(&self) -> bool {
        (self.fk[0] & 0x10) != 0
    }

    fn reset_registers(&mut self, cart: &mut CartData) {
        self.fk = [0; 8];
        if self.sub_type == 1 {
            self.fk[1] = 0xFF;
        }
        self.m3 = [0, 2, 4, 5, 6, 7, 0, 1, 0xFE, 0xFF, 0xFF, 0xFF];
        self.m3_wram = 0x80;
        self.m3_ctrl = 0;
        self.m3_mirr = 0;
        self.a12_filter = 0;
        self.irq_count = 0;
        self.irq_latch = 0;
        self.irq_reload = false;
        self.irq_enabled = false;
        self.irq_asserted = false;
        self.apply_mirroring(cart);
    }

    fn apply_mirroring(&self, cart: &mut CartData) {
        // Some conversions retain the MMC3's one-bit mirroring latch.
        let mask = if self.sub_type == 2 && cart.quirk != RomQuirk::Fs005Mmc3Mirroring {
            0x03
        } else {
            0x01
        };
        cart.mirroring = match self.m3_mirr & mask {
            0 => Mirroring::Vertical,
            1 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            _ => Mirroring::SingleHigh,
        };
    }

    fn compute_prg_base(&self) -> i32 {
        let mut prg_base = i32::from(self.fk[1] & 0x7F); // first 2 MiB, common to all variants
        match self.sub_type {
            2 => {
                // FS005
                prg_base |= (i32::from(self.fk[0]) << 4 & 0x080)
                    | (i32::from(self.fk[0]) << 1 & 0x100)
                    | (i32::from(self.fk[2]) << 3 & 0x600)
                    | (i32::from(self.fk[2]) << 6 & 0x800);
            }
            3 => prg_base |= i32::from(self.fk[5]) << 7, // JX9003B
            4 => prg_base |= i32::from(self.fk[2]) & 0x80, // GameStar Smart Genius Deluxe
            5 => prg_base = (prg_base & 0x1F) | (i32::from(self.fk[5]) << 5), // HST-162
            _ => {}
        }
        prg_base
    }

    fn fixed_c(&self) -> i32 {
        // normally-fixed $C000 bank
        if self.mmc3_ext() {
            i32::from(self.m3[8])
        } else {
            0xFE
        }
    }

    fn fixed_e(&self) -> i32 {
        // normally-fixed $E000 bank
        if self.mmc3_ext() {
            i32::from(self.m3[9])
        } else {
            0xFF
        }
    }

    fn prg_banks8(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 8192)
    }

    fn prg_banks16(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 16384)
    }

    fn prg_banks32(cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 32768)
    }

    fn chr_banks1(cart: &CartData) -> i32 {
        i32::max(1, cart.chr.len() as i32 / 1024)
    }

    fn prg_read(&self, cart: &CartData, addr: u16) -> u8 {
        let mode = self.prg_mode();
        if mode <= 2 {
            // MMC3 with 512/256/128 KiB (or 2 MiB extended) addressable
            let mut mask = 0x3F >> mode;
            if self.sub_type == 1 && mode == 0 {
                if self.mmc3_ext() {
                    mask = 0xFF; // FK-xxx
                } else if self.wide_mmc3 {
                    mask = 0x7F;
                }
            }
            if self.sub_type == 3 && mode == 0 {
                mask = 0xFF; // JX9003B
            }
            let prg_base = (self.compute_prg_base() << 1) & !mask; // 16 -> 8 KiB units
            let v = if addr < 0xA000 {
                if self.invert_prg() {
                    self.fixed_c()
                } else {
                    i32::from(self.m3[6])
                }
            } else if addr < 0xC000 {
                i32::from(self.m3[7])
            } else if addr < 0xE000 {
                if self.invert_prg() {
                    i32::from(self.m3[6])
                } else {
                    self.fixed_c()
                }
            } else {
                self.fixed_e()
            };
            let bank = (v & mask) | prg_base;
            let b = bank.rem_euclid(Self::prg_banks8(cart));
            return cart
                .prg
                .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0);
        }
        if mode == 3 {
            // NROM-128
            let b = self.compute_prg_base().rem_euclid(Self::prg_banks16(cart));
            return cart
                .prg
                .get((b * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        if mode == 4 {
            // NROM-256
            let b = (self.compute_prg_base() >> 1).rem_euclid(Self::prg_banks32(cart));
            return cart
                .prg
                .get((b * 32768) as usize | usize::from(addr & 0x7FFF))
                .copied()
                .unwrap_or(0);
        }
        if mode == 5 {
            // UNROM
            let b = if addr < 0xC000 {
                (i32::from(self.latch) & 0x07) | (self.compute_prg_base() & !0x07)
            } else {
                0x07 | self.compute_prg_base()
            };
            let bank = b.rem_euclid(Self::prg_banks16(cart));
            return cart
                .prg
                .get((bank * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        0xFF // PRG modes 6-7 are undefined hardware (no mapping installed)
    }

    fn select_chr_ram(&self, bank: i32) -> bool {
        // SC-03 uploads patterns with D5 set and keeps them selected across
        // PRG switches. D6 selects flat CHR ROM instead. FS005 can separately
        // overlay just the first eight 1 KiB pages via $A001.
        !self.chr_ram.is_empty()
            && (self.fk[0] & 0x60 == 0x20 || (self.chr_mixed() && bank < 8))
    }

    fn chr_mixed(&self) -> bool {
        self.wram_ext() && (self.m3_wram & 0x04) != 0
    }

    fn map_chr_bank(&self, addr: u16) -> (i32, bool) {
        // outer 8 KiB CHR bank
        let outer = i32::from(self.fk[2])
            | if self.sub_type == 3 {
                i32::from(self.fk[6]) << 8
            } else {
                0
            };
        if self.chr8k_mode() {
            // MMC3 CHR registers ignored; outer bank + optional CNROM latch
            let mask = if self.chr_cnrom_mode() {
                if self.chr_outer_size() {
                    0x01
                } else {
                    0x03
                }
            } else {
                0x00
            };
            // subtype 1: bits come either from outer bank or latch; subtype 5: OR'd
            let bank8 = if self.sub_type == 5 {
                (outer | (i32::from(self.latch) & mask)) << 3
            } else {
                ((outer & !mask) | (i32::from(self.latch) & mask)) << 3
            };
            let v8 = bank8 + i32::from(addr >> 10);
            let ram = self.select_chr_ram(v8);
            return (v8, ram);
        }
        let cmask = if self.chr_outer_size() { 0x7F } else { 0xFF };
        let outer_b = (outer << 3) & !cmask; // 8 KiB -> 1 KiB banks
        let phys = (if self.invert_chr() { 0x1000 } else { 0 }) ^ i32::from(addr);
        let reg = if self.mmc3_ext() {
            match phys {
                0x0000..=0x03FF => i32::from(self.m3[0]),
                0x0400..=0x07FF => i32::from(self.m3[10]),
                0x0800..=0x0BFF => i32::from(self.m3[1]),
                0x0C00..=0x0FFF => i32::from(self.m3[11]),
                0x1000..=0x13FF => i32::from(self.m3[2]),
                0x1400..=0x17FF => i32::from(self.m3[3]),
                0x1800..=0x1BFF => i32::from(self.m3[4]),
                _ => i32::from(self.m3[5]),
            }
        } else if phys < 0x1000 {
            let r = i32::from(self.m3[(phys >> 11) as usize]);
            if ((phys >> 10) & 1) != 0 {
                r | 0x01
            } else {
                r & 0xFE
            }
        } else {
            i32::from(self.m3[(2 + ((phys - 0x1000) >> 10)) as usize])
        };
        let bank = (reg & cmask) | outer_b;
        let ram = self.select_chr_ram(bank);
        (bank, ram)
    }
}

impl Mapper for Mapper176 {
    crate::mappers::private_ram!(wram);
    crate::mappers::private_ram!(chr_ram);

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    // `$6000-7FFF` handled manually
    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.dipswitch = 0;
        self.dipsw_enable = false;
        self.after_power = self.sub_type != 2;
        self.latch = 0;
        self.reset_registers(cart);
    }

    /// `fk23c` reset: soft reset re-initializes all registers and, once
    /// a game wrote to `$5020+`, advances the DIP switch (multicart cycling).
    fn reset(&mut self, cart: &mut CartData) {
        if self.dipsw_enable {
            self.dipswitch = (self.dipswitch + 1) & 7;
        }
        self.reset_registers(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if !self.wram_on() && !self.wram_ext() {
            return 0xFF; // WRAM disabled: open bus
        }
        let bank = if self.wram_ext() {
            i32::from(self.m3_wram & 3)
        } else {
            0
        };
        let index = ((bank * 8192 + i32::from(addr & 0x1FFF)) as usize) % self.wram.len();
        self.wram[index]
    }

    /// `fk23c SyncWRAM`: extended WRAM mode maps bank `(mmc3_wram&3)+1` at `$4000`.
    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4000..0x5000).contains(&addr) && self.wram_ext() {
            let index = (((i32::from(self.m3_wram & 3) + 1) * 8192 + i32::from(addr & 0xFFF))
                as usize)
                % self.wram.len();
            return self.wram[index];
        }
        // FK23 registers are write-only. A menu probing $5000 sees the
        // preceding bus byte, including the high operand of LDA $5000.
        ctx.open_bus
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.wram_on() && !self.wram_ext() {
            return;
        }
        let bank = if self.wram_ext() {
            i32::from(self.m3_wram & 3)
        } else {
            0
        };
        let index = ((bank * 8192 + i32::from(addr & 0x1FFF)) as usize) % self.wram.len();
        self.wram[index] = value;
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.wide_mmc3 {
            return;
        }
        if self.sub_type == 5 && (0x4800..0x5000).contains(&addr) {
            self.fk[5] = value; // Write4800: HST-162 separate outer-bank register
            return;
        }
        if addr < 0x5000 {
            return;
        }
        // DIP-switch detection heuristic (see fk23c.c header comment)
        if self.after_power && addr > 0x5010 && addr != 0x5FF3 {
            self.after_power = false;
            self.dipsw_enable = addr >= 0x5020;
        }
        if self.fk23_on() && (addr & (0x10u16 << self.dipswitch)) != 0 {
            let index = usize::from(addr & if self.sub_type == 3 { 7 } else { 3 });
            self.fk[index] = value;
        } else if self.wram_ext() {
            // FK23 registers disabled: $5000-$5FFF maps to the second 4 KiB of
            // the 8 KiB WRAM bank (mmc3_wram & 3) + 1 mapped at $4000.
            let ofs = (((i32::from(self.m3_wram & 3) + 1) * 8192
                + 0x1000
                + i32::from(addr & 0xFFF)) as usize)
                % self.wram.len();
            self.wram[ofs] = value;
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.latch = value; // CNROM/UNROM latch updated on any $8000-$FFFF write
        match addr & 0xE001 {
            0x8000 => {
                if (addr & 2) != 0 {
                    return; // $8002/$8003 writes ignored (verified on hardware)
                }
                let mut v = value;
                // Subtype 2 swaps MMC3 register indexes $46/$47
                if self.sub_type == 2 {
                    if v == 0x46 {
                        v = 0x47;
                    } else if v == 0x47 {
                        v = 0x46;
                    }
                }
                self.m3_ctrl = v;
            }
            0x8001 => {
                if (addr & 2) != 0 {
                    return;
                }
                let ctrl_mask = if self.mmc3_ext() { 0x0F } else { 0x07 };
                let index = usize::from(self.m3_ctrl & ctrl_mask);
                // This NROM menu does not clock the switchable MMC3 PRG pages.
                if matches!(index, 6 | 7) && self.prg_mode() == 4
                    && cart.quirk == RomQuirk::Fk23NromMenu
                {
                    return;
                }
                if index < 12 {
                    self.m3[index] = value;
                }
            }
            0xA000 => {
                self.m3_mirr = value;
                self.apply_mirroring(cart);
            }
            0xA001 => {
                // ignore bits when the RAM configuration register is disabled
                self.m3_wram = if (value & 0x20) == 0 {
                    value & 0xC0
                } else {
                    value
                };
            }
            0xC000 => self.irq_latch = value,
            0xC001 => self.irq_reload = true,
            0xE000 => {
                self.irq_asserted = false;
                self.irq_enabled = false;
            }
            _ => self.irq_enabled = true, // 0xE001
        }
    }

    /// Host DIP switch (`dipswitch`, 0..7) selecting which `$50xx` address bit
    /// decodes the multiplier registers.
    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        // `runner_set_dip`: write the DIP and re-run `GameStateRestore` (Sync).
        self.dipswitch = i32::from(value & 7);
        let _ = cart;
        true
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let (bank, ram) = self.map_chr_bank(addr);
        let b = bank.rem_euclid(Self::chr_banks1(cart));
        if ram {
            let banks = i32::max(1, self.chr_ram.len() as i32 / 1024);
            let index = bank.rem_euclid(banks) * 1024 + i32::from(addr & 0x3FF);
            return self.chr_ram.get(index as usize).copied().unwrap_or(0);
        }
        cart.chr
            .get((b * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let addr = addr & 0x1FFF;
        let (bank, ram) = self.map_chr_bank(addr);
        if ram {
            let banks = i32::max(1, self.chr_ram.len() as i32 / 1024);
            let index = bank.rem_euclid(banks) * 1024 + i32::from(addr & 0x3FF);
            if let Some(cell) = self.chr_ram.get_mut(index as usize) {
                *cell = value;
            }
            return;
        }
        if !cart.chr_is_ram {
            return;
        }
        let b = bank.rem_euclid(Self::chr_banks1(cart));
        let index = (b * 1024) as usize | usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.a12_filter = self.a12_filter.saturating_sub(1);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        if addr_bus & 0x1000 == 0 {
            return;
        }
        // Each high sample extends the filter. Short gaps within the same
        // group of pattern fetches must not clock another scanline.
        let armed = self.a12_filter == 0;
        self.a12_filter = 5;
        if !armed {
            return;
        }
        if self.irq_count == 0 || self.irq_reload {
            self.irq_count = self.irq_latch;
        } else {
            self.irq_count -= 1;
        }
        if self.irq_count == 0 && self.irq_enabled {
            self.irq_asserted = true;
        }
        self.irq_reload = false;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.fk);
        w.write_bytes(&self.m3);
        w.write_u8(self.m3_ctrl);
        w.write_u8(self.m3_mirr);
        w.write_u8(self.m3_wram);
        w.write_u8(self.irq_count);
        w.write_u8(self.irq_latch);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_u8(self.latch);
        w.write_i32(self.dipswitch);
        w.write_bool(self.dipsw_enable);
        w.write_bool(self.after_power);
        w.write_i32(i32::from(self.a12_filter));
        w.write_i32(self.wram.len() as i32);
        w.write_bytes(&self.wram);
        // Separate CHR RAM on mixed ROM/RAM boards.
        w.write_i32(self.chr_ram.len() as i32);
        w.write_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.fk)?;
        r.read_into(&mut self.m3)?;
        self.m3_ctrl = r.read_u8()?;
        self.m3_mirr = r.read_u8()?;
        self.m3_wram = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.latch = r.read_u8()?;
        self.dipswitch = r.read_i32()?;
        self.dipsw_enable = r.read_bool()?;
        self.after_power = r.read_bool()?;
        // The same state word held a scanline prescaler on older builds.
        self.a12_filter = r.read_i32()?.clamp(0, 5) as u8;
        let wl = r.read_i32()? as usize;
        let n = usize::min(wl, self.wram.len());
        let mut buf = vec![0u8; n];
        r.read_into(&mut buf)?;
        self.wram[..n].copy_from_slice(&buf);
        let cl = r.read_i32()? as usize;
        let m = usize::min(cl, self.chr_ram.len());
        let mut chr = vec![0u8; m];
        r.read_into(&mut chr)?;
        self.chr_ram[..m].copy_from_slice(&chr);
        // Older states stored zero bytes for NES 2.0 mixed boards.
        self.chr_ram[m..].fill(0);
        self.apply_mirroring(cart);
        Ok(())
    }
}
