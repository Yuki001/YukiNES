//! NES 2.0 mapper 561: Bung Super Game Doctor copier.

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::{pow2_ceil, ChrPage, ChrSrc, PageTable, PrgPage, PrgSrc};
use crate::mappers::families::ffe::{discard_partial_page, release_copy_guard, CopierBoot};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper561 {
    pages: PageTable,
    initial_mirroring: Mirroring,
    original_prg: Vec<u8>,
    original_chr: Option<Vec<u8>>,
    submapper: u8,
    prg8k: [u8; 4],
    boot: CopierBoot,
    chr1k: [u8; 12],
    latch_mmc4: [u8; 2],
    reset_redirect: bool,
    reset_address: u16,
    mc1_mode: u8,
    mc2_mode: u8,
    copier_latch: u8,
    chr8k: u8,
    lock_chr: bool,
    smc_irq: bool,
    fds_io: u8,
    fds_counter: i16,
    irq_counter: i16,
    irq: bool,
    fds: FdsRegs,
    ram_pokes: Vec<(u16, u8)>,
}

impl Mapper561 {
    pub fn new(cart: &mut CartData) -> Mapper561 {
        if cart.submapper == 3 && cart.prg.len() == 131_072 {
            cart.prg.resize(262_144, 0xFF);
        }
        let mut mapper = Mapper561 {
            pages: Self::new_pages(cart),
            initial_mirroring: cart.mirroring,
            original_prg: cart.prg.clone(),
            original_chr: (!cart.chr_is_ram).then(|| cart.chr.clone()),
            submapper: cart.submapper,
            prg8k: [0; 4],
            boot: CopierBoot::default(),
            chr1k: [0; 12],
            latch_mmc4: [0; 2],
            reset_redirect: false,
            reset_address: 0,
            mc1_mode: 0,
            mc2_mode: 0,
            copier_latch: 0,
            chr8k: 0,
            lock_chr: false,
            smc_irq: false,
            fds_io: 0,
            fds_counter: 0,
            irq_counter: 0,
            irq: false,
            fds: FdsRegs::default(),
            ram_pokes: Vec::new(),
        };
        mapper.power_on(cart);
        mapper
    }

    fn new_pages(cart: &CartData) -> PageTable {
        let mut pages = PageTable::new(cart);
        pages.wram_size = pow2_ceil(cart.wram.len().max(8192));
        pages.chr_size = pow2_ceil(cart.chr.len().max(8192));
        pages
    }

    fn clear_state(&mut self) {
        self.boot = CopierBoot::default();
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.pages.nt_page = [0; 4];
        self.pages.nt_ram = [0; 2048];
        self.prg8k = [0; 4];
        self.chr1k = [0; 12];
        self.latch_mmc4 = [0; 2];
        self.reset_redirect = false;
        self.reset_address = 0;
        self.mc1_mode = 0;
        self.mc2_mode = 0;
        self.copier_latch = 0;
        self.chr8k = 0;
        self.lock_chr = false;
        self.smc_irq = false;
        self.fds_io = 0;
        self.fds_counter = 0;
        self.irq_counter = 0;
        self.irq = false;
        self.ram_pokes.clear();
    }

    fn copier_power(&mut self, cart: &mut CartData) {
        if cart.chr_rom_size == 0 {
            let volatile = cart.chr.len().saturating_sub(cart.chr_ram_save_size);
            cart.chr[..volatile].fill(0xFF);
        }
        let vertical = matches!(cart.mirroring, Mirroring::Vertical);
        self.mc1_mode = (self.submapper << 5) | if vertical { 0x01 } else { 0x11 } | 0x02;
        self.mc2_mode = 0x03;
        self.lock_chr = false;
        self.copier_latch = 0;
        self.chr8k = 0;
        for index in 0..4 {
            self.prg8k[3 - index] = 0x20 - index as u8 - 1;
        }
        for index in 0..8 {
            self.chr1k[index] = index as u8;
        }
        for index in 8..12 {
            self.chr1k[index] = (index & 7) as u8;
        }
        self.smc_irq = false;
        self.irq_counter = 0;
        self.fds_io = 0;
        self.fds_counter = 0;
        self.sync(cart);
        self.copier_trainer(cart);
    }

    fn copier_trainer(&mut self, cart: &mut CartData) {
        if cart.trainer && cart.trainer_data.len() >= 512 {
            let data = cart.trainer_data[..512].to_vec();
            for (offset, byte) in data.iter().enumerate() {
                self.write_wram(cart, 0x1000 + offset, *byte);
            }
            self.install_trampoline(0x7003);
            return;
        }
        if cart.misc_rom.len() < 4 {
            return;
        }
        let load = u16::from(cart.misc_rom[0]) | u16::from(cart.misc_rom[1]) << 8;
        let init = u16::from(cart.misc_rom[2]) | u16::from(cart.misc_rom[3]) << 8;
        let data = cart.misc_rom[4..].to_vec();
        if load < 0x2000 {
            for (offset, byte) in data.iter().enumerate() {
                self.ram_pokes
                    .push(((load.wrapping_add(offset as u16)) & 0x07FF, *byte));
            }
        } else if (0x6000..=0x7FFF).contains(&load) {
            for (offset, byte) in data.iter().enumerate() {
                self.write_wram(cart, usize::from(load & 0x1FFF) + offset, *byte);
            }
        } else {
            return;
        }
        if init != 0 {
            self.install_trampoline(init);
        }
    }

    fn install_trampoline(&mut self, init: u16) {
        let code = [
            0x20,
            (init & 0xFF) as u8,
            (init >> 8) as u8,
            0x6C,
            0xFC,
            0xFF,
        ];
        for (offset, byte) in code.iter().enumerate() {
            self.ram_pokes.push((0x0500 + offset as u16, *byte));
        }
        self.reset_address = 0x0500;
        self.reset_redirect = true;
    }

    fn write_wram(&self, cart: &mut CartData, index: usize, value: u8) {
        let index = index & self.pages.wram_size.saturating_sub(1);
        if let Some(cell) = cart.wram.get_mut(index) {
            *cell = value;
        }
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.pages.set_prg_ram(0x6000, 0, 8192);
        if self.mc2_mode & 0x01 == 0 {
            for (index, at) in [0x8000u16, 0xA000, 0xC000, 0xE000].iter().enumerate() {
                self.pages.set_prg8(*at, i32::from(self.prg8k[index]));
            }
        } else {
            let latch = i32::from(self.copier_latch);
            match self.mc1_mode >> 5 {
                0 => {
                    self.pages.set_prg16(0x8000, latch & 7);
                    self.pages.set_prg16(0xC000, 7);
                }
                1 => {
                    self.pages.set_prg16(0x8000, (latch >> 2) & 15);
                    self.pages.set_prg16(0xC000, 7);
                }
                2 => {
                    self.pages.set_prg16(0x8000, latch & 15);
                    self.pages.set_prg16(0xC000, 15);
                }
                3 => {
                    self.pages.set_prg16(0x8000, 15);
                    self.pages.set_prg16(0xC000, latch & 15);
                }
                4 => self.pages.set_prg32(0x8000, (latch >> 4) & 3),
                5 => self.pages.set_prg32(0x8000, 3),
                6 => {
                    self.pages.set_prg8(0x8000, latch & 0x0F);
                    self.pages.set_prg8(0xA000, latch >> 4);
                    self.pages.set_prg16(0xC000, 7);
                }
                _ => {
                    self.pages.set_prg8(0x8000, latch & 0x0E);
                    self.pages.set_prg8(0xA000, (latch >> 4) | 1);
                    self.pages.set_prg16(0xC000, 7);
                }
            }
        }
        self.pages.chr_chip_ram = !((self.mc1_mode & 0x80 != 0) || self.lock_chr);
        self.pages.set_chr8(i32::from(self.chr8k));
        self.pages.set_mirror_code(if self.mc1_mode & 0x01 != 0 {
            if self.mc1_mode & 0x10 != 0 {
                0
            } else {
                1
            }
        } else if self.mc1_mode & 0x10 != 0 {
            3
        } else {
            2
        });
        self.pages.apply_mirror(cart);
    }

    fn write_prg_ram(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.prg[usize::from(addr >> 10) & 0x3F];
        let offset = usize::from(addr & 0x3FF);
        match page.src {
            PrgSrc::Wram => {
                let index = (page.base + offset) & self.pages.wram_size.saturating_sub(1);
                if let Some(cell) = cart.wram.get_mut(index) {
                    *cell = value;
                }
            }
            PrgSrc::Rom if self.mc1_mode & 0x02 == 0 => {
                let index = (page.base + offset) & self.pages.prg_size.saturating_sub(1);
                if let Some(cell) = cart.prg.get_mut(index) {
                    *cell = value;
                }
            }
            _ => {}
        }
    }

    fn read_exp(&self, addr: u16, open_bus: u8) -> u8 {
        if addr < 0x4800 {
            (addr >> 8) as u8
        } else if addr < 0x5000 {
            open_bus
        } else {
            0
        }
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr {
            0x4024 => self.irq = false,
            0x4025 => {
                self.irq = false;
                if !self.smc_irq {
                    self.fds_io = value;
                    if value & 0x42 != 0 {
                        self.fds_counter = 0;
                    }
                }
            }
            0x4100 => {
                self.irq_counter = (((self.irq_counter as u16) & 0xFF00) | u16::from(value)) as i16;
                self.irq = false;
                if value == 0 {
                    self.irq_counter = 0;
                }
            }
            0x4101 => {
                self.irq_counter =
                    (((self.irq_counter as u16) & 0xFF00) | (u16::from(value) << 8)) as i16;
                self.irq = false;
            }
            0x42FC..=0x42FF => {
                self.mc1_mode = (value & 0xF0) | (addr & 0x03) as u8;
                if self.mc1_mode >= 0x80 {
                    self.lock_chr = false;
                }
                self.sync(cart);
            }
            0x43FC..=0x43FF => {
                self.mc2_mode = (value & 0xF0) | (addr & 0x03) as u8;
                self.copier_latch = value;
                self.chr8k = value & 3;
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn write_latch(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.mc1_mode & 0x02 != 0 {
            self.copier_latch = value;
            self.prg8k[usize::from((addr >> 13) & 3)] = value >> 2;
            match self.mc1_mode >> 5 {
                1 | 4 | 5 => self.chr8k = value & 3,
                3 => self.chr8k = (value >> 4) & 3,
                _ => {}
            }
            self.sync(cart);
        } else {
            self.write_prg_ram(cart, addr, value);
        }
    }

    fn clock_fds_counter(&mut self) {
        self.fds_counter = self.fds_counter.wrapping_add(3);
        while self.fds_counter >= 448 && self.fds_io & 0x80 != 0 {
            self.irq = true;
            self.fds_counter -= 448;
        }
    }

    fn read_chr(&self, cart: &CartData, addr: u16) -> u8 {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        match page.src {
            ChrSrc::Cart => cart
                .chr
                .get(page.base + usize::from(addr & 0x3FF))
                .copied()
                .unwrap_or(0xFF),
            ChrSrc::Zero => 0,
        }
    }

    fn write_chr(&self, cart: &mut CartData, addr: u16, value: u8) {
        let page = self.pages.chr[usize::from((addr >> 10) & 7)];
        if page.src == ChrSrc::Cart && page.writable {
            if let Some(cell) = cart.chr.get_mut(page.base + usize::from(addr & 0x3FF)) {
                *cell = value;
            }
        }
    }
}

impl Mapper for Mapper561 {
    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn original_prg(&self) -> Option<&[u8]> {
        Some(&self.original_prg)
    }

    fn persistent_prg(&self) -> bool {
        false
    }

    fn original_chr(&self) -> Option<&[u8]> {
        self.original_chr.as_deref()
    }

    fn inhibit_frame_irq_on_boot(&self) -> bool {
        true
    }

    fn trainer_handoff(&mut self, next_pc: u16) {
        if next_pc == 0x0506 && !self.boot.ready {
            self.boot = CopierBoot {
                ready: true,
                prg: self.prg8k,
                mc1: self.mc1_mode,
                mc2: self.mc2_mode,
                ext: 0,
                latch: self.copier_latch,
            };
        }
    }

    fn interrupt_trainer(&mut self, cart: &mut CartData, booting: bool, copying: bool) -> bool {
        if !self.boot.ready && booting {
            self.power_on(cart);
            return true;
        }
        if self.boot.ready && copying {
            discard_partial_page(&cart.trainer_data, &mut cart.wram);
            self.prg8k = self.boot.prg;
            self.mc1_mode = self.boot.mc1;
            self.mc2_mode = self.boot.mc2;
            self.copier_latch = self.boot.latch;
            self.sync(cart);
        }
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.fds = FdsRegs::default();
        cart.mirroring = self.initial_mirroring;
        cart.prg.copy_from_slice(&self.original_prg);
        if let Some(chr) = &self.original_chr {
            cart.chr.copy_from_slice(chr);
        }
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = match cart.mirroring {
            Mirroring::Horizontal => 0,
            Mirroring::Vertical => 1,
            Mirroring::SingleLow => 2,
            Mirroring::SingleHigh => 3,
            Mirroring::FourScreen => 0,
        };
        self.copier_power(cart);
    }

    fn power_on_ram_pokes(&mut self) -> &[(u16, u8)] {
        &self.ram_pokes
    }

    fn reset(&mut self, cart: &mut CartData) {
        if cart.trainer {
            release_copy_guard(&cart.trainer_data, &mut cart.wram);
        }
        self.reset_redirect = false;
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr, ctx.open_bus),
            0x6000..=0x7FFF => self.pages.read_prg(cart, addr),
            0xFFFC | 0xFFFD if self.reset_redirect => {
                if addr == 0xFFFC {
                    (self.reset_address & 0xFF) as u8
                } else {
                    self.reset_redirect = false;
                    (self.reset_address >> 8) as u8
                }
            }
            0x8000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4020..=0x5FFF => self.read_exp(addr, ctx.open_bus),
            0x6000..=0x7FFF => self.pages.read_prg(cart, addr),
            0xFFFC | 0xFFFD if self.reset_redirect => {
                if addr == 0xFFFC {
                    (self.reset_address & 0xFF) as u8
                } else {
                    (self.reset_address >> 8) as u8
                }
            }
            0x8000..=0xFFFF => self.pages.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match addr {
            0x4020..=0x5FFF => self.write_reg(cart, addr, value),
            0x6000..=0x7FFF => self.write_prg_ram(cart, addr, value),
            0x8000..=0xFFFF => self.write_latch(cart, addr, value),
            _ => {}
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_prg_ram(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        // Reset vector probes do not consume reads. Once the first CPU
        // instruction starts, JMP ($FFFC) must see the real game vector.
        self.reset_redirect = false;
        self.clock_fds_counter();
        if self.irq_counter < 0 {
            self.irq_counter = self.irq_counter.wrapping_add(1);
            if self.irq_counter == 0 {
                self.irq = true;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.write_chr(cart, addr, value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_u8(self.pages.chr_chip_ram as u8);
        w.write_u32(self.pages.prg_size as u32);
        w.write_u32(self.pages.prg_units);
        w.write_bytes(&self.prg8k);
        w.write_bytes(&self.chr1k);
        w.write_bytes(&self.latch_mmc4);
        w.write_bool(self.reset_redirect);
        w.write_u16(self.reset_address);
        w.write_u8(self.mc1_mode);
        w.write_u8(self.mc2_mode);
        w.write_u8(self.copier_latch);
        w.write_u8(self.chr8k);
        w.write_bool(self.lock_chr);
        w.write_bool(self.smc_irq);
        w.write_u8(self.fds_io);
        w.write_i16(self.fds_counter);
        w.write_i16(self.irq_counter);
        w.write_bool(self.irq);
        self.fds.save(w);
        self.boot.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        self.pages.chr_chip_ram = r.read_u8()? != 0;
        self.pages.prg_size = r.read_u32()? as usize;
        self.pages.prg_units = r.read_u32()?;
        r.read_into(&mut self.prg8k)?;
        r.read_into(&mut self.chr1k)?;
        r.read_into(&mut self.latch_mmc4)?;
        self.reset_redirect = r.read_bool()?;
        self.reset_address = r.read_u16()?;
        self.mc1_mode = r.read_u8()?;
        self.mc2_mode = r.read_u8()?;
        self.copier_latch = r.read_u8()?;
        self.chr8k = r.read_u8()?;
        self.lock_chr = r.read_bool()?;
        self.smc_irq = r.read_bool()?;
        self.fds_io = r.read_u8()?;
        self.fds_counter = r.read_i16()?;
        self.irq_counter = r.read_i16()?;
        self.irq = r.read_bool()?;
        self.fds.load(r)?;
        self.boot = CopierBoot::load(r)?;
        Ok(())
    }
}
