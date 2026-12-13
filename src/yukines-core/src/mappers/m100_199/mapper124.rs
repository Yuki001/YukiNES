//! Mapper 124 — Super Game Mega Type III pirate arcade board.
//!
//! The board has four
//! switchable modes (UNROM, AMROM, MMC1, MMC3) selected through `$5000`.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const MODE_UNROM: u8 = 0;
const MODE_AMROM: u8 = 1;
const MODE_MMC1: u8 = 2;
const MODE_MMC3: u8 = 3;

fn positive_modulo(value: i32, divisor: i32) -> i32 {
    let d = i32::max(1, divisor);
    let result = value % d;
    if result < 0 {
        result + d
    } else {
        result
    }
}

/// Mapper 124.
pub struct Mapper124 {
    reg: [u8; 2],
    ex_ram: Vec<u8>,
    chr_ram: Vec<u8>,
    mmc1_reg: [u8; 4],
    mmc3_reg: [u8; 8],
    mode: u8,
    latch: u8,
    dip: u8,
    audio_enable: u8,
    mmc1_buffer: u8,
    mmc1_shift: u8,
    last_mmc1_write_cycle: i64,
    mmc3_select: u8,
    mmc3_mirror: u8,
    irq_latch: u8,
    irq_counter: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_asserted: bool,
    ppu_cycle: i64,
    last_a12_high_cycle: i64,
}

impl Mapper124 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper124 {
        let mut board = Mapper124 {
            reg: [0; 2],
            ex_ram: vec![0u8; 4096],
            chr_ram: vec![0u8; 8192],
            mmc1_reg: [0; 4],
            mmc3_reg: [0; 8],
            mode: 0,
            latch: 0,
            dip: 0,
            audio_enable: 0,
            mmc1_buffer: 0,
            mmc1_shift: 0,
            last_mmc1_write_cycle: -2,
            mmc3_select: 0,
            mmc3_mirror: 0,
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_asserted: false,
            ppu_cycle: 0,
            last_a12_high_cycle: -16,
        };
        board.power_on(cart);
        board
    }

    fn prg_base8(&self) -> i32 {
        i32::from(self.reg[1] << 4) & 0x1F0
    }

    fn chr_base1(&self) -> i32 {
        i32::from(self.reg[0] << 7) & 0x780
    }

    fn read_prg8(&self, cart: &CartData, bank: i32, offset: u16) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 8192);
        let index = (positive_modulo(bank, banks) * 8192) as usize | usize::from(offset & 0x1FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn read_prg4(&self, cart: &CartData, bank: i32, offset: u16) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 4096);
        let index = (positive_modulo(bank, banks) * 4096) as usize | usize::from(offset & 0x0FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn read_prg16(&self, cart: &CartData, bank: i32, addr: u16) -> u8 {
        self.read_prg8(cart, bank * 2 + i32::from((addr >> 13) & 1), addr)
    }

    fn read_prg32(&self, cart: &CartData, bank: i32, addr: u16) -> u8 {
        self.read_prg8(cart, bank * 4 + i32::from((addr >> 13) & 3), addr)
    }

    fn read_mmc1_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = i32::from(addr >= 0xC000);
        let control = i32::from(self.mmc1_reg[0]);
        let bank = i32::from(self.mmc1_reg[3]);
        let value = if (control & 0x08) != 0 {
            if (control & 0x04) != 0 {
                bank | (slot * 0x0F)
            } else {
                bank & (slot * 0x0F)
            }
        } else {
            (bank & !1) | slot
        };
        self.read_prg16(cart, (self.prg_base8() >> 1) | (value & 7), addr)
    }

    fn read_mmc3_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let slot = (addr - 0x8000) >> 13;
        let value = match slot {
            0 => {
                if (self.mmc3_select & 0x40) == 0 {
                    i32::from(self.mmc3_reg[6])
                } else {
                    0xFE
                }
            }
            1 => i32::from(self.mmc3_reg[7]),
            2 => {
                if (self.mmc3_select & 0x40) == 0 {
                    0xFE
                } else {
                    i32::from(self.mmc3_reg[6])
                }
            }
            _ => 0xFF,
        };
        let mask = if (self.reg[1] & 0x20) != 0 {
            0x0F
        } else {
            0x1F
        };
        self.read_prg8(cart, self.prg_base8() | (value & mask), addr)
    }

    fn reset_mmc1_shift(&mut self, cart: &mut CartData) {
        self.mmc1_reg[0] |= 0x0C;
        self.mmc1_buffer = 0;
        self.mmc1_shift = 0;
        self.apply_mirroring(cart);
    }

    fn write_mmc1(&mut self, cart: &mut CartData, addr: u16, value: u8, cpu_cycle: i64) {
        // MMC1 ignores the second write of an RMW instruction because it
        // arrives on the immediately following CPU cycle.
        let cycle = if cpu_cycle != 0 {
            cpu_cycle
        } else {
            self.last_mmc1_write_cycle + 2
        };
        if cycle - self.last_mmc1_write_cycle < 2 {
            return;
        }
        self.last_mmc1_write_cycle = cycle;

        if (value & 0x80) != 0 {
            self.reset_mmc1_shift(cart);
            return;
        }
        self.mmc1_buffer |= (value & 1) << self.mmc1_shift;
        self.mmc1_shift += 1;
        if self.mmc1_shift != 5 {
            return;
        }
        self.mmc1_reg[usize::from((addr >> 13) & 3)] = self.mmc1_buffer;
        self.mmc1_buffer = 0;
        self.mmc1_shift = 0;
        self.apply_mirroring(cart);
    }

    fn write_mmc3(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => self.mmc3_select = value,
            0x8001 => self.mmc3_reg[usize::from(self.mmc3_select & 7)] = value,
            0xA000 => {
                self.mmc3_mirror = value;
                self.apply_mirroring(cart);
            }
            0xC000 => self.irq_latch = value,
            0xC001 => self.irq_reload = true,
            0xE000 => {
                self.irq_enabled = false;
                self.irq_asserted = false;
            }
            _ => self.irq_enabled = true, // 0xE001
        }
    }

    fn mmc1_chr_bank(&self, addr: u16) -> i32 {
        let half = i32::from(addr >> 12);
        let value = if (self.mmc1_reg[0] & 0x10) != 0 {
            i32::from(self.mmc1_reg[1 + half as usize])
        } else {
            (i32::from(self.mmc1_reg[1]) & !1) | half
        };
        let bank4 = (self.chr_base1() >> 2) | (value & 0x1F);
        bank4 * 4 + i32::from((addr >> 10) & 3)
    }

    fn mmc3_chr_bank(&self, addr: u16) -> i32 {
        let slot = i32::from(addr >> 10);
        let physical = if (self.mmc3_select & 0x80) != 0 {
            4 ^ slot
        } else {
            slot
        };
        let value = if physical < 4 {
            (i32::from(self.mmc3_reg[(physical >> 1) as usize]) & !1) | (physical & 1)
        } else {
            i32::from(self.mmc3_reg[(physical - 2) as usize])
        };
        let mask = if (self.reg[0] & 0x40) != 0 {
            0x7F
        } else {
            0xFF
        };
        self.chr_base1() | (value & mask)
    }

    fn apply_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = match self.mode {
            MODE_UNROM => Mirroring::Vertical,
            MODE_AMROM => {
                if (self.latch & 0x10) != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                }
            }
            MODE_MMC1 => match self.mmc1_reg[0] & 3 {
                0 => Mirroring::SingleLow,
                1 => Mirroring::SingleHigh,
                2 => Mirroring::Vertical,
                _ => Mirroring::Horizontal,
            },
            _ => {
                if (self.mmc3_mirror & 1) != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                }
            }
        };
    }
}

impl Mapper for Mapper124 {
    crate::mappers::private_ram!(chr_ram);

    fn handles_cpu_ram_window(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn irq_line(&self) -> bool {
        self.mode == MODE_MMC3 && self.irq_asserted && self.irq_enabled
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.ex_ram.fill(0);
        self.reg = [0; 2];
        self.mmc1_reg = [0x0C, 0, 0, 0];
        self.mmc3_reg = [0, 2, 4, 5, 6, 7, 0, 1];
        self.mode = 0;
        self.latch = 0;
        self.dip = 0;
        self.audio_enable = 0;
        self.mmc1_buffer = 0;
        self.mmc1_shift = 0;
        self.mmc3_select = 0;
        self.mmc3_mirror = 0;
        self.last_mmc1_write_cycle = -2;
        self.irq_latch = 0;
        self.irq_counter = 0;
        self.irq_reload = false;
        self.irq_enabled = false;
        self.irq_asserted = false;
        self.apply_mirroring(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.dip = self.dip.wrapping_add(1);
        self.apply_mirroring(cart);
    }

    fn cpu_read_ram_window(&mut self, _cart: &CartData, addr: u16) -> u8 {
        self.ex_ram[usize::from(addr & 0x0FFF)]
    }

    fn cpu_write_ram_window(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = usize::from(addr & 0x0FFF);
        self.ex_ram[index] = value;
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4F00..=0x4FFF).contains(&addr) {
            return if (addr & 0x0F) == 0x0F {
                (if ctx.vs_coin { 0x80 } else { 0 }) | (self.dip & 0x7F)
            } else {
                0xFF
            };
        }
        if (0x5000..=0x5FFF).contains(&addr) {
            return self.read_prg4(cart, 0x385, addr);
        }
        0xFF
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !(0x5000..=0x5FFF).contains(&addr) {
            return;
        }
        if (addr & 0x10) != 0 {
            self.audio_enable = value;
            return;
        }

        let previous_mode = self.mode;
        self.reg[usize::from(addr & 1)] = value;
        self.mode = (self.reg[0] >> 4) & 3;
        if previous_mode != MODE_MMC1 && self.mode == MODE_MMC1 {
            self.reset_mmc1_shift(cart);
        }
        self.apply_mirroring(cart);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.reg[1] & 0x20) != 0 {
            return self.read_prg8(cart, 0x386 >> 1, addr);
        }
        cart.wram[usize::from(addr & 0x1FFF)]
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        cart.wram[index] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.reg[1] & 0x80) == 0 {
            return self.read_prg32(cart, 0x388 >> 3, addr);
        }

        match self.mode {
            MODE_UNROM => {
                if addr < 0xC000 {
                    self.read_prg16(cart, (self.prg_base8() >> 1) | i32::from(self.latch & 7), addr)
                } else {
                    self.read_prg16(cart, (self.prg_base8() >> 1) | 7, addr)
                }
            }
            MODE_AMROM => {
                self.read_prg32(cart, (self.prg_base8() >> 2) | i32::from(self.latch & 7), addr)
            }
            MODE_MMC1 => self.read_mmc1_prg(cart, addr),
            _ => self.read_mmc3_prg(cart, addr),
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.reg[1] & 0x80) == 0 {
            return self.read_prg32(cart, 0x388 >> 3, addr);
        }
        match self.mode {
            MODE_UNROM => {
                if addr < 0xC000 {
                    self.read_prg16(cart, (self.prg_base8() >> 1) | i32::from(self.latch & 7), addr)
                } else {
                    self.read_prg16(cart, (self.prg_base8() >> 1) | 7, addr)
                }
            }
            MODE_AMROM => {
                self.read_prg32(cart, (self.prg_base8() >> 2) | i32::from(self.latch & 7), addr)
            }
            MODE_MMC1 => self.read_mmc1_prg(cart, addr),
            _ => self.read_mmc3_prg(cart, addr),
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        match self.mode {
            MODE_UNROM | MODE_AMROM => {
                self.latch = value;
                self.apply_mirroring(cart);
            }
            MODE_MMC1 => self.write_mmc1(cart, addr, value, ctx.cpu_cycle),
            _ => self.write_mmc3(cart, addr, value),
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if (self.reg[1] & 0x40) == 0 {
            return self.chr_ram[usize::from(addr)];
        }

        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = match self.mode {
            MODE_MMC1 => self.mmc1_chr_bank(addr),
            MODE_MMC3 => self.mmc3_chr_bank(addr),
            _ => i32::from(addr >> 10),
        };
        let index = (positive_modulo(bank, banks) * 1024) as usize | usize::from(addr & 0x3FF);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let _ = &cart;
        let addr = addr & 0x1FFF;
        if (self.reg[1] & 0x40) == 0 {
            self.chr_ram[usize::from(addr)] = value;
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        self.ppu_cycle += 1;
        if self.mode != MODE_MMC3 || (addr_bus & 0x1000) == 0 {
            return;
        }
        if self.ppu_cycle - self.last_a12_high_cycle >= 16 {
            let old = self.irq_counter;
            let reload = self.irq_reload;
            if old == 0 || reload {
                self.irq_counter = self.irq_latch;
                self.irq_reload = false;
            } else {
                self.irq_counter -= 1;
            }
            if self.irq_counter == 0 && (old != 0 || reload) && self.irq_enabled {
                self.irq_asserted = true;
            }
        }
        self.last_a12_high_cycle = self.ppu_cycle;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.reg);
        w.write_bytes(&self.ex_ram);
        w.write_bytes(&self.chr_ram);
        w.write_bytes(&self.mmc1_reg);
        w.write_bytes(&self.mmc3_reg);
        w.write_u8(self.mode);
        w.write_u8(self.latch);
        w.write_u8(self.dip);
        w.write_u8(self.audio_enable);
        w.write_u8(self.mmc1_buffer);
        w.write_u8(self.mmc1_shift);
        w.write_i64(self.last_mmc1_write_cycle);
        w.write_u8(self.mmc3_select);
        w.write_u8(self.mmc3_mirror);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_counter);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_i64(self.ppu_cycle);
        w.write_i64(self.last_a12_high_cycle);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.ex_ram)?;
        r.read_into(&mut self.chr_ram)?;
        r.read_into(&mut self.mmc1_reg)?;
        r.read_into(&mut self.mmc3_reg)?;
        self.mode = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.dip = r.read_u8()?;
        self.audio_enable = r.read_u8()?;
        self.mmc1_buffer = r.read_u8()?;
        self.mmc1_shift = r.read_u8()?;
        self.last_mmc1_write_cycle = r.read_i64()?;
        self.mmc3_select = r.read_u8()?;
        self.mmc3_mirror = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_counter = r.read_u8()?;
        self.irq_reload = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        self.ppu_cycle = r.read_i64()?;
        self.last_a12_high_cycle = r.read_i64()?;
        self.apply_mirroring(cart);
        Ok(())
    }
}
