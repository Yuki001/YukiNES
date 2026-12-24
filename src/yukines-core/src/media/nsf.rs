//! NSF/NSFE music player support.
//!
//! A pseudo-cartridge mapper hosts the NSF data image, an expansion ROM calls
//! the init/play routines, and the expansion audio chips from the mapper ports
//! are wired to their hardware register ranges.

mod format;
mod nsf2;
mod player;
pub use player::{NsfPlayback, NsfPlayer};
pub use format::{nsfe_to_nsf, NsfMetadata, NsfTrack};

use crate::audio::fds::FdsAudio;
use crate::audio::mmc5::Mmc5Audio;
use crate::audio::n163::N163Audio;
use crate::audio::opll::{Opll, TONE_2413, TONE_VRC7};
use crate::audio::sunsoft5b::Sunsoft5bAudio;
use crate::audio::vrc6::Vrc6Audio;
use crate::audio::vrc7;
use crate::audio::{calibration, AudioChannel};
use crate::error::{EmuError, EmuResult};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

/// Normalized NSF, NSFe or NSF2 header. Host song numbers follow the playlist.
#[derive(Clone, Debug, Default)]
pub struct NsfHeader {
    pub version: i32,
    pub total_songs: i32,
    /// 1-based.
    pub starting_song: i32,
    pub load_addr: u16,
    pub init_addr: u16,
    pub play_addr: u16,
    pub title: String,
    pub artist: String,
    pub copyright: String,
    /// Play call period in microseconds.
    pub ntsc_speed: u16,
    pub banks: [u8; 8],
    pub banked: bool,
    pub pal_speed: u16,
    /// 0 = NTSC, 1 = PAL, 2 = dual.
    pub region: i32,
    /// bit0 VRC6, bit1 VRC7, bit2 FDS, bit3 MMC5, bit4 N163, bit5 5B.
    pub chips: u8,
    pub features: u8,
    pub dendy_speed: u16,
    pub metadata: NsfMetadata,
}

impl NsfHeader {
    fn opll(&self) -> Opll {
        let tone = if self.metadata.ym2413 { TONE_2413 } else { TONE_VRC7 };
        let mut chip = Opll::new(3579545, 49716, tone);
        chip.set_instrument_bank(&self.metadata.patches);
        chip
    }

    fn has_overlay(&self) -> bool {
        self.features & (nsf2::IRQ | nsf2::NON_RETURNING) != 0
    }

    /// True when the header requests the VRC6 chip.
    pub fn uses_vrc6(&self) -> bool {
        (self.chips & 0x01) != 0
    }
    /// True when the header requests the VRC7 chip.
    pub fn uses_vrc7(&self) -> bool {
        (self.chips & 0x02) != 0
    }
    /// True when the header requests the FDS chip.
    pub fn uses_fds(&self) -> bool {
        (self.chips & 0x04) != 0
    }
    /// True when the header requests the MMC5 chip.
    pub fn uses_mmc5(&self) -> bool {
        (self.chips & 0x08) != 0
    }
    /// True when the header requests the N163 chip.
    pub fn uses_n163(&self) -> bool {
        (self.chips & 0x10) != 0
    }
    /// True when the header requests the Sunsoft 5B chip.
    pub fn uses_5b(&self) -> bool {
        (self.chips & 0x20) != 0
    }

    /// Parses an NSF (or NSFE) image.
    pub fn parse(data: &[u8]) -> EmuResult<NsfHeader> {
        format::parse(data).map(|(header, _)| header)
    }

    /// Translate the one-based player position to the zero-based INIT argument.
    pub fn physical_track(&self, song: i32) -> u8 {
        let position = song.saturating_sub(1).max(0) as usize;
        self.metadata.playlist.get(position).copied().unwrap_or(position as u8)
    }

    pub fn track(&self, song: i32) -> Option<&NsfTrack> {
        self.metadata.track(song)
    }
}

/// NSF pseudo-cartridge mapper.
pub struct MapperNsf {
    rom: Vec<u8>,
    header: NsfHeader,
    banks: [i32; 8],
    timer: nsf2::Timer,
    irq_vector: [u8; 2],
    n163_addr: u8,
    s5b_addr: i32,
    opll_timer: f64,
    opll_out: i32,

    vrc6: Option<Vrc6Audio>,
    opll: Option<Opll>,
    n163: Option<N163Audio>,
    s5b: Option<Sunsoft5bAudio>,
    mmc5: Option<Mmc5Audio>,
    fds: Option<FdsAudio>,
    fds_ram: Option<Vec<u8>>,
    fds_bank_data: Option<Vec<u8>>,
}

impl MapperNsf {
    /// Creates the NSF pseudo-mapper for a data image and header.
    pub fn new(rom: Vec<u8>, header: NsfHeader) -> MapperNsf {
        let mut banks = [0i32; 8];
        for (i, bank) in banks.iter_mut().enumerate() {
            *bank = if header.banked {
                i32::from(header.banks[i])
            } else {
                (i as i32) + 2 // identity-ish
            };
        }

        let mut mapper = MapperNsf {
            rom,
            header: header.clone(),
            banks,
            timer: nsf2::Timer::default(),
            irq_vector: [0; 2],
            n163_addr: 0,
            s5b_addr: 0,
            opll_timer: 0.0,
            opll_out: 0,
            vrc6: None,
            opll: None,
            n163: None,
            s5b: None,
            mmc5: None,
            fds: None,
            fds_ram: None,
            fds_bank_data: None,
        };

        if header.uses_vrc6() {
            mapper.vrc6 = Some(Vrc6Audio::new());
        }
        if header.uses_vrc7() {
            mapper.opll = Some(header.opll());
        }
        if header.uses_n163() {
            mapper.n163 = Some(N163Audio::new(vec![0; 128]));
        }
        if header.uses_5b() {
            mapper.s5b = Some(Sunsoft5bAudio::new());
        }
        if header.uses_mmc5() {
            mapper.mmc5 = Some(Mmc5Audio::new());
        }
        if header.uses_fds() {
            mapper.fds = Some(FdsAudio::new());
            mapper.fds_ram = Some(vec![0u8; 0xA000]);
            let low = usize::from(header.load_addr & 0xFFF);
            let size = (mapper.rom.len() + low).div_ceil(0x1000) * 0x1000;
            let mut bank_data = vec![0u8; size];
            let offset = (header.load_addr & 0xFFF) as usize;
            let copy = mapper.rom.len().min(size.saturating_sub(offset));
            bank_data[offset..offset + copy].copy_from_slice(&mapper.rom[..copy]);
            mapper.fds_bank_data = Some(bank_data);
            mapper.reset_fds_memory();
        }
        mapper.reset_vectors();
        mapper
    }

    fn load_fds_bank(&mut self, address: u16, bank: i32) {
        let (Some(ram), Some(bank_data)) = (&mut self.fds_ram, &self.fds_bank_data) else {
            return;
        };
        let base = (address - 0x6000) as usize;
        for byte in &mut ram[base..base + 4096] {
            *byte = 0;
        }
        let source = bank as usize * 4096;
        if source < bank_data.len() {
            ram[base..base + 4096].copy_from_slice(&bank_data[source..source + 4096]);
        }
    }

    /// Restores the FDS bank window from the header (NSF convention).
    pub fn reset_fds_memory(&mut self) {
        if self.fds_ram.is_none() {
            return;
        }
        if let Some(ram) = &mut self.fds_ram {
            ram.fill(0);
        }
        if self.header.banked {
            self.load_fds_bank(0x6000, i32::from(self.header.banks[6]));
            self.load_fds_bank(0x7000, i32::from(self.header.banks[7]));
            for i in 0..8 {
                self.load_fds_bank(0x8000 + i as u16 * 4096, i32::from(self.header.banks[i]));
            }
        } else if self.header.load_addr >= 0x6000 {
            let (Some(ram), rom) = (&mut self.fds_ram, &self.rom) else {
                return;
            };
            let offset = (self.header.load_addr - 0x6000) as usize;
            let room = 0x10000usize.saturating_sub(self.header.load_addr as usize);
            let copy = rom.len().min(room);
            ram[offset..offset + copy].copy_from_slice(&rom[..copy]);
        }
    }

    /// Restores NSF banks, expansion audio chips, and FDS memory to their
    /// clean power-on state before running a track's INIT routine.
    pub fn reset_nsf_state(&mut self) {
        for (i, bank) in self.banks.iter_mut().enumerate() {
            *bank = if self.header.banked {
                i32::from(self.header.banks[i])
            } else {
                (i as i32) + 2
            };
        }
        self.n163_addr = 0;
        self.s5b_addr = 0;
        self.opll_timer = 0.0;
        self.opll_out = 0;
        if self.vrc6.is_some() {
            self.vrc6 = Some(Vrc6Audio::new());
        }
        if self.opll.is_some() {
            self.opll = Some(self.header.opll());
        }
        if self.n163.is_some() {
            self.n163 = Some(N163Audio::new(vec![0; 128]));
        }
        if self.s5b.is_some() {
            self.s5b = Some(Sunsoft5bAudio::new());
        }
        if self.mmc5.is_some() {
            self.mmc5 = Some(Mmc5Audio::new());
        }
        if self.fds.is_some() {
            self.fds = Some(FdsAudio::new());
        }
        self.reset_fds_memory();
        self.reset_vectors();
    }

    fn reset_vectors(&mut self) {
        self.timer = nsf2::Timer::default();
        if self.header.has_overlay() {
            self.irq_vector = [self.read_image(0xfffe), self.read_image(0xffff)];
        }
    }

    /// Header as parsed.
    pub fn header(&self) -> &NsfHeader {
        &self.header
    }

    fn opll_level(&self) -> f32 {
        let step = if self.header.metadata.ym2413 {
            calibration::VRC7_STEP
        } else {
            vrc7::BOARD_STEP
        };
        self.opll_out as f32 * step
    }

    fn read_prg(&self, addr: u16) -> u8 {
        if self.header.has_overlay() && addr >= 0xfffa {
            return match addr {
                0xfffa..=0xfffb => nsf2::NMI.to_le_bytes()[usize::from(addr & 1)],
                0xfffc..=0xfffd => nsf2::IDLE.to_le_bytes()[usize::from(addr & 1)],
                _ => self.irq_vector[usize::from(addr & 1)],
            };
        }
        self.read_image(addr)
    }

    fn read_image(&self, addr: u16) -> u8 {
        if let Some(ram) = &self.fds_ram {
            return ram[(addr - 0x6000) as usize];
        }
        let offset = if self.header.banked {
            let page = self.banks[((addr >> 12) - 8) as usize];
            i64::from(page * 0x1000 + i32::from(addr & 0xfff))
                - i64::from(self.header.load_addr & 0xfff)
        } else {
            i64::from(addr) - i64::from(self.header.load_addr)
        };
        // Unaligned BANK images are zero-padded to a page boundary.
        self.rom.get(offset as usize).copied().unwrap_or(0)
    }
}

impl Mapper for MapperNsf {
    fn handles_apu_regs(&self) -> bool {
        self.header.features & nsf2::IRQ != 0
    }

    fn cpu_write_apu_reg(&mut self, _cart: &mut CartData, addr: u16, value: u8) -> Option<u8> {
        self.timer.write(addr, value)
    }

    fn cpu_read_apu_reg(&mut self, _cart: &CartData, addr: u16, value: u8) -> u8 {
        self.timer.read(addr, value)
    }

    fn wants_cpu_tick(&self) -> bool {
        self.handles_apu_regs()
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.timer.tick();
    }

    fn irq_line(&self) -> bool {
        self.timer.pending || self.mmc5.as_ref().is_some_and(Mmc5Audio::irq_line)
    }

    fn wram_enabled(&self) -> bool {
        self.fds_ram.is_none()
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let value = self.peek_cpu(cart, addr, ctx);
        if let Some(mmc5) = &mut self.mmc5 {
            mmc5.handle_pcm_read(addr, value);
        }
        value
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.peek_cpu_exp(cart, addr, ctx);
        }
        if self.fds_ram.is_some() {
            return self.read_prg(addr);
        }
        if (0x6000..0x8000).contains(&addr) {
            return cart
                .wram
                .get((addr - 0x6000) as usize)
                .copied()
                .unwrap_or(0);
        }
        self.read_prg(addr)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.header.has_overlay() && addr >= 0xfffa {
            if addr >= 0xfffe {
                self.irq_vector[usize::from(addr & 1)] = value;
            }
            return;
        }
        // expansion audio register ranges
        if let Some(vrc6) = &mut self.vrc6 {
            if addr == 0x9003 {
                vrc6.write_control(value);
                return;
            }
            if (0x9000..=0x9002).contains(&addr) {
                vrc6.write_pulse(0, (addr & 3) as usize, value);
                return;
            }
            if (0xA000..=0xA002).contains(&addr) {
                vrc6.write_pulse(1, (addr & 3) as usize, value);
                return;
            }
            if (0xB000..=0xB002).contains(&addr) {
                vrc6.write_saw((addr & 3) as usize, value);
                return;
            }
        }
        if let Some(opll) = &mut self.opll {
            if addr == 0x9010 {
                opll.write_io(0, value);
                return;
            }
            if addr == 0x9030 {
                opll.write_io(1, value);
                return;
            }
        }
        // On multi-chip tracks the N163 address port takes priority over
        // the 5B data mirror. The 5B owns $E000 even with an invalid selector.
        if addr == 0xF800 && self.n163.is_some() {
            self.n163_addr = value;
            return;
        }
        if let Some(s5b) = &mut self.s5b {
            if (0xC000..=0xDFFF).contains(&addr) {
                self.s5b_addr = i32::from(value & 0x1F);
                return;
            }
            if addr >= 0xE000 && (0..16).contains(&self.s5b_addr) {
                s5b.write_register(self.s5b_addr as usize, value);
                return;
            }
        } else if let Some(n163) = &mut self.n163 {
            if (addr & 0xF800) == 0xE000 {
                n163.set_sound_disabled((value & 0x40) != 0);
                return;
            }
        }
        // NSF does not execute from ROM; writes to the ROM window are ignored
        if let Some(ram) = &mut self.fds_ram {
            ram[(addr - 0x6000) as usize] = value;
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if let Some(ram) = &self.fds_ram {
            return ram[(addr - 0x6000) as usize];
        }
        cart.wram
            .get((addr - 0x6000) as usize)
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if let Some(ram) = &mut self.fds_ram {
            ram[(addr - 0x6000) as usize] = val;
            return;
        }
        let index = (addr - 0x6000) as usize;
        if index < cart.wram.len() {
            cart.wram[index] = val;
        }
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x4800 {
            if let Some(n163) = &self.n163 {
                let value = n163.iram[usize::from(self.n163_addr & 0x7f)];
                if self.n163_addr & 0x80 != 0 {
                    self.n163_addr = (self.n163_addr & 0x80) | (self.n163_addr.wrapping_add(1) & 0x7f);
                }
                return value;
            }
        }
        if addr == 0x5010 {
            if let Some(mmc5) = &mut self.mmc5 {
                return mmc5.read_register(0x10);
            }
        }
        self.peek_cpu_exp(cart, addr, ctx)
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x4800 {
            if let Some(n163) = &self.n163 {
                return n163.iram[usize::from(self.n163_addr & 0x7f)];
            }
        }
        if matches!(addr, 0x5010 | 0x5015) {
            if let Some(mmc5) = &self.mmc5 {
                return mmc5.peek_register(usize::from(addr & 0x1f));
            }
        }
        // Keep player code out of song RAM. Even NSF1 drivers use $07E0–$07FF.
        if let Some(byte) = nsf2::entry(self.header.init_addr, self.header.play_addr, addr) {
            return byte;
        }
        if self.header.has_overlay() {
            if let Some(byte) = nsf2::wrapper(self.header.play_addr, addr) {
                return byte;
            }
        }
        if let Some(fds) = &self.fds {
            if (0x4040..=0x4097).contains(&addr) {
                return fds.read(addr, ctx.open_bus);
            }
        }
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr == 0x4800 {
            if let Some(n163) = &mut self.n163 {
                n163.iram[usize::from(self.n163_addr & 0x7f)] = value;
                if self.n163_addr & 0x80 != 0 {
                    self.n163_addr = self.n163_addr.wrapping_add(1) | 0x80;
                }
                return;
            }
        }
        if self.fds.is_some() && (0x4040..=0x408A).contains(&addr) {
            if let Some(fds) = &mut self.fds {
                fds.write(addr, value);
            }
            return;
        }
        if self.fds_ram.is_some() && (0x5FF6..=0x5FFF).contains(&addr) {
            let bank = i32::from(value);
            let address = 0x6000 + (addr - 0x5FF6) * 4096;
            self.load_fds_bank(address, bank);
            return;
        }
        if (0x5FF8..=0x5FFF).contains(&addr) {
            self.banks[(addr & 7) as usize] = i32::from(value);
            return;
        }
        if self.mmc5.is_some() && (0x5000..=0x5015).contains(&addr) {
            if let Some(mmc5) = &mut self.mmc5 {
                mmc5.write_register((addr & 0x1F) as usize, value);
            }
        }
    }

    fn ppu_read(&mut self, _cart: &CartData, _addr: u16, _ctx: &PpuBusCtx) -> u8 {
        0xFF // no video
    }

    fn ppu_write(&mut self, _cart: &mut CartData, _addr: u16, _val: u8, _ctx: &PpuBusCtx) {}

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn reset_nsf_fds_memory(&mut self) {
        self.reset_nsf_state();
    }

    fn nsf_rom_mut(&mut self) -> Option<&mut Vec<u8>> {
        Some(&mut self.rom)
    }

    fn audio_clock(&mut self, machine: Machine) {
        if let Some(vrc6) = &mut self.vrc6 {
            vrc6.clock();
        }
        if let Some(fds) = &mut self.fds {
            fds.clock();
        }
        if let Some(n163) = &mut self.n163 {
            n163.clock();
        }
        if let Some(s5b) = &mut self.s5b {
            s5b.clock_region(machine);
        }
        if let Some(mmc5) = &mut self.mmc5 {
            mmc5.clock(machine);
        }
        if let Some(opll) = &mut self.opll {
            if !self.header.metadata.ym2413 {
                vrc7::clock(opll, &mut self.opll_timer, &mut self.opll_out, machine);
            } else {
                // Generic YM2413 metadata selects the unfiltered synth path.
                let cycles_per_sample = machine.cpu_rate() / 49_716.0;
                self.opll_timer += 1.0;
                if self.opll_timer >= cycles_per_sample {
                    self.opll_timer -= cycles_per_sample;
                    self.opll_out = i32::clamp(i32::from(opll.calc()), -4096, 4096);
                }
            }
        }
    }

    fn expansion_audio_level(&self, cart: &CartData) -> f32 {
        let mut sum = 0.0;
        if let Some(fds) = &self.fds {
            sum += fds.output();
        }
        if let Some(vrc6) = &self.vrc6 {
            sum += vrc6.output();
        }
        if self.opll.is_some() {
            sum += self.opll_level();
        }
        if let Some(n163) = &self.n163 {
            sum += n163.mix_output(cart.multiplex_n163) * calibration::N163_DEFAULT_STEP;
        }
        if let Some(s5b) = &self.s5b {
            sum += s5b.output();
        }
        if let Some(mmc5) = &self.mmc5 {
            sum += mmc5.output();
        }
        sum
    }

    fn mix_expansion_audio(&self, cart: &CartData, gains: &[f32]) -> f32 {
        let mut sum = 0.0;
        if let Some(fds) = &self.fds {
            sum += fds.output() * gains[AudioChannel::Fds.index()];
        }
        if let Some(vrc6) = &self.vrc6 {
            sum += vrc6.output() * gains[AudioChannel::Vrc6.index()];
        }
        if self.opll.is_some() {
            sum += self.opll_level() * gains[AudioChannel::Vrc7.index()];
        }
        if let Some(n163) = &self.n163 {
            sum += n163.mix_output(cart.multiplex_n163) * calibration::N163_DEFAULT_STEP * gains[AudioChannel::Namco163.index()];
        }
        if let Some(s5b) = &self.s5b {
            sum += s5b.output() * gains[AudioChannel::Sunsoft5B.index()];
        }
        if let Some(mmc5) = &self.mmc5 {
            sum += mmc5.output() * gains[AudioChannel::Mmc5.index()];
        }
        sum
    }

    fn save_state(&self, w: &mut StateWriter) {
        for bank in self.banks {
            w.write_i32(bank);
        }
        w.write_u8(self.n163_addr);
        w.write_i32(self.s5b_addr);
        w.write_f64(self.opll_timer);
        w.write_i32(self.opll_out);
        if let Some(n163) = &self.n163 {
            w.write_bytes(&n163.iram);
        }
        if let Some(vrc6) = &self.vrc6 {
            vrc6.save_state(w);
        }
        if let Some(opll) = &self.opll {
            opll.save_state(w);
        }
        if let Some(n163) = &self.n163 {
            n163.save_state(w);
        }
        if let Some(s5b) = &self.s5b {
            s5b.save_state(w);
        }
        if let Some(mmc5) = &self.mmc5 {
            mmc5.save_state(w);
        }
        if let Some(fds) = &self.fds {
            fds.save_state(w);
        }
        if let Some(ram) = &self.fds_ram {
            w.write_bytes(ram);
        }
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        for bank in &mut self.banks {
            *bank = r.read_i32()?;
        }
        self.n163_addr = r.read_u8()?;
        self.s5b_addr = r.read_i32()?;
        self.opll_timer = r.read_f64()?;
        self.opll_out = r.read_i32()?;
        if let Some(n163) = &mut self.n163 {
            r.read_into(&mut n163.iram)?;
        }
        if let Some(vrc6) = &mut self.vrc6 {
            vrc6.load_state(r)?;
        }
        if let Some(opll) = &mut self.opll {
            opll.load_state(r)?;
        }
        if let Some(n163) = &mut self.n163 {
            n163.load_state(r)?;
        }
        if let Some(s5b) = &mut self.s5b {
            s5b.load_state(r)?;
        }
        if let Some(mmc5) = &mut self.mmc5 {
            mmc5.load_state(r)?;
        }
        if let Some(fds) = &mut self.fds {
            fds.load_state(r)?;
        }
        if let Some(ram) = &mut self.fds_ram {
            r.read_into(ram)?;
        }
        Ok(())
    }
}
