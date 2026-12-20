//! Bung MFC. The floppy IRQ is polled at $404C, independently of the
//! maskable timer wired to the CPU interrupt line.

use crate::error::EmuResult;
use crate::mappers::common::floppy::{DriveUnit, FloppyDrive};
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper761 {
    drive: FloppyDrive,
    ram: [u8; 2048],
    prg_bank: u8,
    bios_bank: u8,
    counter: u32,
    mask: u32,
    enabled: bool,
    irq: bool,
}

impl Mapper761 {
    pub fn new(cart: &mut CartData) -> Self {
        cart.mirroring = Mirroring::Vertical;
        if !cart.chr_is_ram {
            cart.chr = vec![0; 8192];
            cart.chr_is_ram = true;
            cart.chr_rom_size = 0;
            cart.chr_ram_size = 8192;
        }
        Self {
            drive: FloppyDrive::new(DriveUnit::A),
            ram: [0; 2048],
            prg_bank: 0,
            bios_bank: 0,
            counter: 0,
            mask: 0,
            enabled: false,
            irq: false,
        }
    }
}

impl Mapper for Mapper761 {
    fn power_on(&mut self, cart: &mut CartData) {
        self.ram.fill(0);
        self.drive.reset();
        self.mask = 0;
        self.enabled = false;
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        cart.mirroring = Mirroring::Vertical;
        self.prg_bank = 0;
        self.bios_bank = 0;
        self.counter = 0;
        self.irq = false;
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

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        self.drive.tick();
        // The first selected bit to rise stops the counter even if the
        // interrupt output is masked. Writing $4048 starts a fresh count.
        if self.counter & self.mask == 0 {
            self.counter = self.counter.wrapping_add(1);
            if self.enabled && self.counter & self.mask != 0 {
                self.irq = true;
            }
        }
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4040..=0x4047 => self.drive.peek(addr),
            0x404C => u8::from(self.drive.irq()) << 7,
            0x4800..=0x4FFF => self.ram[usize::from(addr & 0x7FF)],
            _ => ctx.open_bus,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4040..=0x4047).contains(&addr) {
            self.drive.read(addr)
        } else {
            self.peek_cpu_exp(cart, addr, ctx)
        }
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x4040..=0x4047 => self.drive.write(addr, value),
            0x4048 => {
                self.enabled = true;
                self.counter = 0;
            }
            0x4049 | 0x404B => {
                self.enabled = false;
                self.irq = false;
            }
            0x404C => {
                self.irq = false;
                self.mask = 1 << 23;
                if value & 8 != 0 {
                    let bit = value & 7;
                    self.mask |= 1 << (7 + bit);
                    self.irq = bit == 0;
                }
            }
            0x4800..=0x4FFF => self.ram[usize::from(addr & 0x7FF)] = value,
            _ => {}
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0xE000 {
            cart.read_prg_bank(i32::from(self.bios_bank), 8192, usize::from(addr))
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if addr & 0xF000 == 0xE000 {
            if addr & 1 == 0 {
                // The PRG slot remains disconnected with only the BIOS installed.
                self.prg_bank = value & 0x7F;
            } else {
                self.bios_bank = value & 1;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.ram);
        w.write_u8(self.prg_bank);
        w.write_u8(self.bios_bank);
        w.write_u32(self.counter);
        w.write_u32(self.mask);
        w.write_bool(self.enabled);
        w.write_bool(self.irq);
        self.drive.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        cart.mirroring = Mirroring::Vertical;
        r.read_into(&mut self.ram)?;
        self.prg_bank = r.read_u8()?;
        self.bios_bank = r.read_u8()?;
        self.counter = r.read_u32()?;
        self.mask = r.read_u32()?;
        self.enabled = r.read_bool()?;
        self.irq = r.read_bool()?;
        self.drive.load(r)
    }
}
