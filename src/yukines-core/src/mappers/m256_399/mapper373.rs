//! Mapper 373 — MMC3 pirate SFC-13 (`mmc3.c`), split out of `nes2_w5a.rs`.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{mirror_from_a000, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper373 {
    mmc3: Nes2Mmc3Core,
    exp: [u8; 6],
    wram: Vec<u8>,
    nvram_len: usize,
}

impl Mapper373 {
    pub fn new(cart: &mut CartData) -> Mapper373 {
        let mut board = Mapper373 {
            mmc3: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            exp: [0; 6],
            nvram_len: if cart.nes2 {
                cart.prg_ram_save_size
            } else if cart.battery {
                8192
            } else {
                0
            },
            wram: vec![0; 8192],
        };
        board.power_on(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let exp = self.exp;
        let prg_and = !i32::from(exp[3]) & 0x3F;
        let prg_or = i32::from(exp[1]) | ((i32::from(exp[2]) << 2) & 0x300);
        if (exp[2] & 0x20) != 0 {
            for slot in 0..2u8 {
                let bank = (self.mmc3.prg_bank(slot) & prg_and) | (prg_or & !prg_and);
                self.mmc3.set_prg8(0x8000 + u16::from(slot) * 0x2000, bank);
                self.mmc3
                    .set_prg8(0xC000 + u16::from(slot) * 0x2000, bank | 0x02);
            }
        } else {
            self.mmc3.sync_prg(prg_and, prg_or & !prg_and);
        }
        if cart.chr.len() == 8192 {
            self.mmc3.sync_chr(0xFF, 0);
        } else {
            let chr_and = 0xFF >> ((!exp[2]) & 0xF);
            let chr_or = i32::from(exp[0]) | (i32::from(exp[2]) << 4 & 0xF00);
            self.mmc3.sync_chr(chr_and, chr_or & !chr_and);
        }
        self.mmc3
            .set_mirror(cart, mirror_from_a000(self.mmc3.a000b));
    }

    fn read_exp(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let bit = 1u32 << (self.exp[5] + 4);
        if (u32::from(addr) & (bit | (bit - 1))) != 0 {
            ctx.open_bus | 1
        } else {
            ctx.open_bus
        }
    }

    fn read_low(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.wram.is_empty() {
            return ctx.open_bus;
        }
        let index = usize::from(addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mask = self.mmc3.chr_update_mask(addr, value);
        let previous = self.mmc3.chr1k;
        if self.mmc3.write_reg(addr, value) {
            self.sync(cart);
            for (slot, page) in previous.into_iter().enumerate() {
                if mask & (1 << slot) == 0 {
                    self.mmc3.chr1k[slot] = page;
                }
            }
        }
    }
}

impl Mapper for Mapper373 {
    fn irq_line(&self) -> bool {
        self.mmc3.irq_asserted
    }

    fn has_exp_reads(&self) -> bool {
        true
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
        self.exp = [0; 6];
        self.sync(cart);
        self.exp[2] = 0x0F;
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp[0] = 0;
        self.exp[1] = 0;
        self.exp[2] = 0x0F;
        self.exp[3] = 0;
        self.exp[4] = 0;
        self.exp[5] = (self.exp[5] + 1) & 7;
        self.mmc3.reset_regs();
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
            0x4020..=0x5FFF => self.read_exp(addr, ctx),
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

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_exp(addr, ctx)
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.read_low(addr, ctx)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, _addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (self.exp[3] & 0x40) != 0 {
            if !self.wram.is_empty() {
                let index = usize::from(_addr & 0x1FFF) & (self.wram.len() - 1).min(0x1FFF);
                if let Some(cell) = self.wram.get_mut(index) {
                    *cell = value;
                }
            }
            return;
        }
        self.exp[usize::from(self.exp[4] & 3)] = value;
        self.exp[4] = (self.exp[4] + 1) & 3;
        self.sync(cart);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.mmc3.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.mmc3.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.mmc3.clock_irq_counter();
        }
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
        w.write_bytes(&self.exp);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.mmc3.load(cart, r)?;
        r.read_into(&mut self.exp)?;
        self.wram = r.read_sized_bytes()?.to_vec();
        Ok(())
    }
}
