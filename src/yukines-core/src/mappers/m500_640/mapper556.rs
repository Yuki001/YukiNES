//! Mapper 556 — JY-215 MMC3/VRC4 hybrid (`556.c`).
//!
//! The two personalities share the outer register file and external IRQ latch.
//! The VRC4 register file deliberately retains its zeroed static power-on state.

use crate::error::EmuResult;
use crate::mappers::common::asic::Vrc24;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_code, LowMap, Nes2Mmc3Core, MMC3_TYPE_AX5202P,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

pub struct Mapper556 {
    exp: [u8; 5],
    wram: Vec<u8>,
    core: Nes2Mmc3Core,
    vrc24: Vrc24,
    vrc4_cycle_hook: bool,
    kick_master: bool,
}

impl Mapper556 {
    pub fn new(cart: &mut CartData) -> Mapper556 {
        let wram_bytes = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size
        } else {
            8192
        };
        let mut board = Mapper556 {
            exp: [0; 5],
            wram: vec![0; wram_bytes],
            core: Nes2Mmc3Core::new(MMC3_TYPE_AX5202P, cart.mirroring),
            vrc24: Vrc24::new(),
            vrc4_cycle_hook: false,
            kick_master: false,
        };
        Mapper::power_on(&mut board, cart);
        // `556` enters VRC4 mode with `clear = 0`; the C statics start zeroed.
        board.vrc24.chr = [0; 8];
        board.vrc24.misc = 0;
        board
    }

    fn apply_mode(&mut self, cart: &mut CartData, clear: bool) {
        if self.exp[2] & 0x80 != 0 {
            self.vrc24.configure(true, 0x05, 0x0A, true);
            self.vrc4_cycle_hook = true;
            if clear {
                self.vrc24.clear();
            }
            self.sync(cart);
        } else {
            if clear {
                self.core.reset_regs();
            }
            self.sync(cart);
        }
    }

    fn write_sequence(&mut self, cart: &mut CartData, value: u8) {
        if self.exp[3] & 0x80 != 0 {
            return;
        }
        let index = usize::from(self.exp[4] & 3);
        self.exp[index] = value;
        self.exp[4] = self.exp[4].wrapping_add(1);
        if self.exp[4] == 3 {
            self.apply_mode(cart, false);
        } else {
            self.sync(cart);
        }
    }

    fn sync_prg(&mut self, cart: &CartData, and: i32, or: i32) {
        self.core.sync_prg(and, or);
        self.update_kick_master(cart);
    }

    fn update_kick_master(&mut self, cart: &CartData) {
        self.kick_master = self.core.read_prg(cart, 0xF885) == 0xA2
            && self.core.read_prg(cart, 0xF886) == 0x08
            && self.core.read_prg(cart, 0xF887) == 0xCA
            && self.core.read_prg(cart, 0xF888) == 0xD0
            && self.core.read_prg(cart, 0xF894) == 0x20
            && self.core.read_prg(cart, 0xF895) == 0xA7
            && self.core.read_prg(cart, 0xF896) == 0xFA
            && self.core.read_prg(cart, 0xF897) == 0xAD;
    }

    fn sync(&mut self, cart: &mut CartData) {
        let reg = self.exp;
        let prg_and = i32::from(!reg[3]) & 0x3F;
        let chr_and = 0xFF >> ((!reg[2]) & 0xF);
        let prg_or = (i32::from(reg[1]) | ((i32::from(reg[2]) << 2) & 0x300)) & !prg_and;
        let chr_or = (i32::from(reg[0])
            | ((i32::from(reg[2]) << 4) & 0x300)
            | ((i32::from(reg[1]) << 3) & 0x400)
            | ((i32::from(reg[2]) << 5) & 0x800))
            & !chr_and;
        if reg[2] & 0x80 != 0 {
            if !self.wram.is_empty() {
                self.core.low = LowMap::Wram(0);
            }
            for slot in 0..4u8 {
                let bank = (self.vrc24.prg_bank(slot) & prg_and) | prg_or;
                self.core
                    .set_prg8(0x8000u16.wrapping_add(u16::from(slot) << 13), bank);
            }
            for slot in 0..8u8 {
                let bank = (i32::from(self.vrc24.chr[usize::from(slot)]) & chr_and) | chr_or;
                self.core.set_chr1(u16::from(slot) << 10, bank);
            }
            let mirror = mirror_from_code(self.vrc24.mirroring_code());
            self.core.set_mirror(cart, mirror);
        } else {
            self.map_wram();
            self.sync_prg(cart, prg_and, prg_or);
            self.core.sync_chr(chr_and, chr_or);
            self.core.sync_mirror(cart);
        }
    }

    fn map_wram(&mut self) {
        if !self.wram.is_empty() {
            self.core.low = LowMap::Wram(0);
        }
    }

    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        if !self.core.asic_wram_readable() {
            return (addr >> 8) as u8;
        }
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            LowMap::Wram(page) => {
                let banks = (self.wram.len() / 8192).max(1) as i32;
                let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
                self.wram.get(index).copied().unwrap_or(0)
            }
            LowMap::Nothing => 0,
        }
    }

    fn write_low(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if !self.core.asic_wram_writable() {
            return;
        }
        if let LowMap::Wram(page) = self.core.low {
            let banks = (self.wram.len() / 8192).max(1) as i32;
            let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
            if let Some(cell) = self.wram.get_mut(index) {
                *cell = value;
            }
        }
        let _ = cart;
    }

    fn write_rom(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.exp[2] & 0x80 != 0 {
            let mut effective = addr;
            if addr & 0x800 != 0 {
                effective = (addr & !0xF) | ((addr >> 1) & 0x5) | ((addr << 1) & 0xA);
            }
            self.vrc24.write(effective, value);
            if effective & 0xF000 == 0xF000 && effective & 3 >= 2 {
                self.core.irq_asserted = false;
            }
            self.sync(cart);
        } else {
            if self.core.write_reg(addr, value) {
                self.sync(cart);
            }
            if addr & 0xE001 == 0xE000 {
                self.vrc24.irq_asserted = false;
            }
        }
    }

    fn write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if (0x5000..0x6000).contains(&addr) {
            self.write_sequence(cart, value);
        }
    }

    fn save_vrc24(&self, w: &mut StateWriter) {
        w.write_bytes(&self.vrc24.prg);
        for bank in self.vrc24.chr {
            w.write_u16(bank);
        }
        w.write_u8(self.vrc24.mirroring);
        w.write_u8(self.vrc24.misc);
        w.write_bool(self.vrc24.is_vrc4);
        w.write_u16(self.vrc24.pin_a0);
        w.write_u16(self.vrc24.pin_a1);
        w.write_bool(self.vrc24.use_repeat);
        w.write_u8(self.vrc24.latch);
        w.write_u8(self.vrc24.mode);
        w.write_u8(self.vrc24.count);
        w.write_i16(self.vrc24.cycles);
        w.write_u8(self.vrc24.pins);
        w.write_bool(self.vrc24.irq_asserted);
    }

    fn load_vrc24(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        r.read_into(&mut self.vrc24.prg)?;
        for bank in &mut self.vrc24.chr {
            *bank = r.read_u16()?;
        }
        self.vrc24.mirroring = r.read_u8()?;
        self.vrc24.misc = r.read_u8()?;
        self.vrc24.is_vrc4 = r.read_bool()?;
        self.vrc24.pin_a0 = r.read_u16()?;
        self.vrc24.pin_a1 = r.read_u16()?;
        self.vrc24.use_repeat = r.read_bool()?;
        self.vrc24.latch = r.read_u8()?;
        self.vrc24.mode = r.read_u8()?;
        self.vrc24.count = r.read_u8()?;
        self.vrc24.cycles = r.read_i16()?;
        self.vrc24.pins = r.read_u8()?;
        self.vrc24.irq_asserted = r.read_bool()?;
        Ok(())
    }
}

impl Mapper for Mapper556 {
    crate::mappers::private_ram!(wram);

    fn irq_line(&self) -> bool {
        self.core.irq_asserted || self.vrc24.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        self.vrc4_cycle_hook
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.exp = [0, 0, 0x0F, 0, 0];
        self.apply_mode(cart, true);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.exp = [0, 0, 0x0F, 0, 0];
        self.apply_mode(cart, true);
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
        self.vrc24.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            ctx.open_bus
        } else if addr < 0x8000 {
            self.read_low(cart, addr)
        } else {
            self.core.read_prg(cart, addr)
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write_exp(cart, addr, value);
        } else if addr < 0x8000 {
            self.write_low(cart, addr, value);
        } else {
            self.write_rom(cart, addr, value);
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_exp(cart, addr, value);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.vrc4_cycle_hook {
            self.vrc24.tick();
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            if self.kick_master && ctx.scanline == 238 {
                self.core.clock_irq_counter();
            }
            self.core.clock_irq_counter();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bytes(&self.exp);
        self.save_vrc24(w);
        w.write_bool(self.vrc4_cycle_hook);
        w.write_bool(self.kick_master);
        w.write_sized_bytes(&self.wram);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.core.load(cart, r)?;
        r.read_into(&mut self.exp)?;
        self.load_vrc24(r)?;
        self.vrc4_cycle_hook = r.read_bool()?;
        self.kick_master = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        Ok(())
    }
}
