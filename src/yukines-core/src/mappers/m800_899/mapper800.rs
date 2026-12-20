//! FlameCyclone multicart. Its register file is visible at $4020-$407F.

use crate::error::EmuResult;
use crate::mappers::{BusTransfer, CpuBusCtx, Mapper, PpuBusCtx, TransferSource};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

// The 3-in-1 image and MXM-1 both use 800.0. Keep the multicart
// selection narrow, including the header's original mirroring flag.
pub(crate) fn matches_layout(cart: &CartData) -> bool {
    cart.nes2
        && cart.submapper == 0
        && cart.prg.len() == 512 * 1024
        && cart.chr_rom_size == 512 * 1024
        && cart.mirroring == Mirroring::Horizontal
        && !cart.trainer
        && !cart.battery
        && cart.prg_ram_save_size == 0
        && cart.chr_ram_save_size == 0
}

pub(crate) struct FlameCyclone {
    regs: [u8; 0x60],
    exram: Vec<u8>,
    chr_ram: Vec<u8>,
    // A select for an unpopulated CHR chip leaves the last page connected.
    chr_pages: [u16; 8],
    counter: u8,
    enabled: bool,
    prescaler: i16,
    irq: bool,
}

impl FlameCyclone {
    pub(crate) fn new(cart: &mut CartData) -> Self {
        let mut board = Self {
            regs: [0; 0x60],
            exram: vec![0; 0x20_0000],
            chr_ram: vec![0; cart.chr_ram_size],
            chr_pages: [0; 8],
            counter: 0,
            enabled: false,
            prescaler: 0,
            irq: false,
        };
        board.reset(cart);
        board
    }

    fn word(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.regs[i], self.regs[i + 1]])
    }

    fn bank(&self, index: usize, base: usize) -> (bool, usize) {
        let select = self.word(index);
        let number = usize::from(select & self.word(base + 2)) + usize::from(self.word(base));
        (select & 0x8000 != 0, number)
    }

    fn prg_bank(&self, addr: u16) -> (bool, usize) {
        let slot = if addr < 0x8000 {
            8
        } else {
            usize::from((addr >> 12) & 6)
        };
        self.bank(slot, 0x50)
    }

    fn sync_chr(&mut self) {
        for slot in 0..8 {
            let (ram, page) = self.bank(0x10 + slot * 2, 0x54);
            if !ram || !self.chr_ram.is_empty() {
                self.chr_pages[slot] = (page as u16 & 0x7FFF) | (u16::from(ram) << 15);
            }
        }
    }

    fn chr_ram_index(&self, page: u16, addr: u16) -> Option<usize> {
        (page & 0x8000 != 0 && !self.chr_ram.is_empty()).then(|| {
            (usize::from(page & 0x7FFF) * 1024 + usize::from(addr & 1023)) % self.chr_ram.len()
        })
    }

    fn expand(&mut self, coarse: usize, fine: usize, shift: u32) {
        let select = self.word(coarse);
        let first = (select & 0x8000) | ((select << shift) & 0x7FFF);
        for page in 0..1 << shift {
            let index = fine + 2 * usize::from(page);
            self.regs[index..index + 2].copy_from_slice(&(first | page).to_le_bytes());
        }
    }

    fn sync_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = match self.regs[0x2E] & 7 {
            1 => Mirroring::Horizontal,
            2 | 4 => Mirroring::SingleLow,
            3 | 5 => Mirroring::SingleHigh,
            6 if self.regs[0x2F] & 3 == 3 => Mirroring::FourScreen,
            _ => Mirroring::Vertical,
        };
    }

    fn write_register(&mut self, cart: &mut CartData, i: usize, value: u8) {
        self.regs[i] = value;
        match i {
            0x0A..=0x0B => self.expand(0x0A, 0, 1),
            0x0D => self.counter = value,
            0x0E..=0x0F => {
                self.enabled = i == 0x0F;
                self.irq = false;
            }
            0x20..=0x27 => self.expand(i & !1, 0x10 + (i & 6) * 2, 1),
            0x28..=0x2B => self.expand(i & !1, 0x10 + (i & 2) * 4, 2),
            0x2C..=0x2D => self.expand(0x2C, 0x10, 3),
            0x2E..=0x2F => self.sync_mirroring(cart),
            0x40..=0x43 => {
                let product = u32::from(self.word(0x40)) * u32::from(self.word(0x42));
                self.regs[0x44..0x48].copy_from_slice(&product.to_le_bytes());
            }
            0x48..=0x49 => {
                let mut number = u16::from_be_bytes([self.regs[0x48], self.regs[0x49]]);
                for digit in &mut self.regs[0x4A..=0x4E] {
                    *digit = (number % 10) as u8;
                    number /= 10;
                }
            }
            _ => {}
        }
        if matches!(i, 0x10..=0x2D | 0x54..=0x57) {
            self.sync_chr();
        }
    }

    // Six independently banked windows, 128 bytes through 4 KiB.
    fn exram_index(&self, addr: u16) -> usize {
        let (base, port, shift) = match addr {
            0x4080..=0x40FF => (0x1F_0000, 0x38, 7),
            0x4100..=0x41FF => (0x1E_0000, 0x39, 8),
            0x4200..=0x43FF => (0x1C_0000, 0x3A, 9),
            0x4400..=0x47FF => (0x18_0000, 0x3B, 10),
            0x4800..=0x4FFF => (0x10_0000, 0x3C, 11),
            _ => (0, 0x3D, 12),
        };
        base | (usize::from(self.regs[port]) << shift) | (usize::from(addr) & ((1 << shift) - 1))
    }

    fn exram_nt(&self, cart: &CartData, addr: u16) -> usize {
        let window = if self.regs[0x2F] & 3 == 1 {
            0x4800
        } else {
            0x5000
        };
        // Modes 4 and 5 select single screens 2 and 3 only with 4 KiB connected.
        let upper = self.regs[0x2F] & 3 == 3 && matches!(self.regs[0x2E] & 7, 4 | 5);
        self.exram_index(window) + cart.mirroring.ciram_index(addr) + usize::from(upper) * 0x800
    }
}

impl Mapper for FlameCyclone {
    fn power_on(&mut self, cart: &mut CartData) {
        self.exram.fill(0);
        self.chr_ram.fill(0);
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs.fill(0);
        self.regs[4..8].copy_from_slice(&[0xFE, 0x7F, 0xFF, 0x7F]);
        self.regs[0x52..=0x53].fill(0xFF);
        self.regs[0x56..=0x57].fill(0xFF);
        for page in 0..8 {
            self.regs[0x10 + page * 2] = page as u8;
        }
        self.counter = 0;
        self.enabled = false;
        self.prescaler = 0;
        self.irq = false;
        self.sync_chr();
        self.sync_mirroring(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x407F => self.regs[usize::from(addr - 0x4020)],
            0x4080..=0x5FFF => self.exram[self.exram_index(addr)],
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x4020..=0x407F => self.write_register(cart, usize::from(addr - 0x4020), value),
            0x4080..=0x5FFF => {
                let index = self.exram_index(addr);
                self.exram[index] = value;
            }
            _ => {}
        }
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let (ram, bank) = self.prg_bank(addr);
        if !ram {
            cart.read_prg_bank(bank as i32, 8192, usize::from(addr))
        } else if cart.prg_ram_size == 0 {
            ctx.open_bus
        } else {
            cart.wram[(bank * 8192 + usize::from(addr & 0x1FFF)) % cart.prg_ram_size]
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        let (ram, bank) = self.prg_bank(addr);
        if ram && cart.prg_ram_size != 0 {
            let index = (bank * 8192 + usize::from(addr & 0x1FFF)) % cart.prg_ram_size;
            cart.wram[index] = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        let page = self.chr_pages[usize::from((addr >> 10) & 7)];
        match self.chr_ram_index(page, addr) {
            Some(index) => self.chr_ram[index],
            None => cart.read_chr_bank(i32::from(page), 1024, usize::from(addr)),
        }
    }

    fn ppu_write(&mut self, _: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        let page = self.chr_pages[usize::from((addr >> 10) & 7)];
        if let Some(index) = self.chr_ram_index(page, addr) {
            self.chr_ram[index] = value;
        }
    }

    fn handles_nametables(&self) -> bool {
        self.regs[0x2F] & 3 != 0
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        self.exram[self.exram_nt(cart, addr)]
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let index = self.exram_nt(cart, addr);
        self.exram[index] = value;
    }

    fn has_bus_engine(&self) -> bool {
        true
    }

    fn bus_transfer(&self, trigger: u16) -> Option<BusTransfer> {
        if trigger != 0x4056 {
            return None;
        }
        let mode = self.regs[0x36];
        let source = match mode {
            0 | 1 => TransferSource::Cpu(self.word(0x30)),
            2 | 3 => TransferSource::Ppu(self.word(0x30)),
            4 | 5 => TransferSource::Fill(self.regs[0x30]),
            _ => return None,
        };
        Some(BusTransfer {
            source,
            target: self.word(0x32),
            to_ppu: mode & 1 != 0,
            length: self.word(0x34),
        })
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        let mode = self.regs[0x0C] & 3;
        if !self.enabled || mode < 2 {
            return;
        }
        if mode == 3 {
            self.prescaler -= 3;
            if self.prescaler > 0 {
                return;
            }
            self.prescaler += 341;
        }
        self.counter = self.counter.wrapping_sub(1);
        if self.counter == 0 {
            self.counter = self.regs[0x0D];
            self.irq = true;
        }
    }

    fn ppu_clock(&mut self, _: &mut CartData, _: u16, ctx: &PpuBusCtx) {
        if !self.enabled {
            return;
        }
        match self.regs[0x0C] & 3 {
            0 if ctx.rendered_hblank() => {
                self.counter = if self.counter == 0 {
                    self.regs[0x0D]
                } else {
                    self.counter - 1
                };
                if self.counter == 0 {
                    self.irq = true;
                }
            }
            1 if ctx.scanline >= 240 || !ctx.render_enabled => {
                self.enabled = false;
                self.regs[0x0D] = 0;
                self.irq = false;
            }
            1 if ctx.dot == 256 && ctx.scanline == i32::from(self.regs[0x0D]) => {
                self.irq = true;
            }
            _ => {}
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        w.write_bytes(&self.exram);
        w.write_bytes(&self.chr_ram);
        for page in self.chr_pages {
            w.write_u16(page);
        }
        w.write_u8(self.counter);
        w.write_bool(self.enabled);
        w.write_i16(self.prescaler);
        w.write_bool(self.irq);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.regs)?;
        r.read_into(&mut self.exram)?;
        r.read_into(&mut self.chr_ram)?;
        for page in &mut self.chr_pages {
            *page = r.read_u16()?;
        }
        self.counter = r.read_u8()?;
        self.enabled = r.read_bool()?;
        self.prescaler = r.read_i16()?.clamp(0, 341);
        self.irq = r.read_bool()?;
        self.sync_mirroring(cart);
        Ok(())
    }
}
