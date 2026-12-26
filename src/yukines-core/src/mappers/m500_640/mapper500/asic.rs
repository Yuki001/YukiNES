//! MMC1, MMC3 and selectable-ASIC Yhc boards. The inner chip only
//! supplies the low page bits. The outer group stays fixed during play.

use super::selection::{Group, Kind, Selector};
use super::vrc::Vrc;
use crate::audio::AudioChannel;
use crate::error::{EmuError, EmuResult};
use crate::mappers::common::nes2_latch::single_high_when;
use crate::mappers::common::nes2_mmc1::Nes2Mmc1Core;
use crate::mappers::common::nes2_mmc3::{
    mirror_from_a000, ChrSrc, Nes2Mmc3Core, MMC3_TYPE_NEC, MMC3_TYPE_SHARP,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

enum Chip {
    Discrete(u8),
    Mmc1(Nes2Mmc1Core),
    Mmc3(Nes2Mmc3Core),
    Vrc(Vrc),
}

impl Chip {
    fn new(cart: &mut CartData, g: Group) -> Self {
        match g.kind {
            Kind::Unrom | Kind::Cnrom | Kind::Nrom => Self::Discrete(0),
            Kind::Mmc1 => Self::Mmc1(Nes2Mmc1Core::new(true, g.profile == 1)),
            Kind::Mmc3 | Kind::Txsrom | Kind::Tqrom | Kind::Mapper74 => {
                let revision = if g.profile == 1 {
                    MMC3_TYPE_NEC
                } else {
                    MMC3_TYPE_SHARP
                };
                Self::Mmc3(Nes2Mmc3Core::new(revision, Mirroring::Vertical))
            }
            _ => Self::Vrc(Vrc::new(cart, g)),
        }
    }

    fn prg(&self, g: Group, i: u8) -> i32 {
        let page = match self {
            Self::Discrete(data) if g.kind == Kind::Unrom => {
                if i < 2 {
                    i32::from(*data) * 2 + i32::from(i)
                } else {
                    0xFC + i32::from(i)
                }
            }
            Self::Discrete(_) => i32::from(i),
            Self::Mmc1(m) => {
                // SUROM carries PRG A18 on the first CHR output.
                let high = if g.prg_mask == 63 && g.chr_ram {
                    m.chr_bank(0) & 16
                } else {
                    0
                };
                ((m.prg_bank(i >> 1) | high) << 1) | i32::from(i & 1)
            }
            Self::Mmc3(m) => m.prg_bank(i),
            Self::Vrc(v) => v.prg(i),
        };
        g.prg | (page & g.prg_mask)
    }

    fn chr(&self, g: Group, i: u8) -> ChrSrc {
        let page = match self {
            Self::Discrete(data) if g.kind == Kind::Cnrom => {
                i32::from(*data & 3) * 8 + i32::from(i)
            }
            Self::Discrete(_) => i32::from(i),
            Self::Mmc1(m) => m.chr_bank(i >> 2) * 4 + i32::from(i & 3),
            Self::Mmc3(m) => {
                let b = m.chr_bank(i);
                match g.kind {
                    Kind::Tqrom if b & 0x40 != 0 => return ChrSrc::Ram(b & 7),
                    Kind::Mapper74 if matches!(b, 8 | 9) => return ChrSrc::Ram(b - 8),
                    _ => b,
                }
            }
            Self::Vrc(v) => v.chr(g, i),
        };
        if g.chr_ram {
            ChrSrc::Ram(page & 7)
        } else {
            ChrSrc::Chip(g.chr | (page & g.chr_mask))
        }
    }
}

enum Outer {
    Fixed([u8; 8]),
    Hybrid(Selector),
}

impl Outer {
    fn group(&self, cart: &CartData) -> Group {
        match self {
            Self::Fixed(regs) => Group::fixed(cart.submapper == 4, regs),
            Self::Hybrid(s) => s.active,
        }
    }
}

pub(crate) struct YhcAsic {
    outer: Outer,
    chip: Chip,
    group: Group,
    txs_slot: u8,
    prg: [i32; 4],
    chr: [ChrSrc; 8],
    chr_ram: Vec<u8>,
}

impl YhcAsic {
    pub(crate) fn new(cart: &mut CartData) -> Self {
        let outer = if cart.submapper == 7 {
            cart.wram.resize(65536, 0);
            Outer::Hybrid(Selector::new(true))
        } else {
            Outer::Fixed([0, 0, 4, 0, 0, 0, 0, 0])
        };
        let group = outer.group(cart);
        let mut board = Self {
            outer,
            chip: Chip::new(cart, group),
            group,
            txs_slot: 0,
            prg: [0; 4],
            chr: [ChrSrc::Chip(0); 8],
            chr_ram: vec![0; 8192],
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        let g = self.group;
        self.prg = std::array::from_fn(|i| self.chip.prg(g, i as u8));
        self.chr = std::array::from_fn(|i| self.chip.chr(g, i as u8));
        match &self.chip {
            Chip::Discrete(_) => cart.mirroring = mirror_from_a000(g.pins),
            Chip::Mmc1(m) => m.sync_mirror(cart),
            Chip::Mmc3(m) if g.kind == Kind::Txsrom => {
                cart.mirroring = single_high_when(m.chr_bank(self.txs_slot) & 128 != 0);
            }
            Chip::Mmc3(m) => cart.mirroring = mirror_from_a000(m.a000b),
            Chip::Vrc(v) => v.sync_mirror(cart, g),
        }
    }

    fn activate(&mut self, cart: &mut CartData) {
        self.group = self.outer.group(cart);
        self.chip = Chip::new(cart, self.group);
        self.sync(cart);
    }

    fn write_outer(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let clear = match &mut self.outer {
            Outer::Hybrid(s) => {
                if !(0x4800..=0x4808).contains(&addr) {
                    return;
                }
                let Some(clear) = s.write(cart, addr, value) else {
                    return;
                };
                clear | 1
            }
            Outer::Fixed(r) => {
                if addr < 0x5000 || r[2] & 0x80 != 0 {
                    return;
                }
                let i = usize::from(addr & 7);
                match i {
                    0..=4 => r[i] = value & [0x3F, 0x7F, 0xFF, 0x1F, 0x0F][i],
                    5 => {}
                    6 if cart.submapper == 5 && value < 4 => {
                        r[6] = value;
                        self.txs_slot = 0;
                    }
                    7 if cart.submapper == 5 => r[7] = value & 15,
                    _ => return,
                }
                if i == 5 {
                    value
                } else {
                    0
                }
            }
        };
        if clear & 2 != 0 {
            self.chr_ram.fill(0);
        }
        if clear & 4 != 0 {
            cart.wram.fill(0);
        }
        if clear & 1 != 0 {
            // Clearing just the inner MMC3 leaves the external PPU
            // address latch in place. A board change resets both.
            if matches!(self.outer, Outer::Hybrid(_)) {
                self.txs_slot = 0;
            }
            self.activate(cart);
        } else {
            self.group = self.outer.group(cart);
            self.sync(cart);
        }
    }

    fn wram_index(&self, addr: u16, write: bool) -> Option<usize> {
        let size = self.group.wram_kib * 1024;
        if size == 0 {
            return None;
        }
        let enabled = match &self.chip {
            Chip::Discrete(_) => true,
            Chip::Mmc1(m) => m.wram_enabled(),
            Chip::Mmc3(m) if write => m.asic_wram_writable(),
            Chip::Mmc3(m) => m.asic_wram_readable(),
            Chip::Vrc(v) => v.wram_enabled(size, addr),
        };
        enabled.then_some(usize::from(addr) & (size - 1))
    }
}

impl Mapper for YhcAsic {
    crate::mappers::private_ram!(chr_ram);

    fn power_on(&mut self, cart: &mut CartData) {
        self.chr_ram.fill(0);
        if let Outer::Hybrid(s) = &mut self.outer {
            *s = Selector::new(true);
        }
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.txs_slot = 0;
        match &mut self.outer {
            Outer::Fixed(regs) => *regs = [0, 0, 4, 0, 0, 0, 0, 0],
            Outer::Hybrid(s) => s.reset(),
        }
        self.activate(cart);
    }

    fn has_exp_reads(&self) -> bool {
        matches!(self.outer, Outer::Hybrid(_))
    }

    fn peek_cpu_exp(&self, _: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match &self.outer {
            Outer::Hybrid(s) if (0x4800..=0x4808).contains(&addr) => s.read(addr),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        self.write_outer(cart, addr, value);
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if self.group.wram_kib == 0 {
            if let Chip::Vrc(Vrc::Vrc24(v)) = &self.chip {
                if !v.is_vrc4 && addr < 0x7000 {
                    return (ctx.open_bus & 0xFE) | (v.pins & 1);
                }
            }
            return ctx.open_bus;
        }
        self.wram_index(addr, false)
            .map_or((addr >> 8) as u8, |i| cart.wram[i])
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if let Some(i) = self.wram_index(addr, true) {
            cart.wram[i] = value;
        } else if let Chip::Vrc(Vrc::Vrc24(v)) = &mut self.chip {
            if !v.is_vrc4 && addr < 0x7000 {
                v.pins = value;
            }
        }
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _: &CpuBusCtx) -> u8 {
        cart.read_prg_bank(
            self.prg[usize::from((addr >> 13) & 3)],
            8192,
            usize::from(addr),
        )
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        let value = if self.group.conflict {
            value & self.peek_cpu(cart, addr, ctx)
        } else {
            value
        };
        let changed = match &mut self.chip {
            Chip::Discrete(_) if self.group.kind == Kind::Nrom => false,
            Chip::Discrete(latch) => {
                *latch = value;
                true
            }
            Chip::Mmc1(m) => m.write(ctx.cpu_cycle, addr, value),
            Chip::Mmc3(m) => m.write_reg(addr, value),
            Chip::Vrc(v) => v.write(cart, self.group, addr, value, ctx),
        };
        if changed {
            self.sync(cart);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        match self.chr[usize::from((addr >> 10) & 7)] {
            ChrSrc::Chip(page) => cart.read_chr_bank(page, 1024, usize::from(addr)),
            ChrSrc::Ram(page) => self.chr_ram[page as usize * 1024 + usize::from(addr & 1023)],
        }
    }

    fn ppu_write(&mut self, _: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        if let ChrSrc::Ram(page) = self.chr[usize::from((addr >> 10) & 7)] {
            self.chr_ram[page as usize * 1024 + usize::from(addr & 1023)] = value;
        }
    }

    fn ppu_clock(&mut self, cart: &mut CartData, addr: u16, ctx: &PpuBusCtx) {
        if ctx.display_only {
            return;
        }
        if let Chip::Mmc3(m) = &mut self.chip {
            m.clock_ppu(addr, ctx);
            if self.group.kind == Kind::Txsrom {
                self.txs_slot = ((addr >> 10) & 7) as u8;
                cart.mirroring = single_high_when(m.chr_bank(self.txs_slot) & 128 != 0);
            }
        }
    }

    fn irq_line(&self) -> bool {
        match &self.chip {
            Chip::Mmc3(m) => m.irq_asserted,
            Chip::Vrc(v) => v.irq_line(),
            _ => false,
        }
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn cpu_tick(&mut self, cart: &mut CartData, ctx: &CpuBusCtx) {
        match &mut self.chip {
            Chip::Mmc1(m) => m.cpu_tick(),
            Chip::Vrc(v) => v.tick(cart, self.group, ctx),
            _ => {}
        }
    }

    // The bus caches capabilities before a menu can switch the active chip.
    fn wants_audio_clock(&self) -> bool {
        matches!(self.outer, Outer::Hybrid(_))
    }

    fn audio_clock(&mut self, machine: Machine) {
        if let Chip::Vrc(v) = &mut self.chip {
            v.audio_clock(machine, self.group);
        }
    }

    fn expansion_audio_level(&self, cart: &CartData) -> f32 {
        if let Chip::Vrc(v) = &self.chip {
            v.level(cart, self.group)
        } else {
            0.0
        }
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        if let Chip::Vrc(v) = &self.chip {
            v.channel()
        } else {
            AudioChannel::Count
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        match &self.outer {
            Outer::Hybrid(s) => s.save(w),
            Outer::Fixed(regs) => w.write_bytes(regs),
        }
        w.write_u8(self.txs_slot);
        w.write_bytes(&self.chr_ram);
        match &self.chip {
            Chip::Discrete(latch) => w.write_u8(*latch),
            Chip::Mmc1(m) => m.save(w),
            Chip::Mmc3(m) => m.save(w),
            Chip::Vrc(v) => v.save(w),
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        version: i32,
    ) -> EmuResult<()> {
        match &mut self.outer {
            Outer::Hybrid(s) => s.load(cart, r)?,
            Outer::Fixed(regs) => r.read_into(regs)?,
        }
        self.group = self.outer.group(cart);
        self.chip = Chip::new(cart, self.group);
        self.txs_slot = r.read_u8()? & 7;
        r.read_into(&mut self.chr_ram)?;
        match &mut self.chip {
            Chip::Discrete(latch) => *latch = r.read_u8()?,
            Chip::Mmc1(m) => {
                m.load(r)?;
                if m.shift >= 5 {
                    return Err(EmuError::corrupt_state("Invalid Yhc MMC1 shift count"));
                }
            }
            Chip::Mmc3(m) => m.load(cart, r)?,
            Chip::Vrc(v) => v.load(cart, r, version)?,
        }
        self.sync(cart);
        Ok(())
    }
}
