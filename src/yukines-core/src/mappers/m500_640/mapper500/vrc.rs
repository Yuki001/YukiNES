//! VRC pin routing and board variants selected by the hybrid menu.

use super::selection::{Group, Kind};
use crate::audio::AudioChannel;
use crate::error::EmuResult;
use crate::mappers::common::nes2_mmc3::mirror_from_a000;
use crate::mappers::common::nes2_vrc24::Nes2Vrc24Core;
use crate::mappers::families::vrc6::MapperVrc6;
use crate::mappers::m000_099::{mapper073::MapperVrc3, mapper085::MapperVrc7};
use crate::mappers::{CpuBusCtx, Mapper};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

pub(super) enum Vrc {
    Vrc1([u8; 8]),
    Vrc24(Nes2Vrc24Core),
    Vrc3(MapperVrc3),
    Vrc6(Box<MapperVrc6>),
    Vrc7 {
        chip: Box<MapperVrc7>,
        wram: bool,
        cycle_mode: bool,
    },
}

impl Vrc {
    pub(super) fn new(cart: &mut CartData, g: Group) -> Self {
        match g.kind {
            Kind::Vrc1 => Self::Vrc1([0, 0, 2, 0, 0, 0, 2, 0]),
            Kind::Vrc2 | Kind::Vrc4 => Self::Vrc24(Nes2Vrc24Core::new(
                g.kind == Kind::Vrc4,
                g.profile == 0,
                1 << (g.pins & 15),
                1 << (g.pins >> 4),
            )),
            Kind::Vrc3 => Self::Vrc3(MapperVrc3::new(cart)),
            Kind::Vrc6 => {
                let mut v = MapperVrc6::create24(cart);
                v.write_prg(cart, 0xC000, 0xFE);
                v.write_prg(cart, 0xB003, 0);
                Self::Vrc6(Box::new(v))
            }
            Kind::Vrc7 => {
                let mut chip = Box::new(MapperVrc7::new(cart));
                chip.cpu_write(cart, 0x8010, 1, &CpuBusCtx::default());
                chip.cpu_write(cart, 0x9000, 0xFE, &CpuBusCtx::default());
                Self::Vrc7 {
                    chip,
                    wram: false,
                    cycle_mode: false,
                }
            }
            _ => unreachable!("invalid VRC selector"),
        }
    }

    pub(super) fn prg(&self, slot: u8) -> i32 {
        let i = usize::from(slot);
        match self {
            Self::Vrc1(r) => {
                if i == 3 {
                    255
                } else {
                    i32::from(r[i * 2])
                }
            }
            Self::Vrc24(v) => v.vrc_prg_bank(slot),
            Self::Vrc3(v) => {
                if i < 2 {
                    i32::from(v.switchable_bank()) * 2 + i32::from(slot)
                } else {
                    0xFC + i32::from(slot)
                }
            }
            Self::Vrc6(v) => v.bank_outputs().0[i],
            Self::Vrc7 { chip, .. } => {
                i32::from(chip.bank_outputs().0.get(i).copied().unwrap_or(255))
            }
        }
    }

    pub(super) fn chr(&self, g: Group, slot: u8) -> i32 {
        let i = usize::from(slot);
        match self {
            Self::Vrc1(r) if !g.chr_ram => {
                let half = i >> 2;
                let page = (r[6 + half] & 15) | ((r[1] << (3 - half)) & 16);
                i32::from(page) * 4 + i32::from(slot & 3)
            }
            Self::Vrc1(_) | Self::Vrc3(_) => i32::from(slot),
            Self::Vrc24(v) => v.vrc_chr_bank(slot) >> u32::from(!v.is_vrc4 && g.profile == 0),
            Self::Vrc6(v) => i32::from(v.bank_outputs().1[i]),
            Self::Vrc7 { chip, .. } => i32::from(chip.bank_outputs().1[i]),
        }
    }

    pub(super) fn sync_mirror(&self, cart: &mut CartData, g: Group) {
        match self {
            Self::Vrc1(r) => cart.mirroring = mirror_from_a000(r[1]),
            Self::Vrc24(v) => v.sync_mirror(cart),
            Self::Vrc3(_) => cart.mirroring = mirror_from_a000(g.pins),
            Self::Vrc6(v) => {
                cart.mirroring = match (v.bank_outputs().2 >> 2) & 3 {
                    0 => Mirroring::Vertical,
                    1 => Mirroring::Horizontal,
                    2 => Mirroring::SingleLow,
                    _ => Mirroring::SingleHigh,
                }
            }
            Self::Vrc7 { .. } => {} // The chip owns its mirroring register.
        }
    }

    pub(super) fn wram_enabled(&self, size: usize, addr: u16) -> bool {
        match self {
            Self::Vrc24(v) if size == 2048 => addr < 0x7000 && v.misc & 1 != 0,
            Self::Vrc6(v) => v.bank_outputs().2 & 128 != 0,
            Self::Vrc7 { wram, .. } => *wram,
            _ => true,
        }
    }

    pub(super) fn write(
        &mut self,
        cart: &mut CartData,
        g: Group,
        addr: u16,
        value: u8,
        ctx: &CpuBusCtx,
    ) -> bool {
        let high = addr & 0xF000;
        match self {
            Self::Vrc1(r) => r[usize::from((addr >> 12) & 7)] = value,
            Self::Vrc24(v) => return v.write_reg(addr, value),
            Self::Vrc3(v) => {
                if high != 0xE000 {
                    v.cpu_write(cart, addr, value, ctx);
                }
                return high == 0xF000;
            }
            Self::Vrc6(v) => {
                let a0 = (addr >> (g.pins & 15)) & 1;
                let a1 = (addr >> (g.pins >> 4)) & 1;
                v.write_prg(cart, high | (a1 << 1) | a0, value);
            }
            Self::Vrc7 {
                chip,
                wram,
                cycle_mode,
            } => {
                let index = (addr >> (g.pins & 15)) & 1;
                let mut mapped = high | (index << 4);
                match mapped {
                    0x9010 if g.profile == 0 && addr & 0x10 != 0 => mapped |= addr & 0x20,
                    0x9010 => return false,
                    0xE000 => *wram = value & 128 != 0,
                    0xE010 => {
                        // The hybrid board acknowledges only at $Fxxx.
                        chip.set_irq_latch(value);
                        return false;
                    }
                    0xF000 => *cycle_mode = value & 4 != 0,
                    _ => {}
                }
                chip.cpu_write(cart, mapped, value, ctx);
            }
        }
        true
    }

    pub(super) fn tick(&mut self, cart: &mut CartData, g: Group, ctx: &CpuBusCtx) {
        match self {
            Self::Vrc24(v) => v.tick_vrc4_irq(),
            Self::Vrc3(v) => v.cpu_tick(cart, ctx),
            Self::Vrc6(v) => v.tick_irq(),
            Self::Vrc7 {
                chip, cycle_mode, ..
            } => {
                // The clone profile only counts lines and triggers at 248.
                if g.profile == 2 {
                    chip.clock_irq(false, 248);
                } else {
                    chip.clock_irq(*cycle_mode, 0);
                }
            }
            _ => {}
        }
    }

    pub(super) fn irq_line(&self) -> bool {
        match self {
            Self::Vrc1(_) => false,
            Self::Vrc24(v) => v.irq_asserted,
            Self::Vrc3(v) => v.irq_line(),
            Self::Vrc6(v) => v.irq_line(),
            Self::Vrc7 { chip, .. } => chip.irq_line(),
        }
    }

    pub(super) fn audio_clock(&mut self, machine: Machine, g: Group) {
        match self {
            Self::Vrc6(v) => v.audio_clock(machine),
            Self::Vrc7 { chip, .. } if g.profile == 0 => chip.audio_clock(machine),
            _ => {}
        }
    }

    pub(super) fn level(&self, cart: &CartData, g: Group) -> f32 {
        match self {
            Self::Vrc6(v) => v.expansion_audio_level(cart),
            Self::Vrc7 { chip, .. } if g.profile == 0 => chip.expansion_audio_level(cart),
            _ => 0.0,
        }
    }

    pub(super) fn channel(&self) -> AudioChannel {
        match self {
            Self::Vrc6(_) => AudioChannel::Vrc6,
            Self::Vrc7 { .. } => AudioChannel::Vrc7,
            _ => AudioChannel::Count,
        }
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        match self {
            Self::Vrc1(regs) => w.write_bytes(regs),
            Self::Vrc24(v) => v.save(w),
            Self::Vrc3(v) => v.save_state(w),
            Self::Vrc6(v) => v.save_state(w),
            Self::Vrc7 {
                chip,
                wram,
                cycle_mode,
            } => {
                w.write_bool(*wram);
                w.write_bool(*cycle_mode);
                chip.save_state(w);
            }
        }
    }

    pub(super) fn load(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        version: i32,
    ) -> EmuResult<()> {
        match self {
            Self::Vrc1(regs) => r.read_into(regs),
            Self::Vrc24(v) => v.load(r),
            Self::Vrc3(v) => v.load_state(cart, r, version),
            Self::Vrc6(v) => v.load_state(cart, r, version),
            Self::Vrc7 {
                chip,
                wram,
                cycle_mode,
            } => {
                *wram = r.read_bool()?;
                *cycle_mode = r.read_bool()?;
                chip.load_state(cart, r, version)
            }
        }
    }
}
