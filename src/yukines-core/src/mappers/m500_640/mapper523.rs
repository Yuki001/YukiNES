//! Mapper 523 — Jncota KT-xxx (`fk23c.c`).
//!
//! Split out of `mappers/nes2_w5c.rs`; the FK23C ASIC replaces the MMC3 register
//! file with its own twelve 1 KiB CHR banks and four 8 KiB PRG banks, turns 1 KiB
//! CHR banks into 2 KiB windows, keeps the header mirroring (hard-wired
//! nametables), and gates the `$6000` WRAM window on `$A001` D7 while leaving the
//! previous window in place when it clears.

use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::{ChrSrc, LowMap, Nes2Mmc3Core, MMC3_TYPE_SHARP};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 523.
pub struct Mapper523 {
    /// Window/IRQ state: FK23C keeps its own register file, but the PRG/CHR
    /// window table, `$6000` mapping and rev-B scanline counter are shared.
    core: Nes2Mmc3Core,
    /// `fk23_regs[8]`.
    fk_regs: [u8; 8],
    /// `mmc3_regs[12]`.
    fk_mmc3: [u8; 12],
    /// `latch` — data latch written by every `$8000-$FFFF` write.
    fk_latch: u8,
    /// `dipswitch`.
    fk_dip: u8,
    /// `mmc3_ctrl`.
    fk_ctrl: u8,
    /// `mmc3_mirr` (unused by the Jncota wiring, kept for the state).
    fk_mirr: u8,
    /// `mmc3_wram`.
    fk_wram: u8,
    /// `after_power` — DIP-switch detection heuristic.
    fk_after_power: bool,
    /// `dipsw_enable` — advance the DIP mask on every soft reset.
    fk_dipsw_enable: bool,
    /// Board WRAM (`Mapper523_Init`'s 8 KiB).
    wram: Vec<u8>,
    nvram_len: usize,
}

impl Mapper523 {
    /// Creates the board and powers it up.
    pub fn new(cart: &mut CartData) -> Mapper523 {
        let mut board = Mapper523 {
            core: Nes2Mmc3Core::new(MMC3_TYPE_SHARP, cart.mirroring),
            fk_regs: [0; 8],
            fk_mmc3: [0; 12],
            fk_latch: 0,
            fk_dip: 0,
            fk_ctrl: 0,
            fk_mirr: 0,
            fk_wram: 0,
            fk_after_power: false,
            fk_dipsw_enable: false,
            nvram_len: if cart.nes2 {
                cart.prg_ram_save_size
            } else if cart.battery {
                8192
            } else {
                0
            },
            wram: vec![0u8; 8192],
        };
        Mapper::power_on(&mut board, cart);
        board
    }

    /// `Power`: the Jncota wiring never probes for a DIP switch.
    fn power(&mut self, cart: &mut CartData) {
        self.fk_after_power = false;
        self.fk_dipsw_enable = false;
        self.clear(cart);
    }

    /// `Reset`: the DIP mask advances and the outer latch survives.
    fn reset_board(&mut self, cart: &mut CartData) {
        if self.fk_dipsw_enable {
            self.fk_dip = (self.fk_dip + 1) & 7;
        }
        self.clear(cart);
    }

    /// Register file reset shared by `Power` and `Reset`.
    fn clear(&mut self, cart: &mut CartData) {
        self.fk_regs = [0; 8];
        self.fk_regs[1] = 0xFF;
        self.fk_mmc3 = [0, 2, 4, 5, 6, 7, 0, 1, 0xFE, 0xFF, 0xFF, 0xFF];
        self.fk_wram = 0x80;
        self.fk_ctrl = 0;
        self.fk_mirr = 0;
        self.core.irq_count = 0;
        self.core.irq_latch = 0;
        self.core.irq_enabled = false;
        self.sync(cart);
    }

    /// `PRG_MODE`.
    fn prg_mode(&self) -> u8 {
        self.fk_regs[0] & 0x07
    }

    /// `MMC3_EXTENDED`.
    fn extended(&self) -> bool {
        (self.fk_regs[3] & 0x02) != 0
    }

    /// `CHR_8K_MODE`.
    fn chr_8k(&self) -> bool {
        (self.fk_regs[0] & 0x40) != 0
    }

    /// `cwrap` of the FK23C driver: the Jncota board turns 1 KiB banks into
    /// 2 KiB windows below `$1000`.
    fn cwrap(&mut self, addr: u16, value: i32) {
        if (addr & 0x0400) == 0 {
            let slot = (((addr >> 10) & 7) as usize).min(6);
            self.core.chr1k[slot] = ChrSrc::Chip(value * 2);
            self.core.chr1k[slot + 1] = ChrSrc::Chip(value * 2 + 1);
        }
    }

    /// `SyncCHR`.
    fn sync_chr(&mut self) {
        let outer = i32::from(self.fk_regs[2]);
        if self.chr_8k() {
            let cnrom = (self.fk_regs[0] & 0x20) == 0;
            let mask = if cnrom {
                if (self.fk_regs[0] & 0x10) != 0 {
                    0x01
                } else {
                    0x03
                }
            } else {
                0x00
            };
            let bank = ((outer & !mask) | (i32::from(self.fk_latch) & mask)) << 3;
            for slot in 0..8u16 {
                self.cwrap(slot << 10, bank + i32::from(slot));
            }
        } else {
            let cbase: u16 = if (self.fk_ctrl & 0x80) != 0 {
                0x1000
            } else {
                0
            };
            let mask = if (self.fk_regs[0] & 0x10) != 0 {
                0x7F
            } else {
                0xFF
            };
            let outer = (outer << 3) & !mask;
            let regs = self.fk_mmc3;
            if self.extended() {
                self.cwrap(cbase, (i32::from(regs[0]) & mask) | outer);
                self.cwrap(cbase ^ 0x0400, (i32::from(regs[10]) & mask) | outer);
                self.cwrap(cbase ^ 0x0800, (i32::from(regs[1]) & mask) | outer);
                self.cwrap(cbase ^ 0x0C00, (i32::from(regs[11]) & mask) | outer);
                self.cwrap(cbase ^ 0x1000, (i32::from(regs[2]) & mask) | outer);
                self.cwrap(cbase ^ 0x1400, (i32::from(regs[3]) & mask) | outer);
                self.cwrap(cbase ^ 0x1800, (i32::from(regs[4]) & mask) | outer);
                self.cwrap(cbase ^ 0x1C00, (i32::from(regs[5]) & mask) | outer);
            } else {
                self.cwrap(cbase, ((i32::from(regs[0]) & 0xFE) & mask) | outer);
                self.cwrap(cbase ^ 0x0400, ((i32::from(regs[0]) | 0x01) & mask) | outer);
                self.cwrap(cbase ^ 0x0800, ((i32::from(regs[1]) & 0xFE) & mask) | outer);
                self.cwrap(cbase ^ 0x0C00, ((i32::from(regs[1]) | 0x01) & mask) | outer);
                self.cwrap(cbase ^ 0x1000, (i32::from(regs[2]) & mask) | outer);
                self.cwrap(cbase ^ 0x1400, (i32::from(regs[3]) & mask) | outer);
                self.cwrap(cbase ^ 0x1800, (i32::from(regs[4]) & mask) | outer);
                self.cwrap(cbase ^ 0x1C00, (i32::from(regs[5]) & mask) | outer);
            }
        }
    }

    /// `SyncPRG`.
    fn sync_prg(&mut self) {
        let mut mask: i32 = 0x3F >> self.prg_mode();
        if self.prg_mode() == 0 && self.extended() {
            mask = 0xFF;
        }
        let base = i32::from(self.fk_regs[1]) & 0x7F;
        let regs = self.fk_mmc3;
        match self.prg_mode() {
            0..=2 => {
                let cbase: u16 = if (self.fk_ctrl & 0x40) != 0 {
                    0x4000
                } else {
                    0
                };
                let base8 = (base << 1) & !mask;
                if self.extended() {
                    self.core
                        .set_prg8(0x8000 ^ cbase, (i32::from(regs[6]) & mask) | base8);
                    self.core
                        .set_prg8(0xA000, (i32::from(regs[7]) & mask) | base8);
                    self.core
                        .set_prg8(0xC000 ^ cbase, (i32::from(regs[8]) & mask) | base8);
                    self.core
                        .set_prg8(0xE000, (i32::from(regs[9]) & mask) | base8);
                } else {
                    self.core
                        .set_prg8(0x8000 ^ cbase, (i32::from(regs[6]) & mask) | base8);
                    self.core
                        .set_prg8(0xA000, (i32::from(regs[7]) & mask) | base8);
                    self.core.set_prg8(0xC000 ^ cbase, (0xFE & mask) | base8);
                    self.core.set_prg8(0xE000, (0xFF & mask) | base8);
                }
            }
            3 => {
                self.core.set_prg16(0x8000, base);
                self.core.set_prg16(0xC000, base);
            }
            4 => self.core.set_prg32(base >> 1),
            5 => {
                self.core
                    .set_prg16(0x8000, (i32::from(self.fk_latch) & 0x07) | (base & !0x07));
                self.core.set_prg16(0xC000, 0x07 | base);
            }
            _ => {}
        }
    }

    /// `SyncWRAM`: `setprg8r` is only issued while the WRAM window is enabled,
    /// so clearing `$A001` D7 leaves the previous mapping in place.
    fn sync_wram(&mut self) {
        if (self.fk_wram & 0x80) != 0 && !self.wram.is_empty() {
            self.core.low = LowMap::Wram(0);
        }
    }

    /// `Sync`: `SyncMIR` is a no-op on the Jncota board (hard-wired mirroring).
    fn sync(&mut self, _cart: &mut CartData) {
        self.sync_prg();
        self.sync_chr();
        self.sync_wram();
    }

    fn wram_read(&self, page: i32, addr: u16) -> u8 {
        let banks = (self.wram.len() / 8192).max(1) as i32;
        let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
        self.wram.get(index).copied().unwrap_or(0)
    }

    fn wram_write(&mut self, page: i32, addr: u16, value: u8) {
        let banks = (self.wram.len() / 8192).max(1) as i32;
        let index = (page & (banks - 1)) as usize * 8192 + usize::from(addr & 0x1FFF);
        if let Some(cell) = self.wram.get_mut(index) {
            *cell = value;
        }
    }

    /// The plain `CartBR` handler of the FK23C power-on wiring.
    fn read_low(&self, cart: &CartData, addr: u16) -> u8 {
        match self.core.low {
            LowMap::Prg(bank) => cart.read_prg_bank(bank, 8192, usize::from(addr & 0x1FFF)),
            LowMap::Wram(page) => self.wram_read(page, addr),
            LowMap::Nothing => 0,
        }
    }

    /// The plain `CartBW` handler of the FK23C power-on wiring.
    fn write_low(&mut self, addr: u16, value: u8) {
        if let LowMap::Wram(page) = self.core.low {
            self.wram_write(page, addr, value);
        }
    }

    /// `Write5000`.
    fn write5000(&mut self, addr: u16, value: u8) {
        if !(0x5000..0x6000).contains(&addr) {
            return;
        }
        if self.fk_after_power && addr > 0x5010 && addr != 0x5FF3 {
            self.fk_after_power = false;
            self.fk_dipsw_enable = addr >= 0x5020;
        }
        if (addr & (0x10u16 << self.fk_dip)) != 0 {
            let index = (addr & 3) as usize;
            self.fk_regs[index] = value;
            self.sync_prg();
            self.sync_chr();
        }
    }

    /// `Write8000`.
    fn write8000(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        self.fk_latch = value;
        if self.chr_8k() && (self.fk_regs[0] & 0x20) == 0 {
            self.sync_chr();
        }
        if self.prg_mode() == 5 {
            self.sync_prg();
        }
        match addr & 0xE001 {
            0x8000 => {
                if (addr & 2) != 0 {
                    return;
                }
                let old_ctrl = self.fk_ctrl;
                self.fk_ctrl = value;
                if (self.fk_ctrl & 0x40) != (old_ctrl & 0x40) {
                    self.sync_prg();
                }
                if (self.fk_ctrl & 0x80) != (old_ctrl & 0x80) {
                    self.sync_chr();
                }
            }
            0x8001 => {
                if (addr & 2) != 0 {
                    return;
                }
                let ctrl_mask = if self.extended() { 0x0F } else { 0x07 };
                let index = (self.fk_ctrl & ctrl_mask) as usize;
                if index < 12 {
                    self.fk_mmc3[index] = value;
                    if (6..10).contains(&index) {
                        self.sync_prg();
                    } else {
                        self.sync_chr();
                    }
                }
            }
            0xA000 => self.fk_mirr = value,
            0xA001 => {
                self.fk_wram = if (value & 0x20) == 0 {
                    value & 0xC0
                } else {
                    value
                };
                self.sync(cart);
            }
            0xC000 => self.core.irq_latch = value,
            0xC001 => self.core.irq_reload = true,
            0xE000 => {
                self.core.irq_asserted = false;
                self.core.irq_enabled = false;
            }
            0xE001 => self.core.irq_enabled = true,
            _ => {}
        }
    }

    fn save(&self, w: &mut StateWriter) {
        self.core.save(w);
        w.write_bytes(&self.fk_regs);
        w.write_bytes(&self.fk_mmc3);
        w.write_u8(self.fk_latch);
        w.write_u8(self.fk_dip);
        w.write_u8(self.fk_ctrl);
        w.write_u8(self.fk_mirr);
        w.write_u8(self.fk_wram);
        w.write_bool(self.fk_after_power);
        w.write_bool(self.fk_dipsw_enable);
        w.write_sized_bytes(&self.wram);
    }

    fn load(&mut self, cart: &mut CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.core.load(cart, r)?;
        r.read_into(&mut self.fk_regs)?;
        r.read_into(&mut self.fk_mmc3)?;
        self.fk_latch = r.read_u8()?;
        self.fk_dip = r.read_u8()?;
        self.fk_ctrl = r.read_u8()?;
        self.fk_mirr = r.read_u8()?;
        self.fk_wram = r.read_u8()?;
        self.fk_after_power = r.read_bool()?;
        self.fk_dipsw_enable = r.read_bool()?;
        self.wram = r.read_sized_bytes()?.to_vec();
        Ok(())
    }
}

impl Mapper for Mapper523 {
    fn irq_line(&self) -> bool {
        self.core.irq_asserted
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        let saved = self.nvram_len.min(self.wram.len());
        self.wram[saved..].fill(0);
        self.power(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reset_board(cart);
    }

    fn set_dip_switch(&mut self, cart: &mut CartData, value: u8) -> bool {
        self.fk_dip = value & 7;
        self.sync(cart);
        true
    }

    fn clear_irq_line(&mut self) {
        self.core.irq_asserted = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return ctx.open_bus;
        }
        if addr < 0x8000 {
            return self.read_low(cart, addr);
        }
        self.core.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.write5000(addr, value);
            return;
        }
        if addr < 0x8000 {
            self.write_low(addr, value);
            return;
        }
        self.write8000(cart, addr, value);
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write5000(addr, value);
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_low(cart, addr)
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_low(addr, value);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.core.read_chr(cart, &[], addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        self.core.write_chr(cart, &mut [], addr, value);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if ctx.rendered_hblank() {
            self.core.clock_irq_counter();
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
        self.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.load(cart, r)
    }
}
