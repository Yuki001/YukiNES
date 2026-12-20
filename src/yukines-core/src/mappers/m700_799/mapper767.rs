//! Ling Tong and a fixed FDS conversion test cartridge share number 767.

use crate::error::EmuResult;
use crate::mappers::common::nes2_latch::{chr8_read, chr8_write};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub(crate) fn create(cart: &mut CartData) -> Box<dyn Mapper> {
    // Only the conversion test fits a 32 KiB PRG image with no work RAM
    // and no extra pattern RAM. The computer needs both for its BIOS.
    if cart.prg.len() == 32768
        && cart.prg_ram_size + cart.prg_ram_save_size == 0
        && cart.chr_ram_size + cart.chr_ram_save_size <= 8192
        && !cart.battery
    {
        return Box::new(FdsConversion);
    }

    // The bottom 8 KiB of bank zero also appear at $6000.
    if cart.wram.len() < 32768 {
        cart.resize_wram_from_header(32768);
        cart.prg_ram_size = cart.wram.len().saturating_sub(cart.prg_ram_save_size);
    }
    if !cart.chr_is_ram || cart.chr.len() < 32768 {
        cart.chr
            .resize((cart.chr_ram_size + cart.chr_ram_save_size).max(32768), 0);
        cart.chr.fill(0);
        cart.chr_is_ram = true;
        cart.chr_rom_size = 0;
        cart.chr_ram_size = cart.chr.len().saturating_sub(cart.chr_ram_save_size);
    }
    Box::new(LingTong::default())
}

#[derive(Default)]
struct LingTong {
    // $5000, $5080, $5180, $5300, $5388 and $5400.
    regs: [u8; 6],
    active_chr: u8,
}

impl LingTong {
    fn port(addr: u16) -> Option<usize> {
        match addr {
            0x5000 => Some(0),
            0x5080 => Some(1),
            0x5180 => Some(2),
            0x5300 => Some(3),
            0x5388 => Some(4),
            0x5400 => Some(5),
            _ => None,
        }
    }

    fn ram_addr(&self, cart: &CartData, addr: u16) -> usize {
        let bank = usize::from(self.regs[5]) % (cart.wram.len() / 32768);
        bank * 32768 + usize::from(addr & 0x7FFF)
    }

    fn split(&self) -> bool {
        self.regs[3] & 0x80 != 0
    }
}

impl Mapper for LingTong {
    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::default();
    }

    fn reset(&mut self, _: &mut CartData) {}

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x50C0 => 0,
            0x5000..=0x5FFF => Self::port(addr).map_or(0xFF, |i| self.regs[i]),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if let Some(i) = Self::port(addr) {
            self.regs[i] = value;
            if !self.split() {
                self.active_chr = self.regs[4];
            }
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        if self.regs[0] == 0x50 {
            cart.wram[self.ram_addr(cart, addr)]
        } else {
            cart.read_prg_bank(0, 32768, usize::from(addr))
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if self.regs[0] == 0x50 && addr >= 0x8000 {
            let index = self.ram_addr(cart, addr);
            cart.wram[index] = value;
        }
    }

    fn begin_nt_read(&mut self, cart: &CartData, addr: u16) -> Option<usize> {
        // Only a fetch at the start of a 256-byte strip clocks PA8 and PA9.
        if self.split() && addr & 0xFF == 0 {
            self.active_chr = (addr >> 8) as u8 & 3;
        }
        self.ciram_index(cart, addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        chr8_read(cart, i32::from(self.active_chr), addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        // A pattern write puts the software-selected page back on the bus
        // until the next nametable boundary fetch.
        self.active_chr = self.regs[4];
        chr8_write(cart, i32::from(self.active_chr), true, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_u8(self.active_chr);
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        self.active_chr = r.read_u8()?;
        Ok(())
    }
}

struct FdsConversion;

impl Mapper for FdsConversion {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        cart.read_prg_bank(0, 8192, usize::from(addr))
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        // The last 8 KiB are repeated at $E000 for the interrupt vectors.
        let page = (addr.saturating_sub(0x6000) >> 13).min(3);
        cart.read_prg_bank(i32::from(page), 8192, usize::from(addr))
    }

    fn cpu_write(&mut self, _: &mut CartData, _: u16, _: u8, _: &CpuBusCtx) {}

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        chr8_read(cart, 0, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        chr8_write(cart, 0, true, addr, value);
    }
}
