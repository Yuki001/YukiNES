//! Nintendo MMC5 — iNES mapper 5 (ELROM/EKROM/ETROM/EWROM boards).
//!
//! Cartridge mapper family implementation.
//! Copyright (C) 2002 Xodnizel).

use crate::audio::mmc5::Mmc5Audio;
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::m500_640::mapper500::selection::Selector;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

/// MMC5 WRAM size.
const WRAM_SIZE: usize = 64 * 1024;

/// MMC5 (mapper 5).
pub struct Mapper005 {
    /// The Yhc ExROM board adds an outer window and a separate CHR RAM chip.
    selector: Option<Selector>,
    chr_ram: Vec<u8>,
    wram: Vec<u8>,
    nvram_len: usize,
    /// `MMC5WRAMIndex`, 255 = unmapped.
    wram_index: [u8; 8],
    ex_ram: Vec<u8>, // $5C00-$5FFF / nametable
    nt_ram: Vec<u8>, // internal 2 KiB nametable RAM

    prg_banks: [u8; 4],    // $5114-$5117
    chr_banks_a: [u16; 8], // $5120-$5127 (sprite set)
    chr_banks_b: [u16; 4], // $5128-$512B (background set)
    wram_page: u8,         // $5113
    wram_mask0: u8,
    wram_mask1: u8,
    ab_mode: u8, // last-written CHR set (0 = A, 1 = B)
    r5130: u8,
    psize: u8,
    vsize: u8,
    chr_mode: u8, // $5104 (EXRAM mode = value & 3)
    nt_mirroring: u8,
    nt_fill: u8,
    at_fill: u8,
    ex_attr_latch: u8,

    // scanline IRQ ($5203/$5204)
    irq_scanline: u8,
    irq_enable: u8,

    // vertical split ($5200-$5202)
    split_control: u8,
    split_scroll: u8,
    split_bank: u8,
    split_in_region: bool,
    split_tile_number: i32,
    split_tile: i32,
    split_scroll_row: u8,
    last_ppu_addr: u16,
    nt_read_counter: i32,
    irqr: u8,
    line_counter: u8,
    irq_asserted: bool,
    v_scanline: i32,

    // multiplier ($5205/$5206)
    mul0: u8,
    mul1: u8,

    audio: Mmc5Audio,
    machine: Machine,
}

impl Mapper005 {
    /// Creates the MMC5 board with the power-on register defaults.
    pub fn new(cart: &mut CartData) -> Mapper005 {
        let multicart = cart.mapper_number == 500 && cart.submapper == 6;
        let mut board = Mapper005 {
            selector: multicart.then(|| Selector::new(false)),
            chr_ram: if multicart { vec![0; 8192] } else { Vec::new() },
            wram: vec![0u8; WRAM_SIZE],
            nvram_len: cart.saved_work_ram_len(WRAM_SIZE),
            wram_index: [0; 8],
            ex_ram: vec![0u8; 0x400],
            nt_ram: vec![0u8; 0x800],
            prg_banks: [0xFF; 4],
            chr_banks_a: [0xFFFF; 8],
            chr_banks_b: [0xFFFF; 4],
            wram_page: 0,
            wram_mask0: 0xFF,
            wram_mask1: 0xFF,
            ab_mode: 0,
            r5130: 0,
            psize: 3,
            vsize: 3,
            chr_mode: 0,
            nt_mirroring: 0xFF,
            nt_fill: 0xFF,
            at_fill: 0xFF,
            ex_attr_latch: 0,
            irq_scanline: 0,
            irq_enable: 0,
            split_control: 0,
            split_scroll: 0,
            split_bank: 0,
            split_in_region: false,
            split_tile_number: 0,
            split_tile: 0,
            split_scroll_row: 0,
            last_ppu_addr: 0,
            nt_read_counter: 0,
            irqr: 0,
            line_counter: 0,
            irq_asserted: false,
            v_scanline: 0,
            mul0: 0,
            mul1: 0,
            audio: Mmc5Audio::new(),
            machine: Machine::Ntsc,
        };
        board.build_wram_index_table(cart);
        board
    }

    fn build_wram_index_table(&mut self, cart: &CartData) {
        // Bit 2 selects the socket. On an 8 KiB chip the other two
        // address lines are disconnected. An empty socket floats.
        let size = self
            .selector
            .as_ref()
            .map_or(cart.prg_ram_size + cart.prg_ram_save_size, |s| {
                s.active.wram_kib * 1024
            });
        self.wram_index = match (cart.nes2 || self.selector.is_some(), size) {
            (_, 0) if self.selector.is_some() => [255; 8],
            // Ice Challenge omits the RAM size but switches PRG through
            // the bank number stored at $606B in the first socket.
            (true, 0) if !cart.battery && cart.quirk != RomQuirk::Mmc5FirstRamSocket => [255; 8],
            (true, 0..=8192) => [0, 0, 0, 0, 255, 255, 255, 255],
            (true, 16384) => [0, 0, 0, 0, 1, 1, 1, 1],
            (true, 32768) => [0, 1, 2, 3, 255, 255, 255, 255],
            _ => [0, 1, 2, 3, 4, 5, 6, 7],
        };
    }

    /// Maps one CPU slot; returns `(offset, is_wram)` or `None` when unmapped.
    ///
    /// slot: 0 = `$6000`, 1 = `$8000`, 2 = `$A000`, 3 = `$C000`, 4 = `$E000`.
    fn map_slot(&self, cart: &CartData, slot: i32) -> Option<(usize, bool)> {
        if slot == 0 {
            let p = self.wram_index[(self.wram_page & 7) as usize];
            if p == 255 {
                return None;
            }
            return Some((usize::from(p) * 8192, true));
        }

        if cart.prg.is_empty() {
            return None; // no PRG ROM: open bus
        }

        let prg_banks8 = self
            .selector
            .as_ref()
            .map_or(cart.prg_bank_count(8192) as i32, |s| s.active.prg_mask + 1);
        let prg_banks16 = (prg_banks8 / 2).max(1);

        match self.psize & 3 {
            0 => {
                // In 32 KiB mode only $5117 drives PRG. The slot selects
                // the two low bank bits and all four pages are ROM.
                let bank = i32::from(self.prg_banks[3] & 0x7C) + slot - 1;
                Some((bank.rem_euclid(prg_banks8) as usize * 8192, false))
            }
            1 => {
                if slot <= 2 {
                    if (self.prg_banks[1] & 0x80) != 0 {
                        let offset = ((i32::from(self.prg_banks[1] & 0x7F) >> 1)
                            .rem_euclid(prg_banks16))
                            * 16384
                            + (slot - 1) * 8192;
                        return Some((offset as usize, false));
                    }
                    let base1 = i32::from(self.prg_banks[1] & 7 & 0xFE);
                    let p1 = self.wram_index[((base1 + (slot - 1)) & 7) as usize];
                    if p1 == 255 {
                        return None;
                    }
                    return Some((usize::from(p1) * 8192, true));
                }
                let offset = (((i32::from(self.prg_banks[3]) & 0x7F) >> 1).rem_euclid(prg_banks16))
                    * 16384
                    + (slot - 3) * 8192;
                Some((offset as usize, false))
            }
            2 => {
                if slot <= 2 {
                    if (self.prg_banks[1] & 0x80) != 0 {
                        let offset = ((i32::from(self.prg_banks[1]) & 0x7F) >> 1)
                            .rem_euclid(prg_banks16)
                            * 16384
                            + (slot - 1) * 8192;
                        return Some((offset as usize, false));
                    }
                    let base1 = i32::from(self.prg_banks[1] & 7 & 0xFE);
                    let p1 = self.wram_index[((base1 + (slot - 1)) & 7) as usize];
                    if p1 == 255 {
                        return None;
                    }
                    return Some((usize::from(p1) * 8192, true));
                }
                if slot == 3 {
                    if (self.prg_banks[2] & 0x80) != 0 {
                        let offset =
                            (i32::from(self.prg_banks[2]) & 0x7F).rem_euclid(prg_banks8) * 8192;
                        return Some((offset as usize, false));
                    }
                    let p2 = self.wram_index[(self.prg_banks[2] & 7) as usize];
                    if p2 == 255 {
                        return None;
                    }
                    return Some((usize::from(p2) * 8192, true));
                }
                let offset = (i32::from(self.prg_banks[3]) & 0x7F).rem_euclid(prg_banks8) * 8192;
                Some((offset as usize, false))
            }
            _ => {
                if slot == 4 {
                    let offset =
                        (i32::from(self.prg_banks[3]) & 0x7F).rem_euclid(prg_banks8) * 8192;
                    return Some((offset as usize, false));
                }
                if (self.prg_banks[(slot - 1) as usize] & 0x80) != 0 {
                    let offset = (i32::from(self.prg_banks[(slot - 1) as usize]) & 0x7F)
                        .rem_euclid(prg_banks8)
                        * 8192;
                    return Some((offset as usize, false));
                }
                let p3 = self.wram_index[(self.prg_banks[(slot - 1) as usize] & 7) as usize];
                if p3 == 255 {
                    return None;
                }
                Some((usize::from(p3) * 8192, true))
            }
        }
    }

    fn write_mapped(&mut self, cart: &CartData, addr: u16, value: u8) {
        let slot = ((addr - 0x6000) >> 13) as i32;
        let Some((offset, is_wram)) = self.map_slot(cart, slot) else {
            return;
        };
        if addr >= 0x8000 && !is_wram {
            return; // MMC5ROMWrProtect: ROM-mapped slots ignore writes
        }
        if (((self.wram_mask0 & 3) as u16) | ((u16::from(self.wram_mask1) & 3) << 2)) != 6 {
            return; // $5102/$5103 write protect
        }
        let index = (offset & 0xFFFF) | usize::from(addr & 0x1FFF);
        if index < self.wram.len() {
            self.wram[index] = value;
        }
    }

    fn chr_bank_count(&self, cart: &CartData, bank_size: usize) -> i32 {
        if let Some(s) = &self.selector {
            let bytes = if s.active.chr_ram {
                8192
            } else {
                (s.active.chr_mask + 1) * 1024
            };
            return bytes / bank_size as i32;
        }
        i32::max(1, cart.chr.len() as i32 / bank_size as i32)
    }

    fn map_chr_a(&self, cart: &CartData, addr: u16) -> i32 {
        let page = (addr >> 10) as i32;
        match self.vsize & 3 {
            0 => (i32::from(self.chr_banks_a[7]).rem_euclid(self.chr_bank_count(cart, 8192))) * 8
                + page,
            1 => {
                let bank = if page < 4 {
                    self.chr_banks_a[3]
                } else {
                    self.chr_banks_a[7]
                };
                i32::from(bank).rem_euclid(self.chr_bank_count(cart, 4096)) * 4 + (page & 3)
            }
            2 => {
                let bank = if page < 2 {
                    self.chr_banks_a[1]
                } else if page < 4 {
                    self.chr_banks_a[3]
                } else if page < 6 {
                    self.chr_banks_a[5]
                } else {
                    self.chr_banks_a[7]
                };
                i32::from(bank).rem_euclid(self.chr_bank_count(cart, 2048)) * 2 + (page & 1)
            }
            _ => i32::from(self.chr_banks_a[page as usize])
                .rem_euclid(self.chr_bank_count(cart, 1024)),
        }
    }

    fn map_chr_b(&self, cart: &CartData, addr: u16) -> i32 {
        let page = (addr >> 10) as i32;
        match self.vsize & 3 {
            0 => (i32::from(self.chr_banks_b[3]).rem_euclid(self.chr_bank_count(cart, 8192))) * 8
                + page,
            1 => i32::from(self.chr_banks_b[3]).rem_euclid(self.chr_bank_count(cart, 4096)) * 4
                + (page & 3),
            2 => {
                let bank = if (page & 2) != 0 {
                    self.chr_banks_b[3]
                } else {
                    self.chr_banks_b[1]
                };
                i32::from(bank).rem_euclid(self.chr_bank_count(cart, 2048)) * 2 + (page & 1)
            }
            _ => {
                i32::from(self.chr_banks_b[(page & 3) as usize])
                    .rem_euclid(self.chr_bank_count(cart, 1024))
            }
        }
    }

    fn map_chr(&self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> i32 {
        let sf = ctx.sprite_fetch;
        let bg_fetch = !sf
            && ctx.render_enabled
            && (ctx.scanline < 240 || ctx.is_pre_render_line)
            && ((1..=256).contains(&ctx.dot) || (321..=336).contains(&ctx.dot));

        // Extended-attribute mode supplies a 4 KiB background CHR bank per tile
        // from EXRAM bits 0-5, with $5130 providing the upper two bits.
        if (self.chr_mode & 3) == 1 && bg_fetch {
            let bank4k = ((i32::from(self.r5130) & 3) << 6) | (i32::from(self.ex_attr_latch) & 0x3F);
            return ((bank4k.rem_euclid(self.chr_bank_count(cart, 4096))) * 4096
                + i32::from(addr & 0x0FFF))
            .rem_euclid(cart.chr.len().max(1) as i32);
        }

        // MMC5 only splits the two register sets in 8x16-sprite mode: A supplies
        // sprites and B the background. In 8x8 mode set A supplies every
        // rendered pattern fetch; set B is unused.
        let use_a = sf || !ctx.sprite_16;
        let bank1k = if use_a {
            self.map_chr_a(cart, addr)
        } else {
            self.map_chr_b(cart, addr)
        };
        (bank1k.rem_euclid(self.chr_bank_count(cart, 1024)) * 1024) | i32::from(addr & 0x3FF)
    }

    fn read_nt(&mut self, addr: u16) -> u8 {
        let nt = ((addr >> 10) & 3) as u32;
        let mode = (self.nt_mirroring >> (nt << 1)) & 3;
        let ofs = usize::from(addr & 0x3FF);

        // Vertical split: NT and attribute fetches inside the split region read
        // from EXRAM at the split tile address.
        if self.split_in_region && (self.chr_mode & 3) <= 1 {
            if ofs < 0x3C0 {
                return self.ex_ram[(self.split_tile & 0x3FF) as usize];
            }
            let shift = (((self.split_tile >> 4) & 0x04) | (self.split_tile & 0x02)) as u32;
            let at_addr = (0x3C0
                | ((self.split_tile & 0x380) >> 4)
                | ((self.split_tile & 0x1F) >> 2)) as usize;
            let pal = (self.ex_ram[at_addr & 0x3FF] >> shift) & 0x03;
            return pal * 0x55;
        }

        // In extended-attribute mode, each tile's EXRAM byte is latched by the
        // nametable fetch.
        if (self.chr_mode & 3) == 1 {
            if ofs < 0x3C0 {
                self.ex_attr_latch = self.ex_ram[ofs];
            } else {
                let pal = (self.ex_attr_latch >> 6) & 3;
                return pal * 0x55;
            }
        }

        match mode {
            0 => self.nt_ram[ofs],
            1 => self.nt_ram[0x400 | ofs],
            2 => {
                if (self.chr_mode & 3) >= 2 {
                    0
                } else {
                    self.ex_ram[ofs]
                }
            }
            _ => {
                if ofs < 0x3C0 {
                    self.nt_fill
                } else {
                    let a = self.at_fill;
                    a | (a << 2) | (a << 4) | (a << 6)
                }
            }
        }
    }

    fn write_nt(&mut self, addr: u16, value: u8) {
        let nt = ((addr >> 10) & 3) as u32;
        let mode = (self.nt_mirroring >> (nt << 1)) & 3;
        let ofs = usize::from(addr & 0x3FF);
        match mode {
            0 => self.nt_ram[ofs] = value,
            1 => self.nt_ram[0x400 | ofs] = value,
            2 => {
                // writes ignored in EXRAM mode 3
                if (self.chr_mode & 3) != 3 {
                    self.ex_ram[ofs] = value;
                }
            }
            _ => {} // fill mode nametable is not writable
        }
    }

    fn reset_registers(&mut self, cart: &mut CartData, hard: bool) {
        // MMC5 detects /RESET. A game may have switched even the vector
        // page at $E000. Keep VRAM and ExRAM powered on a soft reset.
        let mut fresh = Self::new(cart);
        fresh.machine = self.machine;
        if hard {
            self.wram[self.nvram_len..].fill(0);
        }
        fresh.wram = std::mem::take(&mut self.wram);
        if !hard {
            fresh.chr_ram = std::mem::take(&mut self.chr_ram);
            fresh.ex_ram = std::mem::take(&mut self.ex_ram);
            fresh.nt_ram = std::mem::take(&mut self.nt_ram);
        }
        *self = fresh;
    }

    fn hb_scanline(&mut self, scanline: i32, rendering_enabled: bool) {
        let sl = scanline + 1;
        if !rendering_enabled || sl >= 241 {
            // vblank: counter and in-frame flag reset, pending IRQ cleared
            self.irqr &= !0x40;
            self.irqr &= !0x80;
            self.line_counter = 0;
            self.irq_asserted = false;
            return;
        }
        if (self.irqr & 0x40) == 0 {
            // first in-frame scanline
            self.irqr |= 0x40;
            self.irqr &= !0x80;
            self.line_counter = 0;
            self.irq_asserted = false;
        } else {
            self.line_counter = self.line_counter.wrapping_add(1);
            if self.line_counter == self.irq_scanline {
                self.irqr |= 0x80;
                if (self.irq_enable & 0x80) != 0 {
                    self.irq_asserted = true;
                }
            }
        }
    }
}

impl Mapper for Mapper005 {
    crate::mappers::private_ram!(chr_ram);

    fn power_on(&mut self, cart: &mut CartData) {
        self.reset_registers(cart, true);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reset_registers(cart, false);
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted || self.audio.irq_line()
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn extra_cpu_ram(&mut self) -> Option<(u16, &mut [u8])> {
        Some((0x5c00, &mut self.ex_ram))
    }

    fn banked_work_ram<'a>(&'a self, cart: &'a CartData) -> Option<&'a [u8]> {
        let bank = self.map_slot(cart, 0)
            .and_then(|(offset, _)| self.wram.get(offset..offset + 8192));
        Some(bank.unwrap_or_default())
    }

    fn wram_enabled(&self) -> bool {
        false // mapper owns $6000-$7FFF
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn set_machine_hint(&mut self, machine: Machine) {
        self.machine = machine;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let value = self.peek_cpu(cart, addr, ctx);
        self.audio.handle_pcm_read(addr, value);
        value
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.peek_cpu_exp(cart, addr, ctx);
        }
        let slot = ((addr - 0x6000) >> 13) as i32;
        let Some((offset, is_wram)) = self.map_slot(cart, slot) else {
            return ctx.open_bus;
        };
        if is_wram {
            let index = (offset & 0xFFFF) | usize::from(addr & 0x1FFF);
            self.wram.get(index).copied().unwrap_or(0)
        } else {
            let base = self
                .selector
                .as_ref()
                .map_or(0, |s| s.active.prg as usize * 8192);
            cart.prg
                .get(base + offset + usize::from(addr & 0x1FFF))
                .copied()
                .unwrap_or(0)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_mapped(cart, addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, val, ctx);
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x5010 {
            return self.audio.read_register(0x10);
        }
        let value = self.peek_cpu_exp(cart, addr, ctx);
        if addr == 0x5204 {
            self.irqr &= 0x40;
            self.irq_asserted = false;
        }
        value
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let (Some(s), 0x4800..=0x4806) = (&self.selector, addr) {
            return s.read(addr);
        }
        if addr >= 0x5C00 {
            return self.ex_ram[usize::from(addr & 0x3FF)];
        }
        match addr {
            0x5010 => self.audio.peek_register(0x10),
            0x5015 => self.audio.peek_register(0x15),
            0x5204 => self.irqr,
            0x5205 => (u16::from(self.mul0) * u16::from(self.mul1)) as u8,
            0x5206 => ((u16::from(self.mul0) * u16::from(self.mul1)) >> 8) as u8,
            _ => 0xFF,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if let (Some(s), 0x4800..=0x4806) = (&mut self.selector, addr) {
            if let Some(clear) = s.write(cart, addr, value) {
                if clear & 2 != 0 {
                    self.chr_ram.fill(0);
                }
                if clear & 4 != 0 {
                    self.wram.fill(0);
                }
                let selector = self.selector.take();
                self.reset_registers(cart, false);
                self.selector = selector;
                self.build_wram_index_table(cart);
            }
            return;
        }
        if addr >= 0x5C00 {
            if (self.chr_mode & 3) != 3 {
                self.ex_ram[usize::from(addr & 0x3FF)] = value;
            }
            return;
        }
        if (0x5000..=0x5015).contains(&addr) {
            // Keep PCM read mode but mask the end-of-intro IRQ. Explicit
            // IRQ enables through $80/$81 still reach the audio unit.
            let value = if addr == 0x5010 && value == 0xFF && cart.quirk == RomQuirk::Mmc5MaskPcmEndIrq {
                value & 0x7F
            } else {
                value
            };
            self.audio.write_register((addr & 0x1F) as usize, value);
            return;
        }
        match addr {
            0x5100 => self.psize = value,
            0x5101 => self.vsize = value,
            0x5102 => self.wram_mask0 = value,
            0x5103 => self.wram_mask1 = value,
            0x5104 => self.chr_mode = value,
            0x5105 => self.nt_mirroring = value,
            0x5106 => self.nt_fill = value,
            0x5107 => self.at_fill = value,
            0x5113 => self.wram_page = value,
            0x5114..=0x5117 => self.prg_banks[(addr & 3) as usize] = value,
            0x5120..=0x5127 => {
                self.ab_mode = 0;
                self.chr_banks_a[(addr & 7) as usize] =
                    u16::from(value) | ((u16::from(self.r5130) & 0x3) << 8);
            }
            0x5128..=0x512B => {
                self.ab_mode = 1;
                self.chr_banks_b[(addr & 3) as usize] =
                    u16::from(value) | ((u16::from(self.r5130) & 0x3) << 8);
            }
            0x5130 => self.r5130 = value,
            0x5200 => self.split_control = value,
            0x5201 => self.split_scroll = value,
            0x5202 => self.split_bank = value,
            0x5203 => {
                self.irq_asserted = false;
                self.irq_scanline = value;
            }
            0x5204 => {
                self.irq_asserted = false;
                self.irq_enable = value & 0x80;
            }
            0x5205 => self.mul0 = value,
            0x5206 => self.mul1 = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if cart.chr.is_empty() {
            return 0xFF;
        }
        // Vertical split pattern fetches: $5202 selects the 4KB bank and the
        // split vertical scroll replaces the tile's fine-Y row.
        let index = if self.split_in_region && (self.chr_mode & 3) <= 1 && addr < 0x1000 {
            (i32::from(self.split_bank) << 12)
                + (((i32::from(addr) & !0x07) | (i32::from(self.split_scroll_row) & 0x07)) & 0xFFF)
        } else {
            self.map_chr(cart, addr, ctx)
        };
        if let Some(s) = &self.selector {
            if s.active.chr_ram {
                return self.chr_ram[index as usize & 0x1FFF];
            }
            let page = s.active.chr | ((index >> 10) & s.active.chr_mask);
            return cart.read_chr_bank(page, 1024, index as usize);
        }
        cart.chr[index.rem_euclid(cart.chr.len() as i32) as usize]
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &PpuBusCtx) {
        if let Some(s) = &self.selector {
            if s.active.chr_ram {
                let index = self.map_chr(cart, addr & 0x1FFF, ctx) as usize;
                self.chr_ram[index & 0x1FFF] = value;
            }
            return;
        }
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let addr = addr & 0x1FFF;
        let index = self.map_chr(cart, addr, ctx).rem_euclid(cart.chr.len() as i32);
        cart.chr[index as usize] = value;
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_nt_inner(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let nt = ((addr >> 10) & 3) as u32;
        let mode = (self.nt_mirroring >> (nt << 1)) & 3;
        let ofs = usize::from(addr & 0x3FF);
        match mode {
            0 => self.nt_ram[ofs],
            1 => self.nt_ram[0x400 | ofs],
            2 => {
                if (self.chr_mode & 3) >= 2 {
                    0
                } else {
                    self.ex_ram[ofs]
                }
            }
            _ => {
                if ofs < 0x3C0 {
                    self.nt_fill
                } else {
                    let a = self.at_fill;
                    a | (a << 2) | (a << 4) | (a << 6)
                }
            }
        }
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        self.write_nt_inner(addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        // Split-screen tile/scanline bookkeeping:
        // count nametable fetches per scanline; the repeated dummy NT reads at
        // dots 337-340 mark the end of the line and reset the count.
        let is_nt_addr = (0x2000..=0x2FFF).contains(&addr_bus);
        if is_nt_addr {
            if self.last_ppu_addr == addr_bus {
                self.nt_read_counter += 1;
                if self.nt_read_counter >= 2 {
                    self.split_tile_number = 0;
                }
            } else {
                self.nt_read_counter = 0;
                if (addr_bus & 0x3FF) < 0x3C0 {
                    self.split_tile_number += 1;
                }
            }
        }
        self.last_ppu_addr = addr_bus;

        if (self.chr_mode & 3) <= 1
            && (self.split_control & 0x80) != 0
            && ctx.render_enabled
            && (ctx.scanline < 240 || ctx.is_pre_render_line)
        {
            let split_tile_number = self.split_tile_number + 1;
            let row = if split_tile_number >= 49 {
                self.v_scanline + 1
            } else {
                self.v_scanline
            };
            self.split_scroll_row =
                ((row + i32::from(self.split_scroll)).rem_euclid(240)) as u8;
            let column = (split_tile_number + 2) % 50;
            if column == 0 {
                self.split_in_region = (self.split_control & 0x40) == 0;
            }
            if column == i32::from(self.split_control & 0x1F) && split_tile_number < 50 {
                self.split_in_region = !self.split_in_region;
            } else if column > 32 {
                self.split_in_region = false;
            }
            self.split_tile = ((i32::from(self.split_scroll_row) & 0xF8) << 2) | column;
        }

        if ctx.dot != 1 {
            return;
        }
        self.v_scanline = ctx.scanline;
        self.hb_scanline(ctx.scanline, ctx.render_enabled);
    }

    fn audio_clock(&mut self, _machine: Machine) {
        let machine = self.machine;
        self.audio.clock(machine);
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.audio.output()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Mmc5
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.nvram_len == 0 {
            Vec::new()
        } else {
            vec![self.wram[..self.nvram_len].to_vec()]
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(block) = blocks.first() {
            let len = block.len().min(self.nvram_len);
            self.wram[..len].copy_from_slice(&block[..len]);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg_banks);
        for bank in self.chr_banks_a {
            w.write_u16(bank);
        }
        for bank in self.chr_banks_b {
            w.write_u16(bank);
        }
        w.write_u8(self.wram_page);
        w.write_u8(self.wram_mask0);
        w.write_u8(self.wram_mask1);
        w.write_u8(self.ab_mode);
        w.write_u8(self.r5130);
        w.write_u8(self.psize);
        w.write_u8(self.vsize);
        w.write_u8(self.chr_mode);
        w.write_u8(self.nt_mirroring);
        w.write_u8(self.nt_fill);
        w.write_u8(self.at_fill);
        w.write_u8(self.irq_scanline);
        w.write_u8(self.irq_enable);
        w.write_u8(self.irqr);
        w.write_u8(self.line_counter);
        w.write_bool(self.irq_asserted);
        // The old dot prescaler used at most 340 of this 32-bit field.
        // Its high byte was always zero, the power-on ExRAM latch value.
        w.write_u32(u32::from(self.ex_attr_latch) << 24);
        w.write_i32(self.v_scanline);
        w.write_u8(self.split_control);
        w.write_u8(self.split_scroll);
        w.write_u8(self.split_bank);
        w.write_bool(self.split_in_region);
        w.write_i32(self.split_tile_number);
        w.write_i32(self.split_tile);
        w.write_u8(self.split_scroll_row);
        w.write_u16(self.last_ppu_addr);
        w.write_i32(self.nt_read_counter);
        w.write_u8(self.mul0);
        w.write_u8(self.mul1);
        self.audio.save_state(w);
        w.write_bytes(&self.wram);
        w.write_bytes(&self.ex_ram);
        w.write_bytes(&self.nt_ram);
        if let Some(s) = &self.selector {
            s.save(w);
            w.write_bytes(&self.chr_ram);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prg_banks)?;
        for bank in &mut self.chr_banks_a {
            *bank = r.read_u16()?;
        }
        for bank in &mut self.chr_banks_b {
            *bank = r.read_u16()?;
        }
        self.wram_page = r.read_u8()?;
        self.wram_mask0 = r.read_u8()?;
        self.wram_mask1 = r.read_u8()?;
        self.ab_mode = r.read_u8()?;
        self.r5130 = r.read_u8()?;
        self.psize = r.read_u8()?;
        self.vsize = r.read_u8()?;
        self.chr_mode = r.read_u8()?;
        self.nt_mirroring = r.read_u8()?;
        self.nt_fill = r.read_u8()?;
        self.at_fill = r.read_u8()?;
        self.irq_scanline = r.read_u8()?;
        self.irq_enable = r.read_u8()?;
        self.irqr = r.read_u8()?;
        self.line_counter = r.read_u8()?;
        self.irq_asserted = r.read_bool()?;
        self.ex_attr_latch = (r.read_u32()? >> 24) as u8;
        self.v_scanline = r.read_i32()?;
        self.split_control = r.read_u8()?;
        self.split_scroll = r.read_u8()?;
        self.split_bank = r.read_u8()?;
        self.split_in_region = r.read_bool()?;
        self.split_tile_number = r.read_i32()?;
        self.split_tile = r.read_i32()?;
        self.split_scroll_row = r.read_u8()?;
        self.last_ppu_addr = r.read_u16()?;
        self.nt_read_counter = r.read_i32()?;
        self.mul0 = r.read_u8()?;
        self.mul1 = r.read_u8()?;
        self.audio.load_state(r)?;
        r.read_into(&mut self.wram)?;
        r.read_into(&mut self.ex_ram)?;
        r.read_into(&mut self.nt_ram)?;
        if let Some(s) = &mut self.selector {
            s.load(cart, r)?;
            r.read_into(&mut self.chr_ram)?;
            self.build_wram_index_table(cart);
        }
        Ok(())
    }
}

impl Mapper005 {
    fn read_nt_inner(&mut self, addr: u16) -> u8 {
        self.read_nt(addr)
    }

    fn write_nt_inner(&mut self, addr: u16, value: u8) {
        self.write_nt(addr, value);
    }
}

// MMC5 handles nametables
// itself, so the cartridge keeps FourScreen so the bus routes NT accesses.
impl Mapper005 {
    /// Mirroring the cartridge should report (nametables are board-handled).
    pub fn cartridge_mirroring() -> Mirroring {
        Mirroring::FourScreen
    }
}
