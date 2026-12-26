//! FlameCyclone multicart. Its register file is visible at $4020-$407F.

use crate::error::EmuResult;
use crate::mappers::{BusTransfer, CpuBusCtx, Mapper, PpuBusCtx, TransferSource};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

enum Ports {
    Mxm,
    FlameCyclone,
}

// Both boards use 800.0. MXM needs CHR ROM and programs a selector, high
// byte and low byte in order. A lone write to $50xx can also be ExRAM.
pub(crate) fn is_mxm(cart: &CartData) -> bool {
    if cart.chr_is_ram || cart.prg.is_empty() || cart.prg.len() % 8192 != 0 {
        return false;
    }
    // At reset $C000 is the only PRG slot that differs between the boards.
    let last = cart.prg_bank_count(8192) - 1;
    for c000 in [last.saturating_sub(1), 2] {
        let read = |a: u16| {
            let bank = [0, 1, c000, last][usize::from(a >> 13) & 3];
            cart.read_prg_bank(bank as i32, 8192, usize::from(a))
        };
        if let Some(ports) = startup_ports(read) {
            return matches!(ports, Ports::Mxm);
        }
    }
    // Indirect startup code cannot always be followed. Reserve the large
    // four-screen work RAM configuration for MXM even without a port match.
    cart.mirroring == Mirroring::FourScreen && cart.prg_ram_size >= 1024 * 1024
}

// Follow a bounded number of instructions reachable from RESET. Never scan
// tile data or execute an untrusted image to choose a board. Save the port
// sequence with each branch so unrelated paths cannot form a signature.
fn startup_ports(read: impl Fn(u16) -> u8) -> Option<Ports> {
    let word = |pc: u16| u16::from_le_bytes([read(pc), read(pc.wrapping_add(1))]);
    let mut pending = vec![(word(0xFFFC), 0u16)];
    let mut visited = std::collections::HashSet::new();
    for _ in 0..256 {
        let (pc, mut port) = pending.pop()?;
        if !(0x8000..=0xFFFD).contains(&pc) || !visited.insert((pc, port)) {
            continue;
        }
        let op = read(pc);
        let arg = word(pc + 1);
        match op {
            0x00 | 0x40 | 0x60 | 0x6C => continue,
            0x4C => {
                pending.push((arg, port));
                continue;
            }
            0x20 => {
                pending.push((pc.wrapping_add(3), 0));
                pending.push((arg, port));
                continue;
            }
            // Only direct STY/STA/STX prove the exact port. Indexed stores
            // often run through all of ExRAM in a clearing loop.
            0x8C..=0x8E => match arg {
                0x4020..=0x4056
                | 0x4058..=0x405D
                | 0x4060..=0x4063
                | 0x4068..=0x4069
                | 0x4070..=0x4077 => return Some(Ports::FlameCyclone),
                0x5011 | 0x5021 | 0x5041 | 0x5051 => port = arg,
                0x5000..=0x50FF if arg == port + 1 => {
                    if arg & 15 == 3 {
                        return Some(Ports::Mxm);
                    }
                    port = arg;
                }
                0x5000..=0x50FF => port = 0,
                _ => {}
            },
            _ if op & 0x1F == 0x10 => {
                pending.push(((pc + 2).wrapping_add_signed(i16::from(arg as i8)), port));
            }
            _ => {}
        }
        // 6502 operand lengths after the control-flow opcodes above.
        let len = match op & 15 {
            8 | 10 => 1,
            9 | 11 if op & 0x10 != 0 => 3,
            12..=15 => 3,
            _ => 2,
        };
        pending.push((pc.wrapping_add(len), port));
    }
    None
}

// Preserve the original 3-in-1 register timing and state layout.
fn classic_layout(cart: &CartData) -> bool {
    cart.prg.len() == 512 * 1024
        && cart.chr_rom_size == 512 * 1024
        && cart.mirroring == Mirroring::Horizontal
        && !cart.trainer
        && !cart.battery
        && cart.prg_ram_save_size == 0
        && cart.chr_ram_save_size == 0
}

pub(crate) struct FlameCyclone {
    classic: bool,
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
        let classic = classic_layout(cart);
        let mut chr_size = cart.chr_ram_size;
        if !classic {
            // The WRAM decoder sees the 8 KiB page modulo the PRG count,
            // then ten physical address bits. Allocate only reachable pages.
            let size = cart.prg_bank_count(8192).min(1024) * 8192;
            cart.wram.resize(cart.wram.len().max(size), 0);
            if cart.chr_ram_save_size == 0 {
                chr_size = chr_size.max(1024 * 1024);
            }
            if cart.chr_is_ram {
                cart.chr.resize(cart.chr.len().max(chr_size), 0);
                chr_size = 0;
            }
        }
        let mut board = Self {
            classic,
            regs: [0; 0x60],
            exram: vec![0; 0x20_0000],
            chr_ram: vec![0; chr_size],
            chr_pages: [0; 8],
            counter: 0,
            enabled: false,
            prescaler: 0,
            irq: false,
        };
        board.power_on(cart);
        board
    }

    fn word(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.regs[i], self.regs[i + 1]])
    }

    fn mapped(&self, select: u16, base: usize) -> usize {
        usize::from(select & self.word(base + 2)) + usize::from(self.word(base))
    }

    fn prg_bank(&self, cart: &CartData, addr: u16) -> (bool, usize) {
        let slot = if addr < 0x8000 {
            8
        } else {
            usize::from((addr >> 12) & 6)
        };
        let select = self.word(slot);
        let ram = select & 0x8000 != 0;
        if self.classic {
            return (ram, self.mapped(select, 0x50));
        }
        let bank = usize::from(select & 0x7FFF) % cart.prg_bank_count(8192);
        if ram {
            (true, bank & 1023)
        } else {
            (false, self.mapped(bank as u16, 0x50))
        }
    }

    fn sync_chr(&mut self, cart: &CartData) {
        for slot in 0..8 {
            let select = self.word(0x10 + slot * 2);
            if cart.chr_is_ram {
                self.chr_pages[slot] = select & 1023;
                continue;
            }
            let ram = select & 0x8000 != 0;
            let page = if ram && !self.classic {
                usize::from(select & 1023)
            } else if self.classic {
                self.mapped(select, 0x54)
            } else {
                self.mapped(select, 0x54) % cart.chr_bank_count(1024)
            };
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
            6 if !self.classic || self.regs[0x2F] & 3 == 3 => Mirroring::FourScreen,
            _ => Mirroring::Vertical,
        };
    }

    fn write_register(&mut self, cart: &mut CartData, i: usize, value: u8) {
        self.regs[i] = match i {
            0x0C if !self.classic => value & 3,
            0x2E if !self.classic => value & 7,
            // Unconnected and result-only ports.
            0x37 | 0x3E..=0x3F | 0x44..=0x47 | 0x4A..=0x4F | 0x58..=0x5F if !self.classic => return,
            _ => value,
        };
        match i {
            0x0A..=0x0B => self.expand(0x0A, 0, 1),
            0x0D => self.counter = value,
            0x0E..=0x0F => {
                self.enabled = i == 0x0F;
                if self.enabled && !self.classic {
                    self.counter = self.regs[0x0D];
                }
                self.irq = false;
            }
            0x20..=0x27 => self.expand(i & !1, 0x10 + (i & 6) * 2, 1),
            0x28..=0x2B => {
                self.expand(i & !1, 0x20 + (i & 2) * 2, 1);
                self.expand(i & !1, 0x10 + (i & 2) * 4, 2);
            }
            0x2C..=0x2D => {
                self.expand(0x2C, 0x28, 1);
                self.expand(0x2C, 0x20, 2);
                self.expand(0x2C, 0x10, 3);
            }
            0x2E..=0x2F => self.sync_mirroring(cart),
            0x40..=0x43 => {
                let product = u32::from(self.word(0x40)) * u32::from(self.word(0x42));
                self.regs[0x44..0x48].copy_from_slice(&product.to_le_bytes());
            }
            0x48..=0x49 => {
                let mut number = self.word(0x48);
                if self.classic {
                    number = number.swap_bytes();
                }
                for digit in &mut self.regs[0x4A..=0x4E] {
                    *digit = (number % 10) as u8;
                    number /= 10;
                }
            }
            _ => {}
        }
        if matches!(i, 0x10..=0x2D | 0x54..=0x57) {
            self.sync_chr(cart);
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

    fn nt_offset(&self, cart: &CartData, addr: u16) -> usize {
        let upper =
            (!self.classic || self.regs[0x2F] & 3 == 3) && matches!(self.regs[0x2E] & 7, 4 | 5);
        cart.mirroring.ciram_index(addr) + usize::from(upper) * 0x800
    }

    fn exram_nt(&self, cart: &CartData, addr: u16) -> usize {
        let page = self.regs[0x2F] & 3;
        let offset = self.nt_offset(cart, addr);
        if page != 3 && offset >= 0x800 {
            // The extra two nametables sit outside the six CPU windows.
            return 0x1F_8000 + (offset & 0x7FF);
        }
        self.exram_index(if page == 1 { 0x4800 } else { 0x5000 }) + offset
    }

    fn count_down(&mut self) {
        if self.counter == 0 {
            self.irq = true;
        } else {
            self.counter -= 1;
        }
    }

    fn ram_len(&self, cart: &CartData) -> usize {
        if self.classic {
            cart.prg_ram_size
        } else {
            cart.wram.len()
        }
    }
}

impl Mapper for FlameCyclone {
    crate::mappers::private_ram!(chr_ram);

    fn power_on(&mut self, cart: &mut CartData) {
        self.exram.fill(0);
        let volatile = self.chr_ram.len().saturating_sub(cart.chr_ram_save_size);
        self.chr_ram[..volatile].fill(0);
        if !self.classic {
            let n = volatile.min(cart.chr.len());
            self.chr_ram[..n].copy_from_slice(&cart.chr[..n]);
        }
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.regs.fill(0);
        if self.classic {
            self.regs[4..8].copy_from_slice(&[0xFE, 0x7F, 0xFF, 0x7F]);
        } else {
            let last = (cart.prg_bank_count(8192) - 1) as u16 & 0x7FFF;
            self.regs[2] = 1;
            self.regs[4..6].copy_from_slice(&last.saturating_sub(1).to_le_bytes());
            self.regs[6..8].copy_from_slice(&last.to_le_bytes());
            self.regs[9] = 0x80;
        }
        self.regs[0x52..=0x53].fill(0xFF);
        self.regs[0x56..=0x57].fill(0xFF);
        for page in 0..8 {
            self.regs[0x10 + page * 2] = page as u8;
        }
        self.counter = 0;
        self.enabled = false;
        self.prescaler = 0;
        self.irq = false;
        self.sync_chr(cart);
        self.sync_mirroring(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x402E if !self.classic => 0,
            0x402F if !self.classic => u8::from(self.enabled),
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
        let (ram, bank) = self.prg_bank(cart, addr);
        let len = self.ram_len(cart);
        if !ram {
            cart.read_prg_bank(bank as i32, 8192, usize::from(addr))
        } else if len == 0 {
            ctx.open_bus
        } else {
            cart.wram[(bank * 8192 + usize::from(addr & 0x1FFF)) % len]
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        let (ram, bank) = self.prg_bank(cart, addr);
        let len = self.ram_len(cart);
        if ram && len != 0 {
            let index = (bank * 8192 + usize::from(addr & 0x1FFF)) % len;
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

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        let page = self.chr_pages[usize::from((addr >> 10) & 7)];
        if let Some(index) = self.chr_ram_index(page, addr) {
            self.chr_ram[index] = value;
        } else if cart.chr_is_ram {
            cart.write_chr_bank(i32::from(page), 1024, usize::from(addr), value);
        }
    }

    fn handles_nametables(&self) -> bool {
        self.regs[0x2F] & 3 != 0 || (!self.classic && matches!(self.regs[0x2E], 4..=6))
    }

    fn ciram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        let index = self.nt_offset(cart, addr);
        (self.regs[0x2F] & 3 == 0 && index < 0x800).then_some(index)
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
            memory_only: !self.classic,
        })
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn cpu_tick(&mut self, _: &mut CartData, ctx: &CpuBusCtx) {
        let mode = self.regs[0x0C] & 3;
        if !self.enabled || mode < 2 {
            return;
        }
        if !self.classic {
            if mode == 2 {
                // Fifths of a PPU dot preserve PAL's fractional phase.
                let (num, den) = ctx.machine.dots_per_cpu_cycle();
                self.prescaler += (5 * num / den) as i16;
                if self.prescaler < 341 * 5 {
                    return;
                }
                self.prescaler -= 341 * 5;
            }
            self.count_down();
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
            0 if !self.classic && ctx.rendered_hblank() => self.count_down(),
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
        self.prescaler = r
            .read_i16()?
            .clamp(0, if self.classic { 341 } else { 341 * 5 - 1 });
        self.irq = r.read_bool()?;
        self.sync_mirroring(cart);
        Ok(())
    }
}
