//! Mapper 392 — 00202650 and the large Super 8-in-1 menu.
//! The menu uses CHR RAM. Selecting a game locks the outer register.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_AX5202P, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper392 {
    mmc3: Nes2Mmc3Core,
    outer: u8,
    wram: Vec<u8>,
    nvram_len: usize,
    chr_ram: Vec<u8>,
}

impl Mapper392 {
    pub fn new(cart: &mut CartData) -> Mapper392 {
        let mut board = Mapper392 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            outer: 0,
            nvram_len: if cart.nes2 {
                cart.prg_ram_save_size
            } else if cart.battery {
                8192
            } else {
                0
            },
            wram: vec![0; 8192],
            chr_ram: vec![0; 8192],
        };
        if cart.submapper == 1 {
            board.mmc3.mmc3_type = MMC3_TYPE_AX5202P;
            board.mmc3.ax5202p = Some(Default::default());
        }
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if (self.outer & 0x10) != 0 {
            if cart.submapper == 1 {
                // Six 128 KiB games, a 256 KiB game and the last 128 KiB game.
                let mask = if self.outer == 0x16 { 0x1F } else { 0x0F };
                let base = if self.outer == 0x17 {
                    0x80
                } else {
                    i32::from(self.outer & 7) << 4
                };
                self.mmc3.sync_prg(mask, base);
            } else {
                self.mmc3.sync_prg(0x0F, i32::from(self.outer) << 4);
            }
            self.mmc3.sync_chr(0x7F, i32::from(self.outer) << 7);
        } else {
            self.mmc3
                .set_prg32(if cart.submapper == 1 { 0x24 } else { 0x20 });
            for (slot, chr) in self.mmc3.chr1k.iter_mut().enumerate() {
                *chr = ChrSrc::Ram(slot as i32);
            }
        }
        self.mmc3
            .set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_low(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.wram.is_empty() {
            return ctx.open_bus;
        }
        let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper392 {
    crate::mappers::private_ram!(chr_ram);

    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        let saved = self.nvram_len.min(self.wram.len());
        self.wram[saved..].fill(0);
        self.mmc3.reset_regs();
        self.mmc3.a000b = 0;
        self.mmc3.a001b = 0;
        self.outer = 0;
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if cart.submapper == 1 {
            let latch = self.mmc3.irq_latch;
            self.mmc3.reset_regs();
            self.mmc3.irq_latch = latch;
        }
        self.outer = 0;
        self.sync(cart);
    }

    fn clear_irq_line(&mut self) {
        self.mmc3.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.read_low(addr, ctx),
            0x8000..=0xFFFF => self.mmc3.read_prg(cart, addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_rom(cart, addr, value);
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.outer & 0x10) == 0 {
            self.outer = value;
            self.sync(cart);
        }
        if !self.wram.is_empty() {
            let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &self.chr_ram, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut self.chr_ram, addr, value);
    }

    fn wants_cpu_tick(&self) -> bool {
        self.mmc3.ax5202p.is_some()
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        self.mmc3.tick_ax5202p();
    }

    fn ppu_clock(&mut self, _: &mut CartData, addr: u16, ctx: &PpuBusCtx) {
        self.mmc3.clock_ppu(addr, ctx);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        let len = self.nvram_len.min(self.wram.len());
        if len == 0 {
            return Vec::new();
        }
        vec![self.wram[..len].to_vec()]
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let Some(data) = blocks.first() {
            let len = self.nvram_len.min(self.wram.len()).min(data.len());
            self.wram[..len].copy_from_slice(&data[..len]);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.mmc3.save(w);
        w.write_u8(self.outer);
        w.write_sized_bytes(&self.wram);
        w.write_sized_bytes(&self.chr_ram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        self.outer = r.read_u8()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.chr_ram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
