//! NSF/NSFE music player support.
//!
//! A pseudo-cartridge mapper hosts the NSF data image, a RAM trampoline calls
//! the init/play routines, and the expansion audio chips from the mapper ports
//! are wired to their hardware register ranges.

use crate::audio::fds::FdsAudio;
use crate::audio::mmc5::Mmc5Audio;
use crate::audio::n163::N163Audio;
use crate::audio::opll::{Opll, TONE_VRC7};
use crate::audio::sunsoft5b::Sunsoft5bAudio;
use crate::audio::vrc6::Vrc6Audio;
use crate::audio::{calibration, AudioChannel};
use crate::error::{EmuError, EmuResult};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;
use crate::MachineCore;

/// Parsed NSF header (0x80 bytes of metadata).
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
}

impl NsfHeader {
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
        let data = if data.len() >= 4 && &data[0..4] == b"NSFE" {
            nsfe_to_nsf(data)?
        } else {
            data.to_vec()
        };
        if data.len() < 0x80
            || data[0] != b'N'
            || data[1] != b'E'
            || data[2] != b'S'
            || data[3] != b'M'
            || data[4] != 0x1A
        {
            return Err(EmuError::invalid_rom("Not an NSF file."));
        }

        let read_string = |off: usize| -> String {
            let bytes = &data[off..off + 32];
            let end = bytes
                .iter()
                .position(|b| *b == 0)
                .unwrap_or(bytes.len());
            String::from_utf8_lossy(&bytes[..end])
                .trim_end_matches(['\0', ' '])
                .to_string()
        };

        let mut header = NsfHeader {
            version: i32::from(data[5]),
            total_songs: i32::from(data[6]),
            starting_song: if data[7] == 0 { 1 } else { i32::from(data[7]) },
            load_addr: u16::from(data[8]) | (u16::from(data[9]) << 8),
            init_addr: u16::from(data[10]) | (u16::from(data[11]) << 8),
            play_addr: u16::from(data[12]) | (u16::from(data[13]) << 8),
            title: read_string(14),
            artist: read_string(46),
            copyright: read_string(78),
            ntsc_speed: u16::from(data[110]) | (u16::from(data[111]) << 8),
            banks: [0; 8],
            banked: false,
            pal_speed: u16::from(data[120]) | (u16::from(data[121]) << 8),
            region: i32::from(data[122]),
            chips: data[123],
        };
        header.banks.copy_from_slice(&data[112..120]);
        header.banked = header.banks.iter().any(|b| *b != 0);
        if header.load_addr < 0x6000 {
            return Err(EmuError::invalid_rom("NSF load address below $6000."));
        }
        Ok(header)
    }
}

/// Converts an NSFE container to a plain NSF byte stream.
pub fn nsfe_to_nsf(data: &[u8]) -> EmuResult<Vec<u8>> {
    let mut load = 0u16;
    let mut init = 0u16;
    let mut play = 0u16;
    let mut region = 0u8;
    let mut chips = 0u8;
    let mut banks = [0u8; 8];
    let mut title = String::new();
    let mut song_count: usize = 0;
    let mut nsf_data: Option<Vec<u8>> = None;

    let mut pos = 4usize;
    while pos + 8 <= data.len() {
        let tag = &data[pos..pos + 4];
        let len = u32::from(data[pos + 4])
            | (u32::from(data[pos + 5]) << 8)
            | (u32::from(data[pos + 6]) << 16)
            | (u32::from(data[pos + 7]) << 24);
        pos += 8;
        if len as usize > data.len() - pos {
            break;
        }
        let payload = &data[pos..pos + len as usize];
        match tag {
            b"INFO" if len >= 8 => {
                load = u16::from(payload[0]) | (u16::from(payload[1]) << 8);
                init = u16::from(payload[2]) | (u16::from(payload[3]) << 8);
                play = u16::from(payload[4]) | (u16::from(payload[5]) << 8);
                region = payload[6];
                chips = payload[7];
            }
            b"BANK" if len >= 8 => banks.copy_from_slice(&payload[..8]),
            b"titl" => {
                let bytes = &payload[..len as usize];
                let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
                title = String::from_utf8_lossy(&bytes[..end]).to_string();
            }
            b"plst" => song_count = len as usize,
            b"DATA" => nsf_data = Some(payload.to_vec()),
            b"NEND" => pos = data.len(),
            _ => {}
        }
        pos += len as usize;
    }

    let nsf_data = nsf_data.ok_or_else(|| EmuError::invalid_rom("NSFE: missing DATA chunk."))?;

    let mut out = vec![0u8; 0x80];
    out[0..5].copy_from_slice(b"NESM\x1a");
    out[5] = 1;
    out[6] = song_count.clamp(1, 255) as u8;
    out[7] = 1;
    out[8] = load as u8;
    out[9] = (load >> 8) as u8;
    out[10] = init as u8;
    out[11] = (init >> 8) as u8;
    out[12] = play as u8;
    out[13] = (play >> 8) as u8;
    let title_bytes = title.as_bytes();
    let len = title_bytes.len().min(32);
    out[14..14 + len].copy_from_slice(&title_bytes[..len]);
    out[112..120].copy_from_slice(&banks);
    out[122] = region;
    out[123] = chips;
    out.extend_from_slice(&nsf_data);
    Ok(out)
}

/// NSF pseudo-cartridge mapper.
pub struct MapperNsf {
    rom: Vec<u8>,
    header: NsfHeader,
    banks: [i32; 8],
    n163_addr: u8,
    s5b_addr: i32,
    opll_timer: f64,
    opll_out: i32,

    vrc6: Option<Vrc6Audio>,
    opll: Option<Opll>,
    n163: Option<N163Audio>,
    n163_iram: Option<Vec<u8>>,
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
            n163_addr: 0,
            s5b_addr: 0,
            opll_timer: 0.0,
            opll_out: 0,
            vrc6: None,
            opll: None,
            n163: None,
            n163_iram: None,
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
            mapper.opll = Some(Opll::new(3579545, 49716, TONE_VRC7));
        }
        if header.uses_n163() {
            let iram = vec![0u8; 128];
            mapper.n163 = Some(N163Audio::new(iram.clone()));
            mapper.n163_iram = Some(iram);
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
            self.opll = Some(Opll::new(3579545, 49716, TONE_VRC7));
        }
        if let Some(iram) = &mut self.n163_iram {
            iram.fill(0);
            self.n163 = Some(N163Audio::new(iram.clone()));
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
    }

    /// Header as parsed.
    pub fn header(&self) -> &NsfHeader {
        &self.header
    }

    fn read_prg(&self, addr: u16) -> u8 {
        if let Some(ram) = &self.fds_ram {
            return ram[(addr - 0x6000) as usize];
        }
        let offset = if self.header.banked {
            let page = self.banks[((addr >> 12) - 8) as usize];
            (page * 0x1000 + i32::from(addr & 0xFFF)) as i64
        } else {
            i64::from(addr) - i64::from(self.header.load_addr)
        };
        if self.rom.is_empty() {
            return 0;
        }
        let len = self.rom.len() as i64;
        let offset = offset.rem_euclid(len);
        self.rom[offset as usize]
    }
}

impl Mapper for MapperNsf {
    fn wram_enabled(&self) -> bool {
        self.fds_ram.is_none()
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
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

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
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
        if self.s5b.is_some() {
            if (0xC000..=0xDFFF).contains(&addr) {
                self.s5b_addr = i32::from(value & 0x1F);
                return;
            }
            // an out-of-range selector blocks data writes
            if (0xE000..=0xFFFF).contains(&addr) && self.s5b_addr <= 15 {
                if let Some(s5b) = &mut self.s5b {
                    s5b.write_register(self.s5b_addr as usize, value);
                }
                return;
            }
        }
        if self.n163_iram.is_some() {
            if addr == 0xF800 {
                self.n163_addr = value;
                return;
            }
            if addr == 0x4800 {
                if let Some(iram) = &mut self.n163_iram {
                    iram[(self.n163_addr & 0x7F) as usize] = value;
                    if let Some(n163) = &mut self.n163 {
                        n163.iram[(self.n163_addr & 0x7F) as usize] = value;
                    }
                }
                if (self.n163_addr & 0x80) != 0 {
                    self.n163_addr = (self.n163_addr & 0x80) | (self.n163_addr.wrapping_add(1) & 0x7F);
                }
                return;
            }
            if (addr & 0xF800) == 0xE000 {
                if let Some(n163) = &mut self.n163 {
                    n163.set_sound_disabled((value & 0x40) != 0);
                }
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

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if let Some(fds) = &self.fds {
            if (0x4040..=0x4097).contains(&addr) {
                return fds.read(addr, ctx.open_bus);
            }
        }
        ctx.open_bus
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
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
            s5b.clock();
        }
        if let Some(mmc5) = &mut self.mmc5 {
            mmc5.clock(machine);
        }
        if let Some(opll) = &mut self.opll {
            // The VRC7's OPLL runs off its own ~3.58 MHz clock, so samples are
            // generated at a fixed 49716 Hz regardless of the console CPU rate.
            let cycles_per_sample = if machine == Machine::Pal {
                1662607.0 / 49716.0
            } else {
                1789772.5 / 49716.0
            };
            self.opll_timer += 1.0;
            if self.opll_timer >= cycles_per_sample {
                self.opll_timer -= cycles_per_sample;
                self.opll_out = i32::clamp(i32::from(opll.calc()), -4096, 4096);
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
            sum += self.opll_out as f32 * calibration::VRC7_STEP;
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
            sum += self.opll_out as f32 * calibration::VRC7_STEP * gains[AudioChannel::Vrc7.index()];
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
        if let Some(iram) = &self.n163_iram {
            w.write_bytes(&iram[..128]);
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
        if self.n163_iram.is_some() {
            let mut iram = [0u8; 128];
            r.read_into(&mut iram)?;
            if let Some(n163) = &mut self.n163 {
                n163.iram.copy_from_slice(&iram);
            }
            if let Some(dst) = &mut self.n163_iram {
                dst.copy_from_slice(&iram);
            }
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

/// NSF playback machine: runs init/play routines against the pseudo-cart bus.
pub struct NsfPlayer {
    pub header: NsfHeader,
    pub data: Vec<u8>,
    /// 1-based current song.
    pub current_song: i32,
    pub initialized: bool,
}

/// RAM trampoline: top of the 2 KiB internal RAM, away from the stack page and
/// the low RAM most NSFs use.
const TRAMP_ADDR: u16 = 0x07F0;

impl NsfPlayer {
    /// Parses an NSF/NSFE file into a player.
    pub fn new(file: &[u8]) -> EmuResult<NsfPlayer> {
        // An NSFe container must be fully materialized
        // (header AND prg data) before playback.
        let file = if file.len() >= 4 && &file[0..4] == b"NSFE" {
            nsfe_to_nsf(file)?
        } else {
            file.to_vec()
        };
        let header = NsfHeader::parse(&file)?;
        if file.len() < 0x80 {
            return Err(EmuError::invalid_rom("Truncated NSF file."));
        }
        let data = file[0x80..].to_vec();
        let current_song = header.starting_song;
        Ok(NsfPlayer {
            header,
            data,
            current_song,
            initialized: false,
        })
    }

    /// Machine mode implied by the header.
    pub fn machine(&self) -> Machine {
        if self.header.region == 1 {
            Machine::Pal
        } else {
            Machine::Ntsc
        }
    }

    /// JSR to the init routine via the RAM trampoline.
    pub fn init_song(&mut self, core: &mut MachineCore) {
        let machine = core.bus.machine;
        // zero RAM (NSF convention)
        core.bus.ram[..0x800].fill(0);
        if core.bus.cart.data.wram.len() >= 8192 {
            core.bus.cart.data.wram.fill(0);
        }
        // Reset NSF banks, expansion audio chips, FDS RAM, and 2A03 APU per NSF spec
        // so residual voices/DMC/pops from the previous track cannot bleed into the new track.
        core.bus.cart.mapper.reset_nsf_fds_memory();
        core.bus.apu.reset_for_nsf();

        // Trampoline: JSR init/play, then idle in a self-loop. Falling through
        // into unused RAM would execute BRK and corrupt the stack/APU state.
        let tramp = TRAMP_ADDR;
        core.bus.ram[tramp as usize] = 0x20; // JSR
        core.bus.ram[tramp as usize + 1] = self.header.init_addr as u8;
        core.bus.ram[tramp as usize + 2] = (self.header.init_addr >> 8) as u8;
        core.bus.ram[tramp as usize + 3] = 0x4C; // JMP $07F3
        core.bus.ram[tramp as usize + 4] = (tramp + 3) as u8;
        core.bus.ram[tramp as usize + 5] = ((tramp + 3) >> 8) as u8;

        core.cpu.a = (self.current_song - 1) as u8;
        core.cpu.x = u8::from(machine == Machine::Pal);
        core.cpu.s = 0xFD;
        core.cpu.set_p(0x24);
        core.cpu.pc = tramp;

        // run until the CPU falls into the JMP-loop (or a generous budget expires)
        let mut budget = 10_000_000i64;
        while budget > 0 {
            budget -= 1;
            core.step_cpu();
            if core.cpu.pc >= tramp + 3 && core.cpu.pc <= tramp + 5 {
                break;
            }
        }

        // Discard any audio samples accumulated while INIT ran and re-anchor
        // the high-pass filter so the new track starts cleanly without a pop.
        core.bus.apu.clear_samples();

        // switch the trampoline to the play call
        core.bus.ram[tramp as usize + 1] = self.header.play_addr as u8;
        core.bus.ram[tramp as usize + 2] = (self.header.play_addr >> 8) as u8;
        self.initialized = true;
    }

    /// Runs one video frame: call the play routine, then idle the CPU until the
    /// PPU completes the frame.
    pub fn step_frame(&mut self, core: &mut MachineCore) {
        if !self.initialized {
            self.init_song(core);
        }

        // restart the trampoline for this frame's play call
        core.cpu.s = 0xFD;
        core.cpu.pc = TRAMP_ADDR;

        core.bus.ppu.frame_complete = false;
        while !core.bus.ppu.frame_complete {
            core.step_cpu();
        }
    }
}
