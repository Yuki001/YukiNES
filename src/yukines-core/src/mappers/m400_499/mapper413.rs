//! Mapper 413 — BATMAP-SRR-X PCM multicart (`413.c`).
//!
//! Split out of `mappers/nes2_w6b.rs`. The 4 KiB ROM window at `$5000`, the
//! PCM reader in `$C000-$CFFF` (it returns the sample *before* advancing the
//! address, and only advances when more than six CPU cycles elapsed since the
//! previous fetch), the scanline IRQ at dot 280 and the save-state round trip
//! are unchanged.

use crate::error::EmuResult;
use crate::mappers::common::page_table::{
    code_from_mirroring, ChrPage, PageTable, PrgPage, HBLANK_DOT,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 413.
pub struct Mapper413 {
    pages: PageTable,
    /// `reg[4]`: bank latches written through the `$E000-$FFFF` port
    /// (`reg[DD >> 6] = DD & 0x3F`).
    reg: [u8; 4],
    /// `pcmAddress`: one bit shifted in per `$4000`-window write.
    pcm_address: u32,
    /// `pcmControl`: bit 1 enables the address auto-advance.
    pcm_control: u8,
    /// `scanlineCounter`.
    scanline_counter: u8,
    /// `scanlineReload`.
    scanline_reload: u8,
    /// `scanlineIRQ`.
    scanline_irq: u8,
    /// `lasttime`: CPU cycle of the last PCM sample fetch.
    last_time: u32,
    /// Latched IRQ line.
    irq: bool,
}

impl Mapper413 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper413 {
        let mut board = Mapper413 {
            pages: PageTable::new(cart),
            reg: [0; 4],
            pcm_address: 0,
            pcm_control: 0,
            scanline_counter: 0,
            scanline_reload: 0,
            scanline_irq: 0,
            last_time: 0,
            irq: false,
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 4];
        self.pcm_address = 0;
        self.pcm_control = 0;
        self.scanline_counter = 0;
        self.scanline_reload = 0;
        self.scanline_irq = 0;
        self.last_time = 0;
        self.irq = false;
    }

    /// `Mapper413_Init` / `sync`.
    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg4(0x5000, 1);
        self.pages.set_prg8(0x6000, i32::from(self.reg[0]));
        self.pages.set_prg8(0x8000, i32::from(self.reg[1]));
        self.pages.set_prg8(0xA000, i32::from(self.reg[2]));
        self.pages.set_prg4(0xD000, 7);
        self.pages.set_prg8(0xE000, 4);
        self.pages.set_chr4(0x0000, i32::from(self.reg[3]));
        self.pages.set_chr4(0x1000, !2);
        self.pages.apply_mirror(cart);
    }

    /// `writeReg`.
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match (addr >> 12) & 7 {
            0 => self.scanline_reload = value,
            1 => self.scanline_counter = 0,
            2 => {
                self.scanline_irq = 0;
                self.irq = false;
            }
            3 => self.scanline_irq = 1,
            4 => self.pcm_address = (self.pcm_address << 1) | u32::from(value >> 7),
            5 => self.pcm_control = value,
            _ => {
                self.reg[usize::from(value >> 6)] = value & 0x3F;
                self.sync(cart);
            }
        }
    }

    /// `$4020-$5FFF`: the 4 KiB ROM window starts at `$5000`.
    fn read_exp(&self, cart: &CartData, addr: u16, open_bus: u8) -> u8 {
        if addr >= 0x5000 {
            self.pages.read_prg(cart, addr)
        } else {
            open_bus
        }
    }

    /// `MiscROM[pcmAddress & pcmAddressMask]`.
    fn peek_pcm(&self, cart: &CartData) -> u8 {
        if cart.misc_rom.is_empty() {
            return 0;
        }
        let mask = cart.misc_rom.len() - 1;
        cart.misc_rom
            .get((self.pcm_address as usize) & mask)
            .copied()
            .unwrap_or(0)
    }

    /// Reads the PCM byte and advances the address on the C schedule.
    fn read_pcm(&mut self, cart: &CartData, cpu_cycle: i64) -> u8 {
        let value = self.peek_pcm(cart);
        let timestamp = cpu_cycle as u32;
        if timestamp < self.last_time || timestamp > self.last_time.wrapping_add(6) {
            if (self.pcm_control & 2) != 0 {
                self.pcm_address = self.pcm_address.wrapping_add(1);
            }
            self.last_time = timestamp;
        }
        value
    }
}

impl Mapper for Mapper413 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    // `413` decodes `$6000-$7FFF` itself (a plain ROM 8 KiB window).
    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.sync(cart);
    }

    // `413.c` registers no `info->Reset`: every register survives.
    fn reset(&mut self, _cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(cart, addr, ctx.open_bus);
        }
        if addr < 0x8000 {
            return self.pages.read_prg(cart, addr);
        }
        if (0xC000..0xD000).contains(&addr) {
            return self.read_pcm(cart, ctx.cpu_cycle);
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.read_exp(cart, addr, ctx.open_bus);
        }
        if addr < 0x8000 {
            return self.pages.read_prg(cart, addr);
        }
        if (0xC000..0xD000).contains(&addr) {
            return self.peek_pcm(cart);
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_reg(cart, addr, val);
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(cart, addr, ctx.open_bus)
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        // `horizontalBlanking`, run once per line in horizontal blanking.
        if ctx.dot != HBLANK_DOT {
            return;
        }
        if self.scanline_counter == 0 {
            self.scanline_counter = self.scanline_reload;
        } else {
            self.scanline_counter -= 1;
        }
        if self.scanline_counter == 0 && self.scanline_irq != 0 {
            self.irq = true;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_u32(self.pcm_address);
        w.write_u8(self.pcm_control);
        w.write_u8(self.scanline_counter);
        w.write_u8(self.scanline_reload);
        w.write_u8(self.scanline_irq);
        w.write_u32(self.last_time);
        w.write_bool(self.irq);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        self.pcm_address = r.read_u32()?;
        self.pcm_control = r.read_u8()?;
        self.scanline_counter = r.read_u8()?;
        self.scanline_reload = r.read_u8()?;
        self.scanline_irq = r.read_u8()?;
        self.last_time = r.read_u32()?;
        self.irq = r.read_bool()?;
        Ok(())
    }
}
