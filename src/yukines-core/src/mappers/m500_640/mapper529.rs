//! Mapper 529 — T-230 VRC4 derivative with a 93C6 EEPROM.

use crate::error::EmuResult;
use crate::mappers::common::eeprom::Eeprom93c6Vec;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper529 {
    core: Nes2Vrc24Core,
    eeprom: Option<Eeprom93c6Vec>,
}

impl Mapper529 {
    pub fn new(cart: &mut CartData) -> Mapper529 {
        let eeprom = (cart.prg_ram_save_size != 0).then(|| Eeprom93c6Vec::new(256, 16));
        let mut mapper = Mapper529 {
            core: Nes2Vrc24Core::new(true, true, 0x04, 0x08),
            eeprom,
        };
        mapper.power_on(cart);
        mapper
    }

    fn sync(&mut self, cart: &mut CartData) {
        let bank = self.core.vrc_prg_bank(1);
        for offset in 0..2 {
            self.core.prg8[offset] = bank * 2 + offset as i32;
            self.core.prg8[offset + 2] = 0xFF * 2 + offset as i32;
        }
        self.core.sync_chr(0x1FF, 0);
        self.core.sync_mirror(cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let decoded = self.core.decode_reg(addr);
        if decoded & 0xF000 == 0x9000 && decoded & 1 != 0 {
            return;
        }
        if self.core.write_reg(addr, value) {
            self.sync(cart);
        }
    }
}

impl Mapper for Mapper529 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        self.eeprom.is_some()
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.core.clear();
        self.sync(cart);
        if let Some(eeprom) = self.eeprom.as_mut() {
            let capacity = eeprom.storage.len();
            eeprom.init(capacity, 16);
        }
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0x8000 {
            (addr >> 8) as u8
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x8000 {
            return;
        }
        if self.eeprom.is_some() && addr >= 0xF800 {
            if let Some(eeprom) = self.eeprom.as_mut() {
                eeprom.write(addr & 0x04 != 0, addr & 0x02 != 0, addr & 0x01 != 0);
            }
        } else {
            self.write_reg(cart, addr, value);
        }
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        (addr >> 8) as u8
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match self.eeprom.as_ref() {
            Some(eeprom) if (0x5000..0x6000).contains(&addr) => u8::from(eeprom.read() != 0),
            _ => ctx.open_bus,
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.core.tick_vrc4_irq();
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], &mut [], addr, value);
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        match self.eeprom.as_ref() {
            Some(eeprom) => vec![eeprom.storage.clone()],
            None => Vec::new(),
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if let (Some(eeprom), Some(block)) = (self.eeprom.as_mut(), blocks.first()) {
            let count = block.len().min(eeprom.storage.len());
            eeprom.storage[..count].copy_from_slice(&block[..count]);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bool(self.eeprom.is_some());
        if let Some(eeprom) = self.eeprom.as_ref() {
            eeprom.save(w);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(r)?;
        if r.read_bool()? {
            if let Some(eeprom) = self.eeprom.as_mut() {
                eeprom.load(r)?;
            } else {
                Eeprom93c6Vec::new(256, 16).load(r)?;
            }
        }
        self.core.sync_mirror(cart);
        Ok(())
    }
}
