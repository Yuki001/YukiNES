//! Yuxing educational computers. In computer mode the firmware can copy
//! programs into DRAM, then run them through a RAM-backed AX5202P.
use crate::error::EmuResult;
use crate::mappers::common::floppy::{DriveUnit, FloppyDrive};
use crate::mappers::common::mmc3::Mmc3Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper169 {
    mmc3: Mmc3Core,
    drive: FloppyDrive,
    rom: u8,     // $4800
    control: u8, // $5500
    video: u8,   // $5501
    ram_bank: u8,
    a12_filter: u8,
    nt_high: bool,
    bitmap_lines: u16,
    split_page: Option<u8>,
}

impl Mapper169 {
    pub fn new(cart: &CartData) -> Self {
        let mut mmc3 = Mmc3Core::new(cart);
        mmc3.a000b = 0;
        Self {
            mmc3,
            drive: FloppyDrive::new(DriveUnit::A),
            rom: 0,
            control: 0,
            video: 0,
            ram_bank: 0,
            a12_filter: 0,
            nt_high: false,
            bitmap_lines: 0,
            split_page: None,
        }
    }

    fn game(&self) -> bool {
        self.video & 0x80 != 0
    }

    fn sync_mirror(&self, cart: &mut CartData) {
        let horizontal = if self.game() {
            self.mmc3.a000b & 1 != 0
        } else {
            self.control & 8 != 0
        };
        cart.mirroring = if horizontal {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    fn ram_index(&self, cart: &CartData, addr: u16) -> usize {
        // $6000 stays writable in both modes. Page zero is the same
        // physical RAM as game bank $3C.
        let offset = if addr < 0x8000 {
            let bank = match self.control & 3 {
                0 => 0x3c,
                n => n,
            };
            usize::from(bank) * 8192 + usize::from(addr & 0x1fff)
        } else if self.game() {
            let bank = self.mmc3.prg_bank(addr, 64) & 63;
            bank as usize * 8192 + usize::from(addr & 0x1fff)
        } else if self.control & 0x40 != 0 {
            usize::from(self.ram_bank >> 1) * 32768 + usize::from(addr & 0x7fff)
        } else {
            let bank = if addr < 0xc000 { self.ram_bank } else { 0xff };
            usize::from(bank) * 16384 + usize::from(addr & 0x3fff)
        };
        offset % cart.wram.len()
    }

    fn bitmap(&self) -> bool {
        !self.game() && self.rom & 0x80 != 0 && self.control & 0x80 == 0
    }

    fn latch_nt(&mut self, addr: u16, read: bool) {
        if self.game() || self.rom & 0x80 == 0 {
            return;
        }
        if self.bitmap() {
            // On the rising edge of A13 the name byte's A9 and A0
            // replace pattern A12 and A3. Attribute reads keep the latch.
            if !self.nt_high {
                self.bitmap_lines = (addr & 0x201) << 3;
            }
            self.nt_high = true;
        } else if !read {
            self.split_page = None;
        } else if addr & 0xff == 0 {
            self.split_page = Some((addr >> 8) as u8 & 3);
        }
    }

    fn chr_bank(&self, addr: u16) -> i32 {
        if self.game() {
            return self.mmc3.chr_bank(addr);
        }
        let v = self.video;
        // The two pairs of page bits are crossed. In split mode the
        // upper pattern table follows the nametable's 256-byte band.
        let mut bank = (v & 0x10) | ((v & 3) << 2) | ((v >> 2) & 3);
        if let Some(page) = self.split_page {
            bank &= 15;
            if addr & 0x1000 != 0 {
                bank = (bank & 12) | page;
            }
        }
        i32::from(bank) * 8 + i32::from((addr >> 10) & 7)
    }
}

impl Mapper for Mapper169 {
    fn power_on(&mut self, cart: &mut CartData) {
        let drive = std::mem::take(&mut self.drive);
        *self = Self::new(cart);
        self.drive = drive;
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        // The reset button leaves the bank latches and RAM powered.
        self.drive.reset();
        self.clear_irq_line();
        self.sync_mirror(cart);
    }

    fn floppy(&self) -> Option<&FloppyDrive> {
        Some(&self.drive)
    }

    fn floppy_mut(&mut self) -> Option<&mut FloppyDrive> {
        Some(&mut self.drive)
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4205 | 0x4305 => self.drive.read(5),
            _ => self.peek_cpu_exp(cart, addr, ctx),
        }
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4204..=0x4205 | 0x4304..=0x4305 => self.drive.peek(addr),
            0x5002 => 2, // No VCD player connected.
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x4200 | 0x4300 => return self.drive.write(7, value),
            0x4201 | 0x4301 => return self.drive.write(2, value),
            0x4205 | 0x4305 => return self.drive.write(5, value),
            0x4800 => self.rom = value,
            // D-series firmware uses these aliases to select work pages
            // before calling the disk routines that use $5500 directly.
            0x5508 | 0x550a | 0x5555
                if cart.wram.len() == 512 * 1024 && cart.chr.len() == 32 * 1024 =>
            {
                self.control = value;
            }
            0x5500 => self.control = value,
            0x5501 => self.video = value,
            _ => return,
        }
        if self.game() || self.rom & 0x80 == 0 || self.bitmap() {
            self.split_page = None;
        }
        if !self.bitmap() {
            self.nt_high = false;
        }
        self.sync_mirror(cart);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        cart.wram[self.ram_index(cart, addr)]
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        let index = self.ram_index(cart, addr);
        cart.wram[index] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 || self.game() || self.control & 4 != 0 {
            self.peek_cpu_wram(cart, addr, ctx)
        } else {
            cart.read_prg_bank(i32::from(self.rom & 31), 32768, usize::from(addr & 0x7fff))
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            self.cpu_write_wram(cart, addr, value, ctx);
        } else if self.game() {
            if addr < 0xc000 {
                self.mmc3.default_cmd_write(cart, addr, value);
            } else {
                self.mmc3.irq_write(addr, value);
            }
        } else if self.control & 4 != 0 {
            if self.rom & 0x20 != 0 {
                self.ram_bank = value;
            } else {
                self.cpu_write_wram(cart, addr, value, ctx);
            }
        }
    }

    fn begin_nt_read(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        self.latch_nt(addr, true);
        self.ciram_index(cart, addr)
    }

    fn begin_nt_write(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        self.latch_nt(addr, false);
        self.ciram_index(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, mut addr: u16, ctx: &PpuBusCtx) -> u8 {
        if !ctx.display_only {
            self.nt_high = false;
        }
        if self.bitmap() {
            addr = (addr & !0x1008) | self.bitmap_lines;
        }
        cart.read_chr_bank(self.chr_bank(addr), 1024, usize::from(addr & 1023))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        self.nt_high = false;
        self.split_page = None;
        cart.write_chr_bank(self.chr_bank(addr), 1024, usize::from(addr & 1023), value);
    }

    fn irq_line(&self) -> bool {
        self.game() && self.mmc3.irq_line()
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        self.drive.tick();
        self.a12_filter = self.a12_filter.saturating_sub(1);
    }

    fn ppu_clock(&mut self, _: &mut CartData, addr: u16, _: &PpuBusCtx) {
        if self.game() && addr & 0x1000 != 0 {
            if self.a12_filter == 0 {
                // AX5202P asserts only on a transition from nonzero to zero.
                self.mmc3.clock_counter_with_zero_reload(false);
            }
            self.a12_filter = 3;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&[
            self.rom,
            self.control,
            self.video,
            self.ram_bank,
            self.a12_filter,
        ]);
        w.write_bool(self.nt_high);
        w.write_u16(self.bitmap_lines);
        w.write_u8(self.split_page.unwrap_or(0xff));
        self.mmc3.save_state(w);
        self.drive.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        self.rom = r.read_u8()?;
        self.control = r.read_u8()?;
        self.video = r.read_u8()?;
        self.ram_bank = r.read_u8()?;
        self.a12_filter = r.read_u8()?;
        self.nt_high = r.read_bool()?;
        self.bitmap_lines = r.read_u16()?;
        let page = r.read_u8()?;
        if self.a12_filter > 3 || self.bitmap_lines & !0x1008 != 0 || !matches!(page, 0..=3 | 0xff)
        {
            return Err(crate::EmuError::corrupt_state(
                "Invalid Yuxing latch state.",
            ));
        }
        self.split_page = (page != 0xff).then_some(page);
        self.mmc3.load_state(r)?;
        self.drive.load(r)?;
        self.sync_mirror(cart);
        Ok(())
    }
}
