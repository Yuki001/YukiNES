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

// Two 32 KiB sockets, or a single chip with A16 connected.
const SOCKET_RAM: usize = 64 * 1024;
const WIDE_RAM: usize = 128 * 1024;
const IN_FRAME: u8 = 0x40;
const PENDING: u8 = 0x80;
const STATE_TAG: &[u8] = b"M5R1";

/// MMC5A timer and the CL3/SL3 pins. No external peripheral drives the inputs.
#[derive(Default)]
struct Mmc5a {
    timer: u16,
    running: bool,
    pending: bool,
    control: u8,
    output: u8,
    strobe: u8,
}

impl Mmc5a {
    fn reset(&mut self) {
        *self = Self {
            control: 0xc0,
            ..Self::default()
        };
    }

    fn pins(&self) -> u8 {
        let strobes = (self.control & 3) << 6;
        (self.output & !self.control | strobes) & !self.strobe
    }

    fn tick(&mut self) {
        self.strobe = 0;
        if self.running {
            self.timer = self.timer.saturating_sub(1);
            if self.timer == 0 {
                self.running = false;
                self.pending = true;
            }
        }
    }
}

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
    /// PPUCTRL bit 5 as seen by the board. Older states only have the PPU copy.
    large_sprites: Option<bool>,
    ab_mode: u8, // last-written CHR set (0 = A, 1 = B)
    r5130: u8,
    psize: u8,
    vsize: u8,
    exram_mode: u8,     // $5104
    mask_enabled: bool, // PPUMASK as seen by the board
    ex_attr_addr: u16,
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
    split_tile: u16,
    split_origin: u8,

    last_ppu_addr: u16,
    nt_read_counter: u8,
    ppu_idle: u8,
    irqr: u8,
    line_counter: u8,
    mmc5a: Mmc5a,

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
        let capacity =
            if !multicart && cart.nes2 && cart.prg_ram_size.max(cart.prg_ram_save_size) >= WIDE_RAM
            {
                WIDE_RAM
            } else {
                SOCKET_RAM
            };
        let mut board = Mapper005 {
            selector: multicart.then(|| Selector::new(false)),
            chr_ram: if multicart { vec![0; 8192] } else { Vec::new() },
            wram: vec![0u8; capacity],
            nvram_len: cart.saved_work_ram_len(capacity),
            wram_index: [0; 8],
            ex_ram: vec![0u8; 0x400],
            nt_ram: vec![0u8; 0x800],
            prg_banks: [0xFF; 4],
            chr_banks_a: [0xFFFF; 8],
            chr_banks_b: [0xFFFF; 4],
            wram_page: 0,
            wram_mask0: 1,
            wram_mask1: 2,
            large_sprites: Some(false),
            ab_mode: 0,
            r5130: 0,
            psize: 3,
            vsize: 3,
            exram_mode: 3,
            mask_enabled: false,
            ex_attr_addr: 0,
            nt_mirroring: 0xFF,
            nt_fill: 0xFF,
            at_fill: 3,
            ex_attr_latch: 0,
            irq_scanline: 0,
            irq_enable: 0,
            split_control: 0,
            split_scroll: 0,
            split_bank: 0,
            split_in_region: false,
            split_tile: 0,
            split_origin: 0,
            last_ppu_addr: 0,
            nt_read_counter: 0,
            ppu_idle: 0,
            irqr: 0,
            line_counter: 0,
            mmc5a: Mmc5a {
                control: 0xc0,
                ..Mmc5a::default()
            },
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

    fn ram_slot(&self, bank: u8) -> Option<(usize, bool)> {
        let page = if self.wram.len() == WIDE_RAM {
            bank & 15
        } else {
            self.wram_index[usize::from(bank & 7)]
        };
        (page != 255).then_some((usize::from(page) * 8192, true))
    }

    /// Slot 0 is $6000. Slots 1..=4 select 8 KiB pages at $8000..=$FFFF.
    fn map_slot(&self, cart: &CartData, slot: i32) -> Option<(usize, bool)> {
        if slot == 0 {
            return self.ram_slot(self.wram_page);
        }
        // A wider window takes its register from its last 8 KiB page.
        // $5117 always selects ROM, regardless of bit 7.
        let page = (slot - 1) as u8;
        let mask = match self.psize & 3 {
            0 => 3,
            1 => 1,
            2 if page < 2 => 1,
            _ => 0,
        };
        let reg = page | mask;
        let value = self.prg_banks[usize::from(reg)];
        let bank = (value & !mask) | (page & mask);
        if reg != 3 && value & 0x80 == 0 {
            return self.ram_slot(bank);
        }
        if cart.prg.is_empty() {
            return None;
        }
        let count = self
            .selector
            .as_ref()
            .map_or(cart.prg_bank_count(8192) as i32, |s| s.active.prg_mask + 1);
        Some((
            i32::from(bank & 0x7f).rem_euclid(count) as usize * 8192,
            false,
        ))
    }

    fn write_mapped(&mut self, cart: &CartData, addr: u16, value: u8) {
        let slot = ((addr - 0x6000) >> 13) as i32;
        let Some((offset, is_wram)) = self.map_slot(cart, slot) else {
            return;
        };
        if !is_wram {
            return; // MMC5ROMWrProtect: ROM-mapped slots ignore writes
        }
        if (((self.wram_mask0 & 3) as u16) | ((u16::from(self.wram_mask1) & 3) << 2)) != 6 {
            return; // $5102/$5103 write protect
        }
        let index = offset | usize::from(addr & 0x1FFF);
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
            0 => {
                (i32::from(self.chr_banks_a[7]).rem_euclid(self.chr_bank_count(cart, 8192))) * 8
                    + page
            }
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
            0 => {
                (i32::from(self.chr_banks_b[3]).rem_euclid(self.chr_bank_count(cart, 8192))) * 8
                    + page
            }
            1 => {
                i32::from(self.chr_banks_b[3]).rem_euclid(self.chr_bank_count(cart, 4096)) * 4
                    + (page & 3)
            }
            2 => {
                let bank = if (page & 2) != 0 {
                    self.chr_banks_b[3]
                } else {
                    self.chr_banks_b[1]
                };
                i32::from(bank).rem_euclid(self.chr_bank_count(cart, 2048)) * 2 + (page & 1)
            }
            _ => i32::from(self.chr_banks_b[(page & 3) as usize])
                .rem_euclid(self.chr_bank_count(cart, 1024)),
        }
    }

    fn map_chr(&self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> i32 {
        // Split and extended attributes substitute both pattern tables for
        // background fetches only. CL boards leave fine Y connected to the PPU.
        if ctx.bg_fetch && self.mask_enabled && !ctx.sprite_fetch {
            let bank = if self.split_in_region {
                Some(self.split_bank)
            } else if self.exram_mode == 1 {
                Some(((self.r5130 & 3) << 6) | (self.ex_attr_latch & 0x3f))
            } else {
                None
            };
            if let Some(bank) = bank {
                return i32::from(bank).rem_euclid(self.chr_bank_count(cart, 4096)) * 4096
                    + i32::from(addr & 0x0fff);
            }
        }
        // In 8x16 mode sprites use A and backgrounds use B. Outside rendering
        // $2007 accesses follow the last CHR register set written.
        let large_sprites = self.large_sprites.unwrap_or(ctx.sprite_16);
        let use_a = !large_sprites
            || ctx.sprite_fetch
            || if ctx.bg_fetch {
                !self.mask_enabled
            } else {
                self.ab_mode == 0
            };
        let bank1k = if use_a {
            self.map_chr_a(cart, addr)
        } else {
            self.map_chr_b(cart, addr)
        };
        (bank1k.rem_euclid(self.chr_bank_count(cart, 1024)) * 1024) | i32::from(addr & 0x3FF)
    }

    // A tile's first read selects the source for its attribute and both
    // bitplanes. The first two columns are prefetched on the preceding line.
    fn begin_tile(&mut self, addr: u16, ctx: &PpuBusCtx) {
        self.ex_attr_addr = addr & 0x3ff;
        self.split_in_region = false;
        if ctx.is_pre_render_line || (ctx.scanline == 0 && self.irqr & IN_FRAME == 0) {
            self.split_origin = self.split_scroll;
        }
        if self.split_control & 0x80 == 0 || self.exram_mode >= 2 {
            return;
        }
        let (column, y) = match ctx.dot {
            1..=256 => (2 + (ctx.dot - 1) / 8, ctx.scanline),
            321..=336 => (
                (ctx.dot - 321) / 8,
                if ctx.is_pre_render_line {
                    0
                } else {
                    ctx.scanline + 1
                },
            ),
            _ => return,
        };
        let right = self.split_control & 0x40 != 0;
        if (column >= i32::from(self.split_control & 31)) == right {
            self.split_in_region = true;
            // A start in rows 30/31 exposes attribute bytes as tiles until
            // the first 8-bit wrap. Normal scrolling skips these two rows.
            let wrap = if self.split_origin >= 240 { 256 } else { 240 };
            let row = (y + i32::from(self.split_origin)).rem_euclid(wrap);
            self.split_tile = ((row as u16 & 0xf8) << 2) | (column as u16 & 31);
        }
    }

    fn split_attribute(&self) -> u8 {
        let tile = usize::from(self.split_tile);
        let shift = ((tile >> 4) & 4) | (tile & 2);
        let addr = 0x3c0 | ((tile & 0x380) >> 4) | ((tile & 31) >> 2);
        ((self.ex_ram[addr] >> shift) & 3) * 0x55
    }

    fn nt_source(&self, addr: u16) -> u8 {
        (self.nt_mirroring >> ((addr >> 9) & 6)) & 3
    }

    fn nametable_byte(&self, addr: u16) -> u8 {
        let ofs = usize::from(addr & 0x3ff);
        match self.nt_source(addr) {
            0 => self.nt_ram[ofs],
            1 => self.nt_ram[0x400 | ofs],
            2 if self.exram_mode <= 1 => self.ex_ram[ofs],
            2 => 0,
            _ if ofs < 0x3c0 => self.nt_fill,
            _ => self.at_fill * 0x55,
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

    fn clear_frame(&mut self) {
        self.irqr = 0;
        self.line_counter = 0;
        self.nt_read_counter = 0;
    }

    fn detect_scanline(&mut self) {
        if self.irqr & IN_FRAME == 0 {
            self.irqr = IN_FRAME;
            self.line_counter = 0;
        } else if self.line_counter >= 239 {
            self.clear_frame();
        } else {
            self.line_counter += 1;
            if self.line_counter == self.irq_scanline {
                self.irqr |= PENDING;
            }
        }
    }

    // Three identical $2xxx reads arm the detector. The *next* read (normally
    // the attribute fetch at dot 4) clocks it, even if it is a pattern read.
    fn ppu_bus_read(&mut self, addr: u16) {
        self.ppu_idle = 4; // current CPU cycle plus three cycles without /RD
        if self.nt_read_counter == 3 {
            self.detect_scanline();
            self.nt_read_counter = 0;
        }
        if (0x2000..0x3000).contains(&addr) {
            self.nt_read_counter = if addr == self.last_ppu_addr {
                self.nt_read_counter + 1
            } else {
                1
            };
        } else {
            self.nt_read_counter = 0;
        }
        self.last_ppu_addr = addr;
    }
}

impl Mapper for Mapper005 {
    crate::mappers::private_ram!(chr_ram);

    fn power_on(&mut self, cart: &mut CartData) {
        self.reset_registers(cart, true);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if self.selector.is_some() {
            self.reset_registers(cart, false);
            return;
        }
        // M2 reset detection affects only selected registers. In particular
        // $5117 must restore the vector page without replacing $5113..$5116.
        self.psize = 3;
        self.prg_banks[3] = 0xff;
        self.wram_mask0 = 1;
        self.wram_mask1 = 2;
        self.exram_mode = 3;
        self.r5130 = 0;
        self.split_control = 0;
        self.split_scroll = 0;
        self.split_origin = 0;
        self.split_in_region = false;
        self.irq_enable = 0;
        self.mmc5a.reset();
        self.audio = Mmc5Audio::new();
    }

    fn irq_line(&self) -> bool {
        self.irqr & self.irq_enable & PENDING != 0 || self.mmc5a.pending || self.audio.irq_line()
    }

    fn observes_ppu_bus(&self) -> bool {
        false // use /RD events, not the address held on every PPU dot
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.mmc5a.tick();
        if self.ppu_idle != 0 {
            self.ppu_idle -= 1;
            if self.ppu_idle == 0 {
                self.irqr &= !IN_FRAME; // leaving a frame is not an acknowledgement
                self.nt_read_counter = 0;
                self.split_in_region = false;
            }
        }
    }

    fn handles_apu_regs(&self) -> bool {
        true
    }

    fn cpu_write_apu_reg(&mut self, _cart: &mut CartData, addr: u16, val: u8) -> Option<u8> {
        if addr == 0x4014 {
            self.clear_frame();
        }
        Some(val)
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn extra_cpu_ram(&mut self) -> Option<(u16, &mut [u8])> {
        Some((0x5c00, &mut self.ex_ram))
    }

    fn banked_work_ram<'a>(&'a self, cart: &'a CartData) -> Option<&'a [u8]> {
        let bank = self
            .map_slot(cart, 0)
            .and_then(|(offset, _)| self.wram.get(offset..offset + 8192));
        Some(bank.unwrap_or_default())
    }

    fn wram_enabled(&self) -> bool {
        false // mapper owns $6000-$7FFF
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn observes_ppu_writes(&self) -> bool {
        true
    }

    fn on_ppustatus_vblank_read(&mut self) {
        self.line_counter = 0;
        self.nt_read_counter = 0;
    }

    fn on_ppu_reg_write(&mut self, addr: u16, value: u8) {
        // PPUCTRL mirrors such as $2008 change only the PPU's sprite size.
        if addr == 0x2000 {
            self.large_sprites = Some(value & 0x20 != 0);
        } else if addr == 0x2001 {
            let enabled = value & 0x18 != 0;
            if !self.mask_enabled && enabled {
                self.clear_frame();
            }
            self.mask_enabled = enabled;
            if !enabled {
                self.split_in_region = false;
            }
        }
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn set_machine_hint(&mut self, machine: Machine) {
        self.machine = machine;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if matches!(addr, 0xfffa | 0xfffb) {
            self.clear_frame();
        }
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
            let index = offset | usize::from(addr & 0x1FFF);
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
        match addr {
            0x5204 => self.irqr &= !PENDING,
            0x5209 => self.mmc5a.pending = false,
            0x5800..=0x5bff if self.mmc5a.control & 1 != 0 => self.mmc5a.strobe = 0x40,
            _ => {}
        }
        value
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let (Some(s), 0x4800..=0x4806) = (&self.selector, addr) {
            return s.read(addr);
        }
        if addr >= 0x5C00 && self.exram_mode >= 2 {
            return self.ex_ram[usize::from(addr & 0x3FF)];
        }
        match addr {
            0x5010 => self.audio.peek_register(0x10),
            0x5015 => self.audio.peek_register(0x15),
            0x5204 => self.irqr,
            0x5205 => (u16::from(self.mul0) * u16::from(self.mul1)) as u8,
            0x5206 => ((u16::from(self.mul0) * u16::from(self.mul1)) >> 8) as u8,
            0x5208 => self.mmc5a.pins(),
            0x5209 => u8::from(self.mmc5a.pending) << 7,
            _ => ctx.open_bus,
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
            let offset = usize::from(addr & 0x3ff);
            // In PPU modes an out-of-frame CPU write can corrupt the byte.
            // Model that contention deterministically as a zero write.
            match self.exram_mode {
                3 => {}
                0 | 1 if self.irqr & IN_FRAME == 0 => self.ex_ram[offset] = 0,
                _ => self.ex_ram[offset] = value,
            }
            return;
        }
        if (0x5000..=0x5015).contains(&addr) {
            // Keep PCM read mode but mask the end-of-intro IRQ. Explicit
            // IRQ enables through $80/$81 still reach the audio unit.
            let value =
                if addr == 0x5010 && value == 0xFF && cart.quirk == RomQuirk::Mmc5MaskPcmEndIrq {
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
            0x5104 => {
                self.exram_mode = value & 3;
                if self.exram_mode >= 2 {
                    self.split_in_region = false;
                }
            }
            0x5105 => self.nt_mirroring = value,
            0x5106 => self.nt_fill = value,
            0x5107 => self.at_fill = value & 3,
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
            0x5200 => {
                self.split_control = value;
                if value & 0x80 == 0 {
                    self.split_in_region = false;
                }
            }
            0x5201 => self.split_scroll = value,
            0x5202 => self.split_bank = value,
            0x5203 => self.irq_scanline = value,
            0x5204 => self.irq_enable = value & PENDING,
            0x5205 => self.mul0 = value,
            0x5206 => self.mul1 = value,
            0x5207 => self.mmc5a.control = value & 0xc3,
            0x5208 => self.mmc5a.output = value & 0xc0,
            0x5209 => {
                self.mmc5a.timer = (self.mmc5a.timer & 0xff00) | u16::from(value);
                self.mmc5a.running = self.mmc5a.timer != 0;
            }
            0x520a => {
                self.mmc5a.timer = (self.mmc5a.timer & 0xff) | (u16::from(value) << 8);
                self.mmc5a.running &= self.mmc5a.timer != 0;
            }
            0x5800..=0x5bff if self.mmc5a.control & 2 != 0 => self.mmc5a.strobe = 0x80,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1fff;
        if !ctx.display_only {
            self.ppu_bus_read(addr);
        }
        if cart.chr.is_empty() {
            return 0xff;
        }
        let index = self.map_chr(cart, addr, ctx);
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
        let index = self
            .map_chr(cart, addr, ctx)
            .rem_euclid(cart.chr.len() as i32);
        cart.chr[index as usize] = value;
    }

    fn nametable_mask(&self) -> u16 {
        0x3fff // $3xxx aliases the same data, but cannot arm the line detector
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if ctx.display_only {
            return self.nametable_byte(addr);
        }
        self.ppu_bus_read(addr | 0x2000);
        if ctx.bg_fetch && self.mask_enabled {
            if ctx.dot & 7 == 2 {
                self.begin_tile(addr, ctx);
                if self.split_in_region {
                    return self.ex_ram[usize::from(self.split_tile)];
                }
            } else if ctx.dot & 7 == 4 {
                if self.split_in_region {
                    return self.split_attribute();
                }
                if self.exram_mode == 1 {
                    // The NT fetch selects the address. Sample the byte here,
                    // then keep its CHR bank for both pattern reads.
                    self.ex_attr_latch = self.ex_ram[usize::from(self.ex_attr_addr)];
                    return (self.ex_attr_latch >> 6) * 0x55;
                }
            }
        }
        self.nametable_byte(addr)
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nametable_byte(addr)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let ofs = usize::from(addr & 0x3ff);
        match self.nt_source(addr) {
            0 => self.nt_ram[ofs] = value,
            1 => self.nt_ram[0x400 | ofs] = value,
            2 if self.exram_mode <= 1 => self.ex_ram[ofs] = value,
            _ => {}
        }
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
        w.write_u8(self.exram_mode);
        w.write_u8(self.nt_mirroring);
        w.write_u8(self.nt_fill);
        w.write_u8(self.at_fill);
        w.write_u8(self.irq_scanline);
        w.write_u8(self.irq_enable);
        w.write_u8(self.irqr);
        w.write_u8(self.line_counter);
        // Reuse the previous IRQ line, dot counters and split bookkeeping.
        // The tag occupies the former i32 scanline and cannot be a valid line.
        w.write_bool(self.mmc5a.running);
        w.write_u8(self.ppu_idle);
        w.write_bool(self.mask_enabled);
        w.write_u8(match self.large_sprites {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        });
        w.write_u8(self.ex_attr_latch);
        w.write_bytes(STATE_TAG);
        w.write_u8(self.split_control);
        w.write_u8(self.split_scroll);
        w.write_u8(self.split_bank);
        w.write_bool(self.split_in_region);
        w.write_u16(self.mmc5a.timer);
        w.write_bool(self.mmc5a.pending);
        w.write_u16(self.split_tile);
        w.write_u16(self.ex_attr_addr);
        w.write_u8(self.split_origin);
        w.write_u16(self.last_ppu_addr);
        w.write_u8(self.nt_read_counter);
        w.write_u8(self.mmc5a.control);
        w.write_u8(self.mmc5a.output);
        w.write_u8(self.mmc5a.strobe);
        w.write_u8(0);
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
        self.exram_mode = r.read_u8()? & 3;
        self.nt_mirroring = r.read_u8()?;
        self.nt_fill = r.read_u8()?;
        self.at_fill = r.read_u8()? & 3;
        self.irq_scanline = r.read_u8()?;
        self.irq_enable = r.read_u8()?;
        self.irqr = r.read_u8()?;
        self.line_counter = r.read_u8()?;
        self.mmc5a.running = r.read_bool()?;
        self.ppu_idle = r.read_u8()?;
        self.mask_enabled = r.read_bool()?;
        self.large_sprites = match r.read_u8()? {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        };
        self.ex_attr_latch = r.read_u8()?;
        let tagged = r.consume_prefix(STATE_TAG);
        if !tagged {
            r.skip(4)?;
        }
        self.split_control = r.read_u8()?;
        self.split_scroll = r.read_u8()?;
        self.split_bank = r.read_u8()?;
        self.split_in_region = r.read_bool()?;
        if tagged {
            self.mmc5a.timer = r.read_u16()?;
            self.mmc5a.pending = r.read_bool()?;
            self.split_tile = r.read_u16()? & 0x3ff;
            self.ex_attr_addr = r.read_u16()? & 0x3ff;
            self.split_origin = r.read_u8()?;
            self.last_ppu_addr = r.read_u16()?;
            self.nt_read_counter = r.read_u8()?.min(3);
            self.mmc5a.control = r.read_u8()? & 0xc3;
            self.mmc5a.output = r.read_u8()? & 0xc0;
            self.mmc5a.strobe = r.read_u8()? & 0xc0;
            r.skip(1)?;
        } else {
            // Old states used the PPU's mask and did not track actual /RD edges.
            self.mmc5a.reset();
            self.mask_enabled = true;
            self.ppu_idle = 4;
            self.split_origin = self.split_scroll;
            self.ex_attr_addr = 0;
            self.last_ppu_addr = 0;
            self.nt_read_counter = 0;
            r.skip(4)?;
            self.split_tile = (r.read_i32()? & 0x3ff) as u16;
            r.skip(7)?;
        }
        self.mul0 = r.read_u8()?;
        self.mul1 = r.read_u8()?;
        self.audio.load_state(r)?;
        if tagged {
            r.read_into(&mut self.wram)?;
        } else {
            r.read_into(&mut self.wram[..SOCKET_RAM])?;
            self.wram[SOCKET_RAM..].fill(0);
        }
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

// MMC5 handles nametables
// itself, so the cartridge keeps FourScreen so the bus routes NT accesses.
impl Mapper005 {
    /// Mirroring the cartridge should report (nametables are board-handled).
    pub fn cartridge_mirroring() -> Mirroring {
        Mirroring::FourScreen
    }
}
