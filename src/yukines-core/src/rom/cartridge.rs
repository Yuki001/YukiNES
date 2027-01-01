//! Cartridge model: `CartData` (owned ROM/RAM image) plus the mapper object.
//!
//! Cartridge ROM/RAM storage; mappers receive `&mut Cartridge` on each access
//! Cartridge Cart`) and shared `Prg`/`Chr`/`Wram` arrays. Rust splits that into
//! [`CartData`] (owned by the machine) and a mapper that only receives
//! `&CartData` / `&mut CartData` per call.

use crate::error::{EmuError, EmuResult};
use crate::mappers::common::flash_overlay::FlashOverlay;
use crate::mappers::common::page_table::{code_from_mirroring, mirror_from_code};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::savestate::{StateReader, StateWriter};
use std::path::{Path, PathBuf};

/// Battery save magic ("NSV1" read as a little-endian i32).
pub const SAV_MAGIC: u32 = 0x4E53_5631;
/// Default WRAM size (`$6000-$7FFF`).
pub const DEFAULT_WRAM_LEN: usize = 0x2000;
/// Default battery `.sav` WRAM payload size.
pub const BATTERY_BASE_LEN: usize = 0x2000;

/// NES 2.0 console type, including extended types from header byte 13.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConsoleKind {
    #[default]
    Standard = 0x00,
    VsSystem = 0x01,
    PlayChoice10 = 0x02,
    BitCorp = 0x03,
    Epsm = 0x04,
    Vt01Stn = 0x05,
    Vt02 = 0x06,
    Vt03 = 0x07,
    Vt09 = 0x08,
    Vt32 = 0x09,
    Vt369 = 0x0A,
    Um6578 = 0x0B,
    FcNetwork = 0x0C,
}

impl ConsoleKind {
    pub(crate) const fn from_header_code(code: u8) -> Self {
        match code {
            0x01 => Self::VsSystem,
            0x02 => Self::PlayChoice10,
            0x03 => Self::BitCorp,
            0x04 => Self::Epsm,
            0x05 => Self::Vt01Stn,
            0x06 => Self::Vt02,
            0x07 => Self::Vt03,
            0x08 => Self::Vt09,
            0x09 => Self::Vt32,
            0x0A => Self::Vt369,
            0x0B => Self::Um6578,
            0x0C => Self::FcNetwork,
            _ => Self::Standard,
        }
    }

    pub const fn is_vt(self) -> bool {
        matches!(self, Self::Vt01Stn) || self.is_onebus_vt()
    }

    pub const fn is_onebus_vt(self) -> bool {
        matches!(
            self,
            Self::Vt02 | Self::Vt03 | Self::Vt09 | Self::Vt32 | Self::Vt369
        )
    }
}

/// Cartridge data owned by the machine (ROM images plus board RAM).
#[derive(Clone, Debug)]
pub struct CartData {
    pub plug_through: Option<Box<super::plug_through::PlugThrough>>,
    pub prg: Vec<u8>,
    pub chr: Vec<u8>,
    /// Secondary ROM chip (NES 2.0 miscellaneous ROM or a computer's
    /// expansion card paired with the host ROM during loading).
    pub misc_rom: Vec<u8>,
    pub wram: Vec<u8>,
    pub chr_is_ram: bool,
    pub chr_rom_size: usize,
    /// Total CHR RAM, including the battery-backed tail.
    pub chr_ram_size: usize,
    /// Battery-backed tail of CHR RAM (NES 2.0 byte 11, high nibble).
    pub chr_ram_save_size: usize,
    /// NES 2.0 byte 10: volatile PRG RAM size (`64 << nibble`), 0 for iNES 1.0.
    pub prg_ram_size: usize,
    /// NES 2.0 byte 10: battery-backed PRG NVRAM size.
    pub prg_ram_save_size: usize,
    pub battery: bool,
    pub trainer: bool,
    /// Optional 512-byte iNES trainer image.
    pub trainer_data: Vec<u8>,
    /// NES 2.0 default expansion/input device (header byte 15).
    pub input_device: u8,
    /// Console type from iNES flags 7 (1 = VS System).
    pub console_type: u8,
    /// Decoded console type, including NES 2.0 extended types.
    pub console_kind: ConsoleKind,
    /// NES 2.0 byte 13 low/high nibbles for VS PPU and cabinet hardware.
    pub vs_ppu_model: u8,
    pub vs_hardware_type: u8,
    /// CRC32 of the concatenated PRG+CHR ROM payload.
    pub rom_crc32: u32,
    /// Derived from the current image at mapper creation, independent of save state.
    pub quirk: super::RomQuirk,
    pub fm2_rom_md5: Option<[u8; 16]>,
    pub mirroring: Mirroring,
    pub mapper_number: u16,
    pub submapper: u8,
    pub nes2: bool,
    /// The original iNES header had no explicit NES 2.0 RAM size fields.
    pub legacy_ines: bool,
    /// TV system: 0=NTSC, 1=PAL, 2=multi, 3=Dendy (NES 2.0 byte 12; iNES 1 byte 9).
    pub tv_system: u8,
    /// Power-on DIP switch value (multicart menus). There is no header field
    /// for it: the front end or a test harness sets it before the board powers
    /// up, and boards that ignore DIPs simply never read it.
    pub dip_switch: u8,
    /// Host audio preference, independent of the board and its save state.
    pub multiplex_n163: bool,
    pub rom_path: String,
    /// Optional host-selected .sav location, independent of the original media path.
    pub save_path: Option<PathBuf>,
    /// Active cheat list for this cartridge (patched at CPU-read time).
    pub cheats: Vec<crate::rom::cheats::Cheat>,
    /// True when the cartridge came from a Nintendo QuickDisk (`.qd`) image,
    /// including `.qd` images extracted from an archive.
    pub is_qd: bool,
    /// True when the cartridge came from a UNIF image (board metadata in the
    /// container, no header mirroring/PCB hints).
    pub from_unif: bool,
    /// UNIF-only board (`NO_INES` in `unif.c`) that owns its own implementation
    /// in [`crate::mappers::unif`].
    pub unif_board: Option<crate::rom::unif::UnifCustomBoard>,
}

impl Default for CartData {
    fn default() -> Self {
        CartData {
            plug_through: None,
            prg: Vec::new(),
            chr: Vec::new(),
            misc_rom: Vec::new(),
            wram: vec![0u8; DEFAULT_WRAM_LEN],
            chr_is_ram: false,
            chr_rom_size: 0,
            chr_ram_size: 0,
            chr_ram_save_size: 0,
            prg_ram_size: 0,
            prg_ram_save_size: 0,
            battery: false,
            trainer: false,
            trainer_data: Vec::new(),
            input_device: 0,
            console_type: 0,
            console_kind: ConsoleKind::Standard,
            vs_ppu_model: 0,
            vs_hardware_type: 0,
            rom_crc32: 0,
            quirk: super::RomQuirk::None,
            fm2_rom_md5: None,
            mirroring: Mirroring::Horizontal,
            mapper_number: 0,
            submapper: 0,
            nes2: false,
            legacy_ines: false,
            tv_system: 0,
            dip_switch: 0,
            multiplex_n163: false,
            rom_path: String::new(),
            save_path: None,
            cheats: Vec::new(),
            is_qd: false,
            from_unif: false,
            unif_board: None,
        }
    }
}

impl CartData {
    /// The BT-686 shares the iNES number but has no on-board row selector.
    pub(crate) fn is_yuxing(&self) -> bool {
        self.mapper_number == 169 && self.quirk != super::RomQuirk::Batong
    }

    /// The 4 KiB VT369 firmware at the front of the miscellaneous ROM area.
    pub fn vt369_embedded_rom(&self) -> Option<&[u8]> {
        self.misc_rom.get(..4096)
    }

    /// The 256-byte serial ROM, stored alone or after an embedded ROM.
    pub fn serial_rom_256(&self) -> Option<&[u8]> {
        let len = self.misc_rom.len();
        (len == 256 || len >= 4096 + 256).then(|| &self.misc_rom[len - 256..])
    }

    /// Whether VT369 firmware must be supplied separately from the cartridge.
    pub fn needs_vt369_external_bios(&self) -> bool {
        self.console_kind == ConsoleKind::Vt369 && self.vt369_embedded_rom().is_none()
    }

    /// Number of banks of `bank_size` bytes in PRG (at least 1
    /// `Math.Max(1, Prg.Length / 16384)` guards).
    #[inline]
    pub fn prg_bank_count(&self, bank_size: usize) -> usize {
        (self.prg.len() / bank_size).max(1)
    }

    /// Number of banks of `bank_size` bytes in CHR (at least 1).
    #[inline]
    pub fn chr_bank_count(&self, bank_size: usize) -> usize {
        (self.chr.len() / bank_size).max(1)
    }

    /// On power-of-two chips only the connected address lines matter.
    /// The mask also mirrors chips smaller than one bank and wraps negative banks.
    #[inline]
    fn bank_offset(len: usize, bank: i32, bank_size: usize, offset: usize) -> usize {
        let within = offset & (bank_size - 1);
        if len.is_power_of_two() && bank_size.is_power_of_two() {
            return ((bank as usize).wrapping_mul(bank_size) | within) & (len - 1);
        }
        let count = (len / bank_size).max(1) as i32;
        (bank.rem_euclid(count) as usize * bank_size + within) % len
    }

    /// Reads one byte from a PRG bank.
    #[inline]
    pub fn read_prg_bank(&self, bank: i32, bank_size: usize, offset: usize) -> u8 {
        if self.prg.is_empty() {
            return 0;
        }
        self.prg[Self::bank_offset(self.prg.len(), bank, bank_size, offset)]
    }

    /// Reads one byte from a CHR bank.
    #[inline]
    pub fn read_chr_bank(&self, bank: i32, bank_size: usize, offset: usize) -> u8 {
        if self.chr.is_empty() {
            return 0;
        }
        self.chr[Self::bank_offset(self.chr.len(), bank, bank_size, offset)]
    }

    /// Writes one byte into a CHR bank (only when CHR is RAM).
    #[inline]
    pub fn write_chr_bank(&mut self, bank: i32, bank_size: usize, offset: usize, val: u8) {
        if !self.chr_is_ram || self.chr.is_empty() {
            return;
        }
        let idx = Self::bank_offset(self.chr.len(), bank, bank_size, offset);
        self.chr[idx] = val;
    }

    /// 16 KB PRG bank mask (`Math.Max(1, Prg.Length / 16384) - 1`).
    #[inline]
    pub fn prg_bank_mask16(&self) -> i32 {
        self.prg_bank_count(16384) as i32 - 1
    }

    /// Presence of an ordinary external PRG RAM chip. The backing buffer
    /// has a minimum size even on NES 2.0 boards without a populated socket.
    /// Legacy headers and trainers may rely on an implicit RAM window.
    pub(crate) fn has_prg_ram(&self) -> bool {
        !self.nes2
            || self.legacy_ines
            || self.from_unif
            || self.trainer
            || self.battery
            || self.prg_ram_size != 0
            || self.prg_ram_save_size != 0
    }

    /// Applies the NES 2.0 PRG RAM size (byte 10) to `wram`, keeping at least 8 KB.
    pub fn resize_wram_from_header(&mut self, bytes: usize) {
        let len = bytes.max(DEFAULT_WRAM_LEN);
        if len != self.wram.len() {
            let old = std::mem::take(&mut self.wram);
            let mut wram = vec![0u8; len];
            let n = old.len().min(len);
            wram[..n].copy_from_slice(&old[..n]);
            self.wram = wram;
        }
    }

    pub(crate) fn keeps_work_ram(&self) -> bool {
        self.saved_work_ram_len(1) != 0
    }

    /// Persistent PRG pages occupy the first socket, followed by scratch RAM.
    /// A lone battery bit on a legacy image does not specify the capacity.
    pub fn saved_work_ram_len(&self, capacity: usize) -> usize {
        if self.quirk == super::RomQuirk::Fs005Mmc3Mirroring {
            // The header counts just the visible 8 KiB window.
            return capacity.min(32 * 1024);
        }
        if matches!(
            (self.mapper_number, self.prg_ram_save_size),
            (164 | 558, 512) | (529, 256)
        ) {
            // The header describes the separate 93C56/66 battery block.
            return 0;
        }
        if self.prg_ram_save_size != 0 {
            return capacity.min(self.prg_ram_save_size);
        }
        if !self.battery || (self.nes2 && (self.prg_ram_size != 0 || self.chr_ram_save_size != 0)) {
            return 0;
        }
        capacity
    }

    /// The original NSV1 format also allows an explicit dump of RAM on
    /// non-battery boards. Keep that path for tools and legacy saves.
    fn primary_save_len(&self, capacity: usize) -> usize {
        if self.battery || self.prg_ram_save_size != 0 {
            self.saved_work_ram_len(capacity)
        } else {
            capacity
        }
    }

    fn chr_nvram_on_main_chip(&self, mapper: &dyn Mapper) -> bool {
        self.chr_is_ram
            && (mapper.private_chr_ram_is_auxiliary() || mapper.private_chr_ram().is_none())
    }

    fn chr_nvram<'a>(&'a self, mapper: &'a dyn Mapper) -> &'a [u8] {
        let ram = if self.chr_nvram_on_main_chip(mapper) {
            &self.chr[..]
        } else {
            mapper.private_chr_ram().unwrap_or_default()
        };
        &ram[ram.len().saturating_sub(self.chr_ram_save_size)..]
    }

    fn load_chr_nvram(&mut self, mapper: &mut dyn Mapper, data: &[u8]) {
        let ram = if self.chr_nvram_on_main_chip(mapper) {
            &mut self.chr[..]
        } else {
            mapper.private_chr_ram_mut().unwrap_or_default()
        };
        let start = ram.len().saturating_sub(self.chr_ram_save_size);
        let size = data.len().min(ram.len() - start);
        ram[start..start + size].copy_from_slice(&data[..size]);
    }

    /// NSV1 stores the live work RAM first, followed by board-specific
    /// blocks. Optional CHR NVRAM follows the counted blocks so older
    /// readers still locate flash and EEPROM at their original positions.
    pub fn battery_bytes(&self, mapper: &dyn Mapper) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.battery_bytes_into(mapper, &mut bytes);
        bytes
    }

    fn battery_bytes_into(&self, mapper: &dyn Mapper, dst: &mut Vec<u8>) {
        let ram = mapper.private_wram().unwrap_or(&self.wram);
        let ram = &ram[..self.primary_save_len(ram.len())];
        let mut w = StateWriter::from_vec(std::mem::take(dst));
        // Magic, block count and the size-prefixed primary RAM.
        w.reserve_block(12 + ram.len());
        w.write_u32(SAV_MAGIC);
        // Fill the count after the board has streamed its private blocks.
        w.write_i32(0);
        w.write_sized_bytes(ram);
        let blocks = mapper.write_battery_blocks(Some(&mut w));
        let count = 1 + blocks as i32 + i32::from(mapper.persistent_prg());
        w.as_mut_vec()[4..8].copy_from_slice(&count.to_le_bytes());
        if mapper.persistent_prg() {
            w.write_sized_bytes(&self.prg);
        }
        let chr = self.chr_nvram(mapper);
        if !chr.is_empty() {
            w.write_bytes(b"CHRN");
            w.write_sized_bytes(chr);
        }
        *dst = w.into_bytes();
    }

    /// Restores an NSV1 payload or a raw RAM image.
    pub fn load_battery_bytes(&mut self, data: &[u8], mapper: &mut dyn Mapper) -> EmuResult<()> {
        let wram = if data.len() >= 8 && u32::from_le_bytes([data[0], data[1], data[2], data[3]]) == SAV_MAGIC {
            let mut r = StateReader::new(data);
            r.read_u32()?;
            let count = r.read_i32()?;
            let wram = r.read_sized_bytes()?;
            let mut blocks = Vec::new();
            for _ in 1..count {
                blocks.push(r.read_sized_bytes()?);
            }
            if mapper.persistent_prg() {
                if let Some(image) = blocks.pop().filter(|image| image.len() == self.prg.len()) {
                    self.prg.copy_from_slice(image);
                }
            }
            mapper.set_battery_slices(&blocks);
            if r.consume_prefix(b"CHRN") {
                self.load_chr_nvram(mapper, r.read_sized_bytes()?);
            }
            wram
        } else if self.prg_ram_save_size == 0 && self.chr_ram_save_size > 0 && data.len() == self.chr_ram_save_size {
            self.load_chr_nvram(mapper, data);
            return Ok(());
        } else {
            if !data.is_empty() && mapper.persistent_prg() && data.len() == self.prg.len() {
                self.prg.copy_from_slice(data);
                return Ok(());
            }
            // Standalone chip dumps (MMC6, MMC5, EEPROM and PRG flash)
            // have no NSV1 header. Only route an unambiguous size match to
            // the board. In particular, leave a full external WRAM image
            // alone on a board with a small internal RAM block.
            if !data.is_empty() && self.mapper_number != 20 {
                let blocks = mapper.get_battery_blocks();
                if let [block] = blocks.as_slice() {
                    if data.len() == block.len()
                        || (data.len() == self.prg_ram_save_size && data.len() < block.len())
                    {
                        mapper.set_battery_blocks(&[data.to_vec()]);
                        return Ok(());
                    }
                }
            }
            data
        };
        let n = self.primary_save_len(wram.len());
        let ram = mapper.private_wram_mut().unwrap_or(&mut self.wram);
        let n = n.min(ram.len());
        ram[..n].copy_from_slice(&wram[..n]);
        Ok(())
    }
}

/// Cartridge = owned data + mapper behaviour.
pub struct Cartridge {
    pub data: CartData,
    pub mapper: Box<dyn Mapper>,
}

impl Cartridge {
    /// Creates a cartridge from its data and board implementation.
    pub fn new(data: CartData, mapper: Box<dyn Mapper>) -> Self {
        Cartridge { data, mapper }
    }

    /// CPU read through the board mapping.
    #[inline]
    pub fn cpu_read(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.mapper.read_prg_bus(&mut self.data, addr, ctx)
    }

    /// Side-effect-free CPU read for debugging.
    #[inline]
    pub fn peek_cpu(&self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.mapper.peek_cpu(&self.data, addr, ctx)
    }

    /// CPU write through the board mapping.
    #[inline]
    pub fn cpu_write(&mut self, addr: u16, val: u8, ctx: &CpuBusCtx) {
        self.mapper.cpu_write(&mut self.data, addr, val, ctx);
    }

    /// PPU read through the board mapping.
    #[inline]
    pub fn ppu_read(&mut self, addr: u16, ctx: &PpuBusCtx) -> u8 {
        if let Some(value) = self
            .data
            .plug_through
            .as_ref()
            .and_then(|dev| dev.read_chr(addr))
        {
            return value;
        }
        self.mapper.ppu_read(&self.data, addr, ctx)
    }

    /// PPU write through the board mapping.
    #[inline]
    pub fn ppu_write(&mut self, addr: u16, val: u8, ctx: &PpuBusCtx) {
        if self
            .data
            .plug_through
            .as_mut()
            .is_some_and(|dev| dev.write_chr(addr, val))
        {
            return;
        }
        self.mapper.ppu_write(&mut self.data, addr, val, ctx);
    }

    /// PPU bus clock (A12 rising edges etc.).
    #[inline]
    pub fn ppu_clock(&mut self, addr_bus: u16, ctx: &PpuBusCtx) {
        if let Some(dev) = &mut self.data.plug_through {
            dev.ppu_tick(addr_bus);
        }
        self.mapper.ppu_clock(&mut self.data, addr_bus, ctx);
    }

    /// Nametable read through the board mapping.
    #[inline]
    pub fn read_nt(&mut self, addr: u16, ctx: &PpuBusCtx) -> u8 {
        self.mapper.read_nt(&self.data, addr, ctx)
    }

    /// Side-effect-free nametable read.
    #[inline]
    pub fn peek_nt(&self, addr: u16, ctx: &PpuBusCtx) -> u8 {
        self.mapper.peek_nt(&self.data, addr, ctx)
    }

    /// Nametable write through the board mapping.
    #[inline]
    pub fn write_nt(&mut self, addr: u16, val: u8) {
        self.mapper.write_nt(&mut self.data, addr, val);
    }

    /// Expansion-area read.
    #[inline]
    pub fn cpu_read_exp(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.mapper.cpu_read_exp(&self.data, addr, ctx)
    }

    /// Expansion-area write.
    #[inline]
    pub fn cpu_write_exp(&mut self, addr: u16, val: u8, ctx: &CpuBusCtx) {
        self.mapper.cpu_write_exp(&mut self.data, addr, val, ctx);
    }

    /// `$6000-$7FFF` read while WRAM is disabled.
    #[inline]
    pub fn cpu_read_wram(&mut self, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.mapper.cpu_read_wram(&self.data, addr, ctx)
    }

    /// `$6000-$7FFF` write notification.
    #[inline]
    pub fn cpu_write_wram(&mut self, addr: u16, val: u8, ctx: &CpuBusCtx) {
        self.mapper.cpu_write_wram(&mut self.data, addr, val, ctx);
    }

    /// Mapper-private `$0800-$0FFF` read.
    #[inline]
    pub fn cpu_read_ram_window(&mut self, addr: u16) -> u8 {
        self.mapper.cpu_read_ram_window(&self.data, addr)
    }

    /// Mapper-private `$0800-$0FFF` write.
    #[inline]
    pub fn cpu_write_ram_window(&mut self, addr: u16, val: u8) {
        self.mapper.cpu_write_ram_window(&mut self.data, addr, val);
    }

    /// IRQ line state.
    #[inline]
    pub fn irq_line(&self) -> bool {
        self.mapper.irq_line()
    }

    /// Power-on hook.
    pub fn power_on(&mut self) {
        self.mapper.power_on(&mut self.data);
    }

    /// A power cycle loses volatile work RAM and pattern memory independently.
    /// Flash and PRG batteries do not keep the pattern RAM powered.
    pub(crate) fn clear_volatile_ram(&mut self) {
        let keep = self.data.saved_work_ram_len(self.data.wram.len());
        self.data.wram[keep..].fill(0);
        if let Some(ram) = self.mapper.private_wram_mut() {
            let keep = self.data.saved_work_ram_len(ram.len());
            ram[keep..].fill(0);
        }
        let (main_keep, private_keep) = if self.data.chr_nvram_on_main_chip(self.mapper.as_ref()) {
            (self.data.chr_ram_save_size, 0)
        } else {
            (0, self.data.chr_ram_save_size)
        };
        if self.data.chr_is_ram && self.data.chr_rom_size == 0 {
            let n = self.data.chr.len().saturating_sub(main_keep);
            self.data.chr[..n].fill(0);
        }
        if let Some(ram) = self.mapper.private_chr_ram_mut() {
            let n = ram.len().saturating_sub(private_keep);
            ram[..n].fill(0);
        }
    }

    /// Reset-button hook (cartridge RAM preserved).
    pub fn reset(&mut self) {
        self.mapper.reset(&mut self.data);
    }

    /// Installs the iNES trainer image.
    pub fn load_trainer(&mut self, trainer: &[u8]) {
        self.mapper.load_trainer(&mut self.data, trainer);
    }

    /// Expansion-audio clock.
    #[inline]
    pub fn audio_clock(&mut self, machine: crate::machine::Machine) {
        self.mapper.audio_clock(machine);
    }

    /// Expansion-audio quarter-frame hook.
    pub fn audio_quarter_frame(&mut self) {
        self.mapper.audio_quarter_frame();
    }

    /// Expansion-audio half-frame hook.
    pub fn audio_half_frame(&mut self) {
        self.mapper.audio_half_frame();
    }

    /// Expansion-audio contribution to the mix.
    #[inline]
    pub fn mix_expansion_audio(&self, gains: &[f32]) -> f32 {
        self.mapper.mix_expansion_audio(&self.data, gains)
    }

    /// Some boards drive CIRAM only on particular writes, or leave the
    /// header wiring intact until the first write. Their legacy register
    /// blocks alone cannot tell which wiring was active at the save point.
    fn needs_mirroring_latch(&self) -> bool {
        matches!(
            self.data.mapper_number,
            14 | 28 | 35 | 40 | 41 | 42 | 51 | 56 | 57 | 90 | 103 | 106 | 116 | 117
                | 126 | 128 | 172 | 174 | 177 | 178 | 209 | 211 | 213 | 234 | 236 | 239
                | 252 | 253
        )
    }

    // Older iNES UNROM-512 saves only contained the first pattern page.
    // Keep the register block at the same offset, with extra RAM at the end.
    fn state_chr_len(&self) -> usize {
        if self.data.mapper_number == 30 && !self.data.nes2 && !self.data.from_unif {
            self.data.chr.len().min(8192)
        } else {
            self.data.chr.len()
        }
    }

    // UNIF SOROM used to expose just one chip. Keep CHR and the MMC1
    // registers at their original offsets and append the second chip.
    fn state_wram_len(&self) -> usize {
        if self.data.from_unif && self.data.mapper_number == 1 && self.data.wram.len() == 16384 {
            8192
        } else {
            self.data.wram.len()
        }
    }

    /// Minimum payload of the current cartridge snapshot. Legacy split
    /// layouts still write the rest of each RAM chip in WRMX or CHRX.
    pub fn state_size_lower_bound(&self) -> usize {
        let chr = if self.data.chr_is_ram {
            self.data.chr.len()
        } else {
            0
        };
        self.data.wram.len() + chr + self.mapper.state_size_lower_bound()
    }

    /// Serializes WRAM (and CHR when it is RAM) followed by the mapper state.
    pub fn save_state(&self, w: &mut StateWriter) {
        if self.data.quirk.needs_computer_id() {
            w.write_bytes(b"EDU1");
            w.write_u32(self.data.rom_crc32);
        }
        let wram_len = self.state_wram_len();
        w.write_bytes(&self.data.wram[..wram_len]);
        if self.data.chr_is_ram {
            w.write_bytes(&self.data.chr[..self.state_chr_len()]);
        }
        self.mapper.save_state(w);
        if wram_len < self.data.wram.len() {
            w.write_bytes(b"WRMX");
            w.write_bytes(&self.data.wram[wram_len..]);
        }
        if self.data.chr_is_ram && self.state_chr_len() < self.data.chr.len() {
            w.write_bytes(b"CHRX");
            w.write_bytes(&self.data.chr[self.state_chr_len()..]);
        }
        if self.needs_mirroring_latch() {
            w.write_bytes(b"MIRR");
            w.write_u8(code_from_mirroring(self.data.mirroring));
        }
        if let Some(original) = self.mapper.original_prg() {
            w.write_bytes(b"PRGD");
            FlashOverlay::difference(original, &self.data.prg).save_tagged(w, self.data.rom_crc32);
        }
        if let Some(original) = self.mapper.original_chr() {
            w.write_bytes(b"CHRD");
            FlashOverlay::difference(original, &self.data.chr).save_tagged(w, self.data.rom_crc32);
        }
    }

    /// Restores WRAM/CHR and the mapper state.
    pub fn load_state(&mut self, r: &mut StateReader<'_>, version: i32) -> EmuResult<()> {
        if self.data.quirk.needs_computer_id()
            && (!r.consume_prefix(b"EDU1") || r.read_u32()? != self.data.rom_crc32)
        {
            return Err(EmuError::corrupt_state(
                "Save state does not match the loaded learning computer or card.",
            ));
        }
        let wram_len = self.state_wram_len();
        r.read_into(&mut self.data.wram[..wram_len])?;
        if self.data.chr_is_ram {
            let chr_len = self.state_chr_len();
            r.read_into(&mut self.data.chr[..chr_len])?;
        }
        self.mapper.load_state(&mut self.data, r, version)?;
        if wram_len < self.data.wram.len() {
            if r.consume_prefix(b"WRMX") {
                r.read_into(&mut self.data.wram[wram_len..])?;
            } else {
                // Both bank selections addressed the same bytes in old states.
                self.data.wram.copy_within(..wram_len, wram_len);
            }
        }
        let chr_len = self.state_chr_len();
        if self.data.chr_is_ram && chr_len < self.data.chr.len() {
            let extra = &mut self.data.chr[chr_len..];
            if r.consume_prefix(b"CHRX") {
                r.read_into(extra)?;
            } else {
                extra.fill(0);
            }
        }
        if self.needs_mirroring_latch() && r.consume_prefix(b"MIRR") {
            self.data.mirroring = mirror_from_code(r.read_u8()?);
        }
        if let Some(original) = self.mapper.original_prg() {
            if r.consume_prefix(b"PRGD") {
                let mut changes = FlashOverlay::default();
                changes.load_tagged(r, original, self.data.rom_crc32)?;
                self.data.prg.copy_from_slice(original);
                changes.apply(&mut self.data.prg);
            } else if r.consume_prefix(b"PRGF") {
                r.read_into(&mut self.data.prg)?;
            } else if !self.mapper.persistent_prg() {
                self.data.prg.copy_from_slice(original);
            }
        }
        if let Some(original) = self.mapper.original_chr() {
            self.data.chr.copy_from_slice(original);
            if r.consume_prefix(b"CHRD") {
                let mut changes = FlashOverlay::default();
                changes.load_tagged(r, original, self.data.rom_crc32)?;
                changes.apply(&mut self.data.chr);
            }
        }
        Ok(())
    }

    /// Only contiguous, cartridge-owned RAM can be exposed directly to a
    /// frontend that may keep its pointer across resets and state restores.
    pub fn direct_save_ram_len(&self) -> Option<usize> {
        let size = self.data.saved_work_ram_len(self.data.wram.len());
        if !self.data.battery || size == 0
            || self.data.chr_ram_save_size != 0
            || self.mapper.private_wram().is_some()
            || self.mapper.persistent_prg()
            || self.mapper.write_battery_blocks(None) != 0
        {
            None
        } else {
            Some(size)
        }
    }

    /// Battery payload for this cartridge.
    pub fn battery_bytes(&self) -> Vec<u8> {
        self.data.battery_bytes(self.mapper.as_ref())
    }

    /// Exports the same payload while reusing a host-owned buffer.
    pub fn battery_bytes_into(&self, dst: &mut Vec<u8>) {
        self.data.battery_bytes_into(self.mapper.as_ref(), dst);
    }

    /// Restores a battery payload.
    pub fn load_battery_bytes(&mut self, data: &[u8]) -> EmuResult<()> {
        let Cartridge { data: cart, mapper } = self;
        cart.load_battery_bytes(data, mapper.as_mut())
    }

    /// Battery save path beside a ROM. QuickDisk (`.qd`) images (whether loaded
    /// directly or from an archive) use `.qd.sav` so a side-by-side `game.fds`
    /// and `game.qd` cannot overwrite each other.
    pub fn battery_path_for_kind(rom_path: &str, is_qd: bool) -> PathBuf {
        Path::new(rom_path).with_extension(Self::battery_extension(rom_path, is_qd))
    }

    fn battery_extension(rom_path: &str, is_qd: bool) -> &'static str {
        if is_qd
            || Path::new(rom_path)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("qd"))
        {
            "qd.sav"
        } else {
            "sav"
        }
    }

    /// Battery save path inferred from a ROM path's extension.
    pub fn battery_path_for(rom_path: &str) -> std::path::PathBuf {
        Self::battery_path_for_kind(rom_path, false)
    }

    /// Battery save path for this cartridge, respecting detected image format.
    pub fn battery_path(&self) -> PathBuf {
        self.data.storage_path(Self::battery_extension(&self.data.rom_path, self.data.is_qd))
    }

    pub(crate) fn load_battery_if_present(&mut self) -> EmuResult<()> {
        if self.data.battery && !self.data.rom_path.is_empty() {
            let ext = Self::battery_extension(&self.data.rom_path, self.data.is_qd);
            if let Some(bytes) = self.data.read_storage(ext)? {
                self.load_battery_bytes(&bytes)?;
            }
        }
        Ok(())
    }

    /// Best-effort save for callers that only need the resulting path.
    pub fn save_battery(&self) -> Option<PathBuf> {
        self.try_save_battery().ok().flatten()
    }

    pub(crate) fn try_save_battery(&self) -> EmuResult<Option<PathBuf>> {
        if !self.data.battery || self.data.rom_path.is_empty() {
            return Ok(None);
        }
        let path = self.battery_path();
        self.data.write_storage(&path, &self.battery_bytes())?;
        Ok(Some(path))
    }

    /// Loads a battery payload from an explicit path.
    pub fn load_battery(&mut self, sav_path: &std::path::Path) -> EmuResult<()> {
        let data = std::fs::read(sav_path)?;
        self.load_battery_bytes(&data)
    }
}

impl std::fmt::Debug for Cartridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cartridge")
            .field("mapper_number", &self.data.mapper_number)
            .field("prg_len", &self.data.prg.len())
            .field("chr_len", &self.data.chr.len())
            .field("wram_len", &self.data.wram.len())
            .field("mirroring", &self.data.mirroring)
            .finish()
    }
}
