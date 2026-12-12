//! NES 2.0 mapper 543: CH-501 5-in-1 with 64 KiB banked WRAM.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper543 {
    core: Nes2Mmc1Core,
    submapper: u8,
    outer: u8,
    bits543: u8,
    shift543: u8,
    wram: Vec<u8>,
    nvram_len: usize,
}

impl Mapper543 {
    pub fn new(cart: &mut CartData) -> Mapper543 {
        let mut board = Mapper543 {
            core: Nes2Mmc1Core::new(false, false),
            submapper: cart.submapper,
            outer: 0,
            bits543: 0,
            shift543: 0,
            nvram_len: if cart.nes2 {
                cart.prg_ram_save_size
            } else if cart.battery {
                65536
            } else {
                0
            },
            wram: vec![0; 65536],
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        self.core.chr_writable = true;
        if self.submapper != 7 {
            self.core.sync_mirror(cart);
        }

        let base = i32::from(self.outer) << 4;
        let bank = i32::from(self.core.reg[3]);
        let low = (bank & 0x0F) | base;
        let high = ((bank & !1) + 1) & 0x0F | base;
        match self.core.reg[0] & 0x0C {
            0x0C => {
                self.core.set_prg16(cart, false, low);
                self.core.set_prg16(cart, true, 0x0F | base);
            }
            0x08 => {
                self.core.set_prg16(cart, true, low);
                self.core.set_prg16(cart, false, base);
            }
            _ => {
                self.core
                    .set_prg16(cart, false, ((bank & !1) & 0x0F) | base);
                self.core.set_prg16(cart, true, high);
            }
        }

        if self.core.reg[0] & 0x10 != 0 {
            self.core
                .set_chr4(cart, false, i32::from(self.core.reg[1] & 0x07));
            self.core
                .set_chr4(cart, true, i32::from(self.core.reg[2] & 0x07));
        } else {
            self.core
                .set_chr8(cart, i32::from(self.core.reg[1] >> 1 & 0x07));
        }
    }

    fn write_mmc1(&mut self, cart: &mut CartData, cycle: i64, addr: u16, value: u8) {
        if self.core.write(cycle, addr, value) {
            self.sync(cart);
        }
    }

    fn wram_bank(&self) -> usize {
        let outer = i32::from(self.outer);
        let bank = if outer & 2 != 0 {
            4 | ((outer >> 1) & 2) | (outer & 1)
        } else {
            ((outer << 1) & 2) | ((self.core.chr_bank(0) >> 3) & 1)
        };
        bank as usize
    }

    fn wram_index(&self, addr: u16) -> usize {
        self.wram_bank() * 8192 + usize::from(addr & 0x1FFF)
    }
}

impl Mapper for Mapper543 {
    fn wram_enabled(&self) -> bool {
        false
    }

    fn reset_cpu_ram_pokes(&self) -> &'static [u16] {
        &[0x0000]
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.outer = 0;
        self.bits543 = 0;
        self.shift543 = 0;
        let saved = self.nvram_len.min(self.wram.len());
        self.wram[saved..].fill(0);
        self.sync(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.outer = 0;
        self.bits543 = 0;
        self.shift543 = 0;
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            self.write_mmc1(cart, ctx.cpu_cycle, addr, value);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (0x5000..=0x5FFF).contains(&addr) {
            self.bits543 |= ((value >> 3) & 1) << self.shift543;
            self.shift543 += 1;
            if self.shift543 == 4 {
                self.outer = self.bits543;
                self.bits543 = 0;
                self.shift543 = 0;
                self.sync(cart);
            }
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if !self.core.wram_enabled() {
            return ctx.open_bus;
        }
        self.wram.get(self.wram_index(addr)).copied().unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.core.wram_enabled() {
            let index = self.wram_index(addr);
            if let Some(slot) = self.wram.get_mut(index) {
                *slot = value;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, addr, value);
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
        self.core.save(w);
        w.write_u8(self.outer);
        w.write_u8(self.bits543);
        w.write_u8(self.shift543);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        self.outer = r.read_u8()?;
        self.bits543 = r.read_u8()?;
        self.shift543 = r.read_u8()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        self.sync(cart);
        Ok(())
    }
}
