//! Memory eXpansion Module boards.
mod audio;
mod mini;
mod stream;
mod video;
pub use mini::Mxm0;

use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::EmuError;

const RAM: u8 = 0x80;
const GRAPHICS: u8 = 0x40;

#[derive(Clone, Copy, Default)]
struct Bank {
    number: u16,
    flags: u8,
}
impl Bank {
    fn byte(&mut self, high: bool, v: u8) {
        let mut b = self.number.to_le_bytes();
        b[high as usize] = v;
        self.number = u16::from_le_bytes(b);
    }
    fn ram(self) -> bool {
        self.flags & RAM != 0
    }
    fn save(self, w: &mut StateWriter) {
        w.write_u16(self.number);
        w.write_u8(self.flags);
    }
    fn load(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        self.number = r.read_u16()?;
        self.flags = r.read_u8()?;
        Ok(())
    }
}

// Select writes stage a source. A bank-byte write commits it to the bus.
#[derive(Clone, Copy)]
struct Banks<const N: usize> {
    selected: usize,
    staged: [Bank; N],
    active: [Bank; N],
}
impl<const N: usize> Default for Banks<N> {
    fn default() -> Self {
        Self {
            selected: 0,
            staged: [Bank::default(); N],
            active: [Bank::default(); N],
        }
    }
}
impl<const N: usize> Banks<N> {
    fn select(&mut self, v: u8) {
        self.selected = usize::from(v) & (N - 1);
        self.staged[self.selected].flags = v & 0xf8;
    }
    fn write(&mut self, high: bool, v: u8) {
        self.staged[self.selected].byte(high, v);
        self.active[self.selected] = self.staged[self.selected];
    }
    fn save(&self, w: &mut StateWriter) {
        w.write_u8(self.selected as u8);
        for bank in self.staged.iter().chain(&self.active) {
            bank.save(w);
        }
    }
    fn load(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        self.selected = usize::from(r.read_u8()?) & (N - 1);
        for bank in self.staged.iter_mut().chain(&mut self.active) {
            bank.load(r)?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Raster {
    last: u16,
    repeats: u8,
    started: bool,
    line: u8,
    phase: u8,
    pending: bool,
    irq: bool,
    y: u8,
    scroll: Option<u8>,
    position: u8,
    tile: u16,
    row: u8,
    planes: [u8; 3],
}

/// MXM-1 with a shared work/graphics RAM bus and independent CPU, tile,
/// descriptor and nametable windows. The 801 revision swaps several ports.
pub struct Mxm1 {
    audio: audio::Audio,
    fmv: bool,
    stream: stream::Stream,
    rev801: bool,
    regs: [u8; 256],
    cpu: Banks<4>,
    chr: Banks<16>,
    desc: Banks<4>,
    nt: Banks<4>,
    nt_mapped: u8,
    nt_ram: [u8; 4096],
    latch: u8,
    raster: Raster,
    remap: [u8; 1024],
    cursor: u16,
}

impl Mxm1 {
    pub fn is_video_board(c: &CartData) -> bool {
        c.nes2
            && c.submapper == 0
            && c.mirroring == crate::ppu::Mirroring::FourScreen
            && !c.trainer
            && c.prg.len() == 0x200000
            && c.chr_rom_size == 0x40000
            && c.prg_ram_size == 0
            && c.prg_ram_save_size == 0
            && c.chr_ram_size == 0
            && c.chr_ram_save_size == 0
    }
    pub fn new(c: &mut CartData) -> Result<Self, EmuError> {
        if c.prg.len() < 0x2000 || c.prg.len() % 0x2000 != 0 || c.chr_is_ram || c.chr.is_empty() {
            return Err(EmuError::invalid_rom("Invalid MXM-1 memory layout."));
        }
        let mut board = Self::initial(c.mapper_number == 801, c.mapper_number == 128);
        if board.fmv {
            if c.misc_rom.is_empty() {
                board.stream.input = c.open_binary_sidecar()?;
            }
            c.wram.resize(0x21000, 0);
        }
        Ok(board)
    }
    fn initial(rev801: bool, fmv: bool) -> Self {
        let mut cpu = Banks::default();
        for (i, b) in cpu.staged.iter_mut().enumerate() {
            b.number = i.saturating_sub(1) as u16;
            if i == 0 && !rev801 && !fmv {
                b.flags = RAM;
            }
        }
        cpu.active = cpu.staged;
        let mut chr = Banks::default();
        if !rev801 {
            for (i, b) in chr.active.iter_mut().enumerate() {
                b.number = if fmv {
                    i as u16
                } else if i == 10 {
                    3
                } else {
                    0x100 + i as u16
                };
            }
        }
        Self {
            audio: audio::Audio::default(),
            fmv,
            stream: stream::Stream::new(),
            rev801,
            regs: [0; 256],
            cpu,
            chr,
            desc: Banks::default(),
            nt: Banks::default(),
            nt_mapped: 0,
            nt_ram: [0; 4096],
            latch: 0,
            raster: Raster::default(),
            remap: [0; 1024],
            cursor: 0,
        }
    }
    fn word(&self, i: usize) -> u16 {
        u16::from_be_bytes([self.regs[i], self.regs[i + 1]])
    }
    fn cpu_bank(&self, a: u16) -> Bank {
        let i = usize::from(a - 0x6000) >> 13;
        match i {
            4 => Bank {
                number: 0xffff,
                flags: 0,
            },
            3 if self.regs[0x14] & 1 != 0 => Bank {
                number: self.word(0x16),
                flags: self.regs[0x15] & RAM,
            },
            _ => self.cpu.active[i],
        }
    }
    fn cpu_offset(&self, bank: Bank, a: u16, len: usize) -> usize {
        let n = if a >= 0xe000 {
            len / 8192 - 1
        } else if self.rev801 {
            usize::from(bank.number & 511)
        } else {
            bank.number as i16 as i32 as u32 as usize
        };
        (n % (len / 8192).max(1)) * 8192 + usize::from(a & 8191)
    }
    fn mapped(&self, c: &CartData, a: u16) -> u8 {
        let b = self.cpu_bank(a);
        let data = if b.ram() {
            &c.wram
        } else if b.flags & GRAPHICS != 0 {
            &c.chr
        } else {
            &c.prg
        };
        data[self.cpu_offset(b, a, data.len())]
    }
    fn latched(&self, a: u16) -> bool {
        a < 0xe000 && self.cpu.staged[usize::from(a - 0x6000) >> 13].flags & GRAPHICS != 0
    }
    fn copy(&self, c: &mut CartData, count: u8) {
        // The block engine uses little endian offsets in 8 KiB units.
        let src = usize::from(self.word(0xc3).swap_bytes()) << 13;
        let dst = usize::from(self.word(0xc5).swap_bytes()) << 13;
        let size = usize::from(count) << 13;
        if dst + size > c.wram.len() {
            return;
        }
        match self.regs[0xc1] & 3 {
            1 | 3 if src + size <= c.wram.len() => {
                // Forward overlap intentionally repeats the beginning of the source.
                for i in 0..size {
                    c.wram[dst + i] = c.wram[src + i];
                }
            }
            s @ (0 | 2) => {
                let data = if s == 0 { &c.prg } else { &c.chr };
                if let Some(bytes) = data.get(src..src + size) {
                    c.wram[dst..dst + size].copy_from_slice(bytes);
                }
            }
            _ => {}
        }
    }
    fn snapshot_byte(&self) -> u8 {
        match self.regs[7] {
            0 => self.regs[0x10] & 3,
            1 => self.cpu.selected as u8,
            2 => (self.cpu.staged[0].number >> 8) as u8 & if self.rev801 { 1 } else { 255 },
            3 => self.cpu.staged[0].number as u8,
            0x32 => self.desc.selected as u8,
            0x33 => (self.desc.staged[0].number >> 8) as u8,
            0x34 => self.desc.staged[0].number as u8,
            0x50 => self.regs[0x80] & 1,
            0x51 => (self.regs[0x80] >> 1) & 1,
            0x52 => self.regs[0x81] & 1,
            0x53 => self.regs[0x81] & 2,
            _ => 0xff,
        }
    }
    fn port(&mut self, c: &mut CartData, a: u16, v: u8) {
        let (a, v) = if self.rev801 {
            match a {
                0x5010 => (0x5013, v),
                0x5020 => (0x5012, v & 7),
                0x5022 => {
                    self.cpu.select(v & 0x83);
                    let i = self.cpu.selected;
                    self.cpu.active[i] = self.cpu.staged[i];
                    return;
                }
                0x5011 => (0x5022, v & 63),
                0x5013 => (0x5023, v),
                0x5021 => (a, v & 63),
                0x5012 | 0x5023 => return,
                0x5016 => (a, v & 1),
                0x50e2 => (a, v & 1),
                0x50e4 | 0x50e6 => {
                    self.raster.position = v;
                    return;
                }
                _ => (a, v),
            }
        } else {
            (a, v)
        };
        if !(0x5000..=0x50ff).contains(&a) {
            return;
        }
        self.regs[usize::from(a & 255)] = v;
        match a {
            0x5011 => self.cpu.select(v),
            0x5012 | 0x5013 => {
                let i = self.cpu.selected;
                let prev = self.cpu.active[i];
                self.cpu.write(a == 0x5012, v);
                let b = self.cpu.active[i];
                if b.flags & GRAPHICS != 0
                    && (usize::from(b.number) + 1) * 8192
                        > if b.ram() { c.wram.len() } else { c.chr.len() }
                {
                    self.cpu.active[i] = prev;
                }
            }
            0x5021 => self.chr.select(v),
            0x5022 | 0x5023 if !self.rev801 || self.regs[0x21] < 16 => {
                self.chr.write(a == 0x5022, v)
            }
            0x5041 => self.desc.select(v),
            0x5042 | 0x5043 => self.desc.write(a == 0x5042, v),
            0x504f => self.raster.y = v,
            0x5050 if v & RAM == 0 => self.nt_mapped = 0,
            0x5051 => self.nt.select(v),
            0x5052 | 0x5053 => {
                self.nt.write(a == 0x5052, v);
                if self.regs[0x50] & RAM != 0 {
                    self.nt_mapped |= 1 << self.nt.selected;
                }
            }
            0x50c7 => self.copy(c, v),
            0x50e1 => {
                if let Some(b) = self.remap.get_mut(usize::from(self.cursor)) {
                    *b = v;
                }
                self.cursor = self.cursor.saturating_add(1);
            }
            _ => {}
        }
    }
}

impl Mapper for Mxm1 {
    fn power_on(&mut self, _: &mut CartData) {
        let input = self.stream.input.take();
        *self = Self::initial(self.rev801, self.fmv);
        self.stream.input = input;
    }
    fn reset(&mut self, c: &mut CartData) {
        let nt = self.nt_ram;
        self.power_on(c);
        self.nt_ram = nt;
    }
    fn has_exp_reads(&self) -> bool {
        true
    }
    fn wram_enabled(&self) -> bool {
        false
    }
    fn handles_nametables(&self) -> bool {
        true
    }
    fn nametable_mask(&self) -> u16 {
        0x3fff
    }
    fn observes_ppu_bus(&self) -> bool {
        false
    }
    fn observes_ppu_writes(&self) -> bool {
        true
    }
    fn on_ppu_reg_write(&mut self, addr: u16, v: u8) {
        if addr & 7 == 5 {
            self.raster.scroll = Some(v);
        }
    }
    fn wants_cpu_tick(&self) -> bool {
        true
    }
    fn wants_audio_clock(&self) -> bool {
        !self.fmv
    }
    fn expansion_audio_level(&self, _: &CartData) -> f32 {
        self.audio.level()
    }
    fn mix_expansion_audio(&self, _: &CartData, _: &[f32]) -> f32 {
        self.audio.level()
    }
    fn cpu_tick(&mut self, c: &mut CartData, ctx: &CpuBusCtx) {
        if self.fmv {
            self.pcm_tick(c);
            return;
        }
        self.regs[0x82] = self.regs[0x82].saturating_sub(1);
        self.audio.tick(c, ctx.machine.cpu_rate() as u32);
        let r = &mut self.raster;
        r.phase = if r.pending { 3 } else { (r.phase + 1) & 15 };
        r.pending = false;
    }
    fn irq_line(&self) -> bool {
        self.raster.irq
    }
    fn cpu_read_wram(&mut self, c: &CartData, a: u16, ctx: &CpuBusCtx) -> u8 {
        self.cpu_read(c, a, ctx)
    }
    fn peek_cpu_wram(&self, c: &CartData, a: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(c, a, ctx)
    }
    fn cpu_write_wram(&mut self, c: &mut CartData, a: u16, v: u8, ctx: &CpuBusCtx) {
        self.cpu_write(c, a, v, ctx)
    }
    fn cpu_read(&mut self, c: &CartData, a: u16, _: &CpuBusCtx) -> u8 {
        if matches!(a, 0xfffa | 0xfffb) {
            let r = &mut self.raster;
            r.started = false;
            r.irq = false;
            r.pending = false;
            r.line = 0;
            r.repeats = 0;
            r.last = 0;
        }
        let v = self.mapped(c, a);
        if self.latched(a) {
            self.latch = v;
            0
        } else {
            v
        }
    }
    fn peek_cpu(&self, c: &CartData, a: u16, _: &CpuBusCtx) -> u8 {
        if self.latched(a) {
            0
        } else {
            self.mapped(c, a)
        }
    }
    fn cpu_write(&mut self, c: &mut CartData, a: u16, v: u8, _: &CpuBusCtx) {
        let b = self.cpu_bank(a);
        if b.ram() {
            let i = self.cpu_offset(b, a, c.wram.len());
            c.wram[i] = v;
        }
    }
    fn cpu_write_exp(&mut self, c: &mut CartData, a: u16, v: u8, _: &CpuBusCtx) {
        if self.fmv {
            self.stream_write(c, a, v);
        } else {
            self.audio.write(a, v);
        }

        self.port(c, a, v);
    }
    fn cpu_read_exp(&mut self, c: &CartData, a: u16, ctx: &CpuBusCtx) -> u8 {
        let v = self.peek_cpu_exp(c, a, ctx);
        if self.fmv {
            self.stream.consume(a);
        }

        match a {
            0x5006 => self.regs[7] = self.regs[7].wrapping_add(1),
            0x5033 => {
                self.raster.irq = false;
                self.raster.pending = false;
            }
            0x50e0 => self.cursor = 0,
            _ => {}
        }
        v
    }
    fn peek_cpu_exp(&self, c: &CartData, a: u16, ctx: &CpuBusCtx) -> u8 {
        if self.fmv {
            if let Some(v) = self.stream.peek(c, a) {
                return v;
            }
        }
        match a {
            0x5000..=0x5005 => {
                let id = if self.rev801 || self.fmv {
                    [0x8c, 0, 0, 0, 0, 0]
                } else {
                    [0x9f, 0, 0x17, 0x14, 0x17, 0x14]
                };
                id[usize::from(a & 7)]
            }
            0x5006 => self.snapshot_byte(),
            0x5007 => self.regs[7],
            0x5011..=0x5013 | 0x5021 if self.rev801 => 0,
            0x5020 if self.rev801 => self.cpu.staged[0].number as u8,
            0x5022 if self.rev801 => (self.cpu.staged[0].number >> 8) as u8,
            0x5010..=0x501b => {
                let i = usize::from(a & 15) / 3;
                let b = self.cpu.staged[i];
                match (a & 15) % 3 {
                    0 => i as u8 | b.flags,
                    1 => (b.number >> 8) as u8,
                    _ => b.number as u8,
                }
            }
            0x501c => self.cpu.selected as u8 | self.cpu.staged[self.cpu.selected].flags,
            0x5033 => self.raster.phase,
            0x50b0 => self.latch,
            0x50e0 => self.regs[0xe0] & 1,
            0x5116 => self.raster.line,
            _ => ctx.open_bus,
        }
    }
    fn read_nt(&mut self, c: &CartData, a: u16, ctx: &PpuBusCtx) -> u8 {
        self.fetch(c, a | 0x2000, ctx)
    }
    fn peek_nt(&self, c: &CartData, a: u16, _: &PpuBusCtx) -> u8 {
        self.vram(c, a | 0x2000)
    }
    fn write_nt(&mut self, c: &mut CartData, a: u16, v: u8) {
        self.upload(c, a | 0x2000, v);
    }
    fn ppu_read(&mut self, c: &CartData, a: u16, ctx: &PpuBusCtx) -> u8 {
        self.fetch(c, a, ctx)
    }
    fn ppu_write(&mut self, c: &mut CartData, a: u16, v: u8, _: &PpuBusCtx) {
        self.upload(c, a, v);
    }
    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.regs);
        self.cpu.save(w);
        self.chr.save(w);
        self.desc.save(w);
        self.nt.save(w);
        w.write_u8(self.nt_mapped);
        w.write_bytes(&self.nt_ram);
        w.write_u8(self.latch);
        w.write_bytes(&self.remap);
        w.write_u16(self.cursor);
        let r = &self.raster;
        w.write_u16(r.last);
        w.write_u8(r.repeats);
        w.write_bool(r.started);
        w.write_u8(r.line);
        w.write_u8(r.phase);
        w.write_bool(r.pending);
        w.write_bool(r.irq);
        w.write_u8(r.y);
        w.write_bool(r.scroll.is_some());
        w.write_u8(r.scroll.unwrap_or_default());
        w.write_u8(r.position);
        w.write_u16(r.tile);
        w.write_u8(r.row);
        w.write_bytes(&r.planes);
        if self.fmv {
            self.stream.save(w);
        } else {
            self.audio.save(w);
        }
    }
    fn load_state(
        &mut self,
        _: &mut CartData,
        s: &mut StateReader<'_>,
        _: i32,
    ) -> Result<(), EmuError> {
        s.read_into(&mut self.regs)?;
        self.cpu.load(s)?;
        self.chr.load(s)?;
        self.desc.load(s)?;
        self.nt.load(s)?;
        self.nt_mapped = s.read_u8()?;
        s.read_into(&mut self.nt_ram)?;
        self.latch = s.read_u8()?;
        s.read_into(&mut self.remap)?;
        self.cursor = s.read_u16()?;
        let r = &mut self.raster;
        r.last = s.read_u16()?;
        r.repeats = s.read_u8()?;
        r.started = s.read_bool()?;
        r.line = s.read_u8()?;
        r.phase = s.read_u8()? & 15;
        r.pending = s.read_bool()?;
        r.irq = s.read_bool()?;
        r.y = s.read_u8()?;
        r.scroll = s.read_bool()?.then_some(s.read_u8()?);
        r.position = s.read_u8()?;
        r.tile = s.read_u16()? & 4095;
        r.row = s.read_u8()? & 7;
        s.read_into(&mut r.planes)?;
        if self.fmv {
            self.stream.load(s)?;
        } else {
            self.audio.load(s)?;
        }
        Ok(())
    }
}
