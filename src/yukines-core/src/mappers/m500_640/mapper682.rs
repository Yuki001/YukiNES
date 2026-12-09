//! NES 2.0 Mapper 682 — Broke Studio Rainbow Mapper.
//!
//! FPGA-based homebrew/conversion board featuring:
//! - Flexible PRG-ROM / WRAM / FPGA-RAM banking at `$6000-$7FFF` and `$8000-$FFFF`
//! - 8 KiB dual-port FPGA RAM (`$4800-$4FFF` fixed + `$5000-$5FFF` switchable + `$415C-$415F` port)
//! - Flexible 512 B..8 KiB CHR banking across CHR-ROM, CHR-RAM, FPGA RAM, and CIRAM
//! - Per-nametable source/fill/extended-attribute/extended-BG modes, split window, and extended sprites
//! - Scanline IRQ (PPU bus snooping), 16-bit CPU cycle IRQ, NMI/IRQ vector redirection
//! - Built-in OAM fast/ext code generator (`$4280-$4785`)
//! - VRC6-compatible expansion audio (`$41A0-$41AA`) + `$4011` IPCM DAC readback
//! - S29-series PRG/CHR NOR Flash command state machines with sparse page-diff persistence

use std::collections::BTreeMap;

use crate::audio::vrc6::Vrc6Audio;
use crate::audio::AudioChannel;
use crate::error::EmuError;
use crate::machine::Machine;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const MAPPER_VERSION: u8 = 0x21;
const FPGA_RAM_SIZE: usize = 0x2000;
const OAM_CODE_SIZE: usize = 0x506;
const FLASH_PAGE_SIZE: usize = 0x1000;
const FLASH_BATTERY_MAGIC: [u8; 4] = *b"RBF1";

#[derive(Clone, Copy, Debug, Default)]
struct NtControl {
    attr_ext_mode: bool,
    bg_ext_mode: bool,
    fpga_ram_src: u8,
    fill_mode: bool,
    source: u8,
}

impl NtControl {
    fn to_byte(self) -> u8 {
        u8::from(self.attr_ext_mode)
            | (u8::from(self.bg_ext_mode) << 1)
            | ((self.fpga_ram_src & 0x03) << 2)
            | (u8::from(self.fill_mode) << 5)
            | ((self.source & 0x03) << 6)
    }

    fn from_byte(value: u8) -> Self {
        Self {
            attr_ext_mode: (value & 0x01) != 0,
            bg_ext_mode: (value & 0x02) != 0,
            fpga_ram_src: (value & 0x0C) >> 2,
            fill_mode: (value & 0x20) != 0,
            source: (value & 0xC0) >> 6,
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bool(self.attr_ext_mode);
        w.write_bool(self.bg_ext_mode);
        w.write_u8(self.fpga_ram_src);
        w.write_bool(self.fill_mode);
        w.write_u8(self.source);
    }

    fn load_state(&mut self, r: &mut StateReader<'_>) -> Result<(), EmuError> {
        self.attr_ext_mode = r.read_bool()?;
        self.bg_ext_mode = r.read_bool()?;
        self.fpga_ram_src = r.read_u8()? & 0x03;
        self.fill_mode = r.read_bool()?;
        self.source = r.read_u8()? & 0x03;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum FlashMode {
    WaitingForCommand = 0,
    Write = 1,
    Erase = 2,
}

impl FlashMode {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Write,
            2 => Self::Erase,
            _ => Self::WaitingForCommand,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum FlashModel {
    S29Al008 = 0,
    S29Al016 = 1,
    S29Jl032 = 2,
    S29Gl064S = 3,
}

impl FlashModel {
    fn from_size(size: usize) -> Self {
        match size {
            0x10_0000 => Self::S29Al008,
            0x20_0000 => Self::S29Al016,
            0x40_0000 => Self::S29Jl032,
            0x80_0000 => Self::S29Gl064S,
            _ => Self::S29Al008,
        }
    }
}

/// Sparse 4 KiB page overlay over an immutable ROM buffer so flash writes and
/// erases are cleanly isolated for both save-state rollbacks and battery saves.
#[derive(Clone, Debug, Default)]
struct FlashOverlay {
    pages: BTreeMap<u32, Box<[u8; FLASH_PAGE_SIZE]>>,
}

impl FlashOverlay {
    fn read(&self, base: &[u8], addr: usize) -> u8 {
        if base.is_empty() {
            return 0;
        }
        let abs = addr % base.len();
        if self.pages.is_empty() {
            return base[abs];
        }
        let page_idx = (abs / FLASH_PAGE_SIZE) as u32;
        if let Some(page) = self.pages.get(&page_idx) {
            page[abs & (FLASH_PAGE_SIZE - 1)]
        } else {
            base[abs]
        }
    }

    fn ensure_page_mut(&mut self, base: &[u8], page_idx: u32) -> &mut [u8; FLASH_PAGE_SIZE] {
        self.pages.entry(page_idx).or_insert_with(|| {
            let mut buf = Box::new([0xFFu8; FLASH_PAGE_SIZE]);
            let start = (page_idx as usize) * FLASH_PAGE_SIZE;
            if start < base.len() {
                let len = (base.len() - start).min(FLASH_PAGE_SIZE);
                buf[..len].copy_from_slice(&base[start..start + len]);
            }
            buf
        })
    }

    fn program_byte(&mut self, base: &[u8], addr: usize, value: u8) {
        if addr >= base.len() {
            return;
        }
        let page_idx = (addr / FLASH_PAGE_SIZE) as u32;
        let off = addr & (FLASH_PAGE_SIZE - 1);
        let page = self.ensure_page_mut(base, page_idx);
        page[off] &= value;
    }

    fn erase_range(&mut self, base: &[u8], start: usize, end: usize) {
        let end = end.min(base.len());
        if start >= end {
            return;
        }
        let first_page = start / FLASH_PAGE_SIZE;
        let last_page = (end - 1) / FLASH_PAGE_SIZE;
        for p in first_page..=last_page {
            let p_start = p * FLASH_PAGE_SIZE;
            let lo = start.saturating_sub(p_start);
            let hi = (end - p_start).min(FLASH_PAGE_SIZE);
            if lo == 0 && hi == FLASH_PAGE_SIZE {
                self.pages
                    .insert(p as u32, Box::new([0xFFu8; FLASH_PAGE_SIZE]));
            } else {
                let page = self.ensure_page_mut(base, p as u32);
                page[lo..hi].fill(0xFF);
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u32(self.pages.len() as u32);
        for (&page_idx, data) in &self.pages {
            w.write_u32(page_idx);
            w.write_bytes(data.as_slice());
        }
    }

    fn load_state(
        &mut self,
        r: &mut StateReader<'_>,
        max_rom_len: usize,
    ) -> Result<(), EmuError> {
        let count = r.read_u32()? as usize;
        let max_pages = max_rom_len.div_ceil(FLASH_PAGE_SIZE);
        if count > max_pages {
            return Err(EmuError::corrupt_state(
                "Mapper 682 flash overlay page count exceeds ROM size.",
            ));
        }
        let mut pages = BTreeMap::new();
        for _ in 0..count {
            let page_idx = r.read_u32()?;
            if (page_idx as usize) >= max_pages {
                return Err(EmuError::corrupt_state(
                    "Mapper 682 flash overlay page index out of bounds.",
                ));
            }
            let mut buf = Box::new([0u8; FLASH_PAGE_SIZE]);
            r.read_into(buf.as_mut_slice())?;
            pages.insert(page_idx, buf);
        }
        self.pages = pages;
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct FlashS29 {
    model: FlashModel,
    mode: FlashMode,
    cycle: u8,
    software_id: bool,
    unlock_bypass: bool,
    overlay: FlashOverlay,
}

impl FlashS29 {
    fn new(size: usize) -> Self {
        Self {
            model: FlashModel::from_size(size),
            mode: FlashMode::WaitingForCommand,
            cycle: 0,
            software_id: false,
            unlock_bypass: false,
            overlay: FlashOverlay::default(),
        }
    }

    fn reset_state(&mut self) {
        self.mode = FlashMode::WaitingForCommand;
        self.cycle = 0;
    }

    fn is_software_id_mode(&self) -> bool {
        self.software_id
    }

    fn read_data(&self, base: &[u8], addr: usize) -> u8 {
        self.overlay.read(base, addr)
    }

    fn read_software_id(&self, addr: usize) -> u8 {
        match addr & 0x1FF {
            0x00 => 0x01,
            0x02 => match self.model {
                FlashModel::S29Al008 => 0x5B,
                FlashModel::S29Al016 => 0x49,
                FlashModel::S29Jl032 | FlashModel::S29Gl064S => 0x7E,
            },
            0x1C => match self.model {
                FlashModel::S29Jl032 => 0x0A,
                FlashModel::S29Gl064S => 0x10,
                _ => 0xFF,
            },
            0x1E => match self.model {
                FlashModel::S29Jl032 | FlashModel::S29Gl064S => 0x00,
                _ => 0xFF,
            },
            _ => 0xFF,
        }
    }

    fn process_unlock_bypass(&mut self, value: u8) {
        if self.cycle == 0 {
            if value == 0xA0 {
                self.mode = FlashMode::Write;
            } else if value == 0x90 {
                self.cycle += 1;
            } else {
                self.reset_state();
            }
        } else if self.cycle == 1 {
            if value == 0x00 {
                self.unlock_bypass = false;
            }
            self.reset_state();
        }
    }

    fn write(&mut self, base: &[u8], addr: usize, value: u8) {
        if base.is_empty() {
            return;
        }
        let cmd = addr & 0xFFF;
        match self.mode {
            FlashMode::WaitingForCommand => {
                if self.unlock_bypass {
                    self.process_unlock_bypass(value);
                    return;
                }
                if value == 0xF0 {
                    // Software reset / autoselect exit is valid at any command cycle.
                    self.reset_state();
                    self.software_id = false;
                    return;
                }
                if self.cycle == 0 {
                    if cmd == 0xAAA && value == 0xAA {
                        self.cycle += 1;
                    }
                } else if self.cycle == 1 && cmd == 0x555 && value == 0x55 {
                    self.cycle += 1;
                } else if self.cycle == 2 && cmd == 0xAAA {
                    self.cycle += 1;
                    match value {
                        0x20 => {
                            self.reset_state();
                            self.unlock_bypass = true;
                        }
                        0x80 => self.mode = FlashMode::Erase,
                        0x90 => {
                            self.reset_state();
                            self.software_id = true;
                        }
                        0xA0 => self.mode = FlashMode::Write,
                        _ => {}
                    }
                } else {
                    self.cycle = 0;
                }
            }
            FlashMode::Write => {
                self.overlay.program_byte(base, addr, value);
                self.reset_state();
            }
            FlashMode::Erase => {
                if value == 0xF0 {
                    self.reset_state();
                    self.software_id = false;
                    return;
                }
                if self.cycle == 3 {
                    if cmd == 0xAAA && value == 0xAA {
                        self.cycle += 1;
                    } else {
                        self.reset_state();
                    }
                } else if self.cycle == 4 {
                    if cmd == 0x555 && value == 0x55 {
                        self.cycle += 1;
                    } else {
                        self.reset_state();
                    }
                } else if self.cycle == 5 {
                    if cmd == 0xAAA && value == 0x10 {
                        self.overlay.erase_range(base, 0, base.len());
                    } else if value == 0x30 {
                        let page_count = base.len() / 0x10000;
                        let page = addr / 0x10000;
                        if page_count > 0 && page == page_count - 1 {
                            let sector_sizes: &[usize] = match self.model {
                                FlashModel::S29Al008 | FlashModel::S29Al016 => &[32, 8, 8, 16],
                                FlashModel::S29Jl032 | FlashModel::S29Gl064S => {
                                    &[8, 8, 8, 8, 8, 8, 8, 8]
                                }
                            };
                            let offset_kb = (addr & 0xFFFF) / 1024;
                            let mut seg_offset = 0usize;
                            let mut seg_size = 0usize;
                            for &sz in sector_sizes {
                                if seg_offset + sz > offset_kb {
                                    seg_size = sz;
                                    break;
                                }
                                seg_offset += sz;
                            }
                            let start = page * 0x10000 + seg_offset * 1024;
                            let end = start + seg_size * 1024;
                            self.overlay.erase_range(base, start, end);
                        } else if page < page_count {
                            let start = page * 0x10000;
                            let end = start + 0x10000;
                            self.overlay.erase_range(base, start, end);
                        }
                    }
                    self.reset_state();
                }
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.mode as u8);
        w.write_u8(self.cycle);
        w.write_bool(self.software_id);
        w.write_bool(self.unlock_bypass);
        self.overlay.save_state(w);
    }

    fn load_state(
        &mut self,
        r: &mut StateReader<'_>,
        max_rom_len: usize,
    ) -> Result<(), EmuError> {
        self.mode = FlashMode::from_u8(r.read_u8()?);
        self.cycle = r.read_u8()?;
        self.software_id = r.read_bool()?;
        self.unlock_bypass = r.read_bool()?;
        self.overlay.load_state(r, max_rom_len)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum CpuMemSource {
    PrgRom(usize),
    WorkRam(usize),
    FpgaRam(usize),
}

#[derive(Clone, Copy)]
enum PpuMemSource {
    ChrRom(usize),
    ChrRam(usize),
    FpgaRam(usize),
    NametableRam(usize),
}

/// Mapper 682: Broke Studio Rainbow Mapper.
pub struct Mapper682 {
    fpga_ram: Box<[u8; FPGA_RAM_SIZE]>,
    ciram: Box<[u8; 0x800]>,
    /// Dedicated CHR-RAM when the cartridge has both CHR-ROM and CHR-RAM.
    extra_chr_ram: Vec<u8>,
    prg_rom_len: usize,
    chr_rom_len: usize,

    vrc6: Vrc6Audio,
    audio_exp_pin6: bool,
    audio_exp_pin9: bool,
    audio_to_4011: bool,
    audio_volume: u8,
    audio_last_output: u8,

    prg_flash: FlashS29,
    chr_flash: FlashS29,

    high_banks: [u16; 8],
    low_banks: [u16; 2],
    chr_banks: [u16; 16],

    fpga_ram_bank: u8,
    high_mode: u8,
    low_mode: u8,
    chr_mode: u8,
    chr_source: u8,
    window_enabled: bool,
    sprite_ext_mode: bool,
    bg_ext_mode_offset: u8,

    nt_banks: [u8; 4],
    nt_control: [NtControl; 4],

    fill_mode_tile_index: u8,
    fill_mode_attr_index: u8,

    window_control: NtControl,
    window_bank: u8,
    window_x1: u8,
    window_x2: u8,
    window_y1: u8,
    window_y2: u8,
    window_scroll_x: u8,
    window_scroll_y: u8,
    in_window: bool,

    sl_irq_enabled: bool,
    sl_irq_pending: bool,
    sl_irq_scanline: u8,
    sl_irq_offset: u8,

    last_ppu_read_addr: u16,
    scanline_counter: i16,
    ppu_idle_counter: u8,
    nt_read_counter: u8,
    ppu_read_counter: u8,

    in_frame: bool,
    in_hblank: bool,
    jitter_counter: u8,
    parity_counter: bool,
    irq_asserted: bool,

    cpu_irq_counter: u16,
    cpu_irq_reload_value: u16,
    cpu_irq_enabled: bool,
    cpu_irq_pending: bool,
    cpu_irq_enable_after_ack: bool,
    cpu_irq_ack_on_4011: bool,

    fpga_ram_addr: u16,
    fpga_ram_inc: u8,

    nmi_vector_enabled: bool,
    irq_vector_enabled: bool,
    nmi_vector_addr: u16,
    irq_vector_addr: u16,

    override_tile_fetch: bool,
    ext_data: u8,
    nt_fetch_counter: u8,

    sprite_ext_data: [u8; 64],
    oam_pos_y: [u8; 64],
    oam_mappings: [u8; 8],
    sprite_ext_bank: u8,
    large_sprites: bool,
    oam_addr: u8,
    oam_sprite_limit: u8,

    oam_ext_update_page: u8,
    oam_slow_update_page: u8,
    oam_code: Box<[u8; OAM_CODE_SIZE]>,
    oam_code_locked: bool,

    esp_enabled: bool,
    wifi_irq_enabled: bool,
    wifi_irq_pending: bool,
    data_sent: bool,
    data_received: bool,
    data_ready: bool,
    send_src_addr: u8,
    recv_dst_addr: u8,
}

impl Mapper682 {
    pub fn new(cart: &CartData) -> Self {
        let extra_chr_ram = if !cart.chr_is_ram && cart.chr_ram_size > 0 {
            vec![0u8; cart.chr_ram_size]
        } else {
            Vec::new()
        };
        let chr_rom_len = if cart.chr_is_ram { 0 } else { cart.chr.len() };
        let mut board = Self {
            fpga_ram: Box::new([0u8; FPGA_RAM_SIZE]),
            ciram: Box::new([0u8; 0x800]),
            extra_chr_ram,
            prg_rom_len: cart.prg.len(),
            chr_rom_len,
            vrc6: Vrc6Audio::new(),
            audio_exp_pin6: false,
            audio_exp_pin9: false,
            audio_to_4011: false,
            audio_volume: 0x0F,
            audio_last_output: 0,
            prg_flash: FlashS29::new(cart.prg.len()),
            chr_flash: FlashS29::new(chr_rom_len),
            high_banks: [0; 8],
            low_banks: [0; 2],
            chr_banks: [0; 16],
            fpga_ram_bank: 0,
            high_mode: 0,
            low_mode: 0,
            chr_mode: 0,
            chr_source: 0,
            window_enabled: false,
            sprite_ext_mode: false,
            bg_ext_mode_offset: 0,
            nt_banks: [0; 4],
            nt_control: [NtControl::default(); 4],
            fill_mode_tile_index: 0,
            fill_mode_attr_index: 0,
            window_control: NtControl::default(),
            window_bank: 0,
            window_x1: 0,
            window_x2: 0,
            window_y1: 0,
            window_y2: 0,
            window_scroll_x: 0,
            window_scroll_y: 0,
            in_window: false,
            sl_irq_enabled: false,
            sl_irq_pending: false,
            sl_irq_scanline: 0,
            sl_irq_offset: 0x87,
            last_ppu_read_addr: 0,
            scanline_counter: -1,
            ppu_idle_counter: 0,
            nt_read_counter: 0,
            ppu_read_counter: 0,
            in_frame: false,
            in_hblank: false,
            jitter_counter: 0,
            parity_counter: false,
            irq_asserted: false,
            cpu_irq_counter: 0,
            cpu_irq_reload_value: 0,
            cpu_irq_enabled: false,
            cpu_irq_pending: false,
            cpu_irq_enable_after_ack: false,
            cpu_irq_ack_on_4011: false,
            fpga_ram_addr: 0,
            fpga_ram_inc: 0,
            nmi_vector_enabled: false,
            irq_vector_enabled: false,
            nmi_vector_addr: 0,
            irq_vector_addr: 0,
            override_tile_fetch: false,
            ext_data: 0,
            nt_fetch_counter: 0,
            sprite_ext_data: [0; 64],
            oam_pos_y: [0; 64],
            oam_mappings: [0; 8],
            sprite_ext_bank: 0,
            large_sprites: false,
            oam_addr: 0,
            oam_sprite_limit: 0,
            oam_ext_update_page: 0x06,
            oam_slow_update_page: 0x07,
            oam_code: Box::new([0u8; OAM_CODE_SIZE]),
            oam_code_locked: false,
            esp_enabled: false,
            wifi_irq_enabled: false,
            wifi_irq_pending: false,
            data_sent: false,
            data_received: false,
            data_ready: false,
            send_src_addr: 0,
            recv_dst_addr: 0,
        };
        board.apply_reset_registers();
        board
    }

    fn apply_reset_registers(&mut self) {
        for &(addr, val) in &[
            (0x4100u16, 0x00u8),
            (0x4108, 0x00),
            (0x4118, 0x00),
            (0x4120, 0x00),
            (0x4130, 0x00),
            (0x4140, 0x00),
            (0x4126, 0x00),
            (0x4127, 0x00),
            (0x4128, 0x01),
            (0x4129, 0x01),
            (0x412E, 0x00),
            (0x412A, 0x00),
            (0x412B, 0x00),
            (0x412C, 0x00),
            (0x412D, 0x00),
            (0x412F, 0x80),
            (0x4241, 0x07),
            (0x4242, 0x06),
            (0x4152, 0x00),
            (0x4153, 0x87),
            (0x415A, 0x00),
            (0x416B, 0x00),
            (0x4190, 0x00),
            (0x41A9, 0x00),
            (0x41AA, 0x0F),
        ] {
            self.write_reg(addr, val);
        }
    }

    fn update_irq_status(&mut self) {
        let active = (self.cpu_irq_enabled && self.cpu_irq_pending)
            || (self.sl_irq_enabled && self.sl_irq_pending);
        if active && !self.irq_asserted {
            self.jitter_counter = 0;
        }
        self.irq_asserted = active;
    }

    fn exit_frame(&mut self, clear_oam_addr: bool) {
        self.in_frame = false;
        self.in_hblank = false;
        self.scanline_counter = -1;
        self.nt_fetch_counter = 0;
        self.nt_read_counter = 0;
        self.last_ppu_read_addr = 0;
        if clear_oam_addr {
            self.oam_addr = 0;
        }
        self.sl_irq_pending = false;
        self.update_irq_status();
    }

    fn ack_cpu_irq(&mut self) {
        self.cpu_irq_enabled = self.cpu_irq_enable_after_ack;
        self.cpu_irq_pending = false;
        self.update_irq_status();
    }

    fn resolve_low(&self, addr: u16) -> CpuMemSource {
        let (reg, size, offset) = if self.low_mode != 0 {
            let slot = usize::from((addr - 0x6000) >> 12);
            (slot, 0x1000usize, usize::from(addr & 0x0FFF))
        } else {
            (0usize, 0x2000usize, usize::from(addr & 0x1FFF))
        };
        let bank_reg = self.low_banks[reg];
        match bank_reg >> 14 {
            0 | 1 => CpuMemSource::PrgRom(usize::from(bank_reg & 0x7FFF) * size + offset),
            2 => CpuMemSource::WorkRam(usize::from(bank_reg & 0x3FFF) * size + offset),
            _ => CpuMemSource::FpgaRam(usize::from(bank_reg & 0x3FFF) * size + offset),
        }
    }

    fn resolve_high(&self, addr: u16) -> CpuMemSource {
        let (reg, size, offset) = match self.high_mode {
            0 => (0usize, 0x8000usize, usize::from(addr & 0x7FFF)),
            1 => {
                if addr < 0xC000 {
                    (0, 0x4000, usize::from(addr & 0x3FFF))
                } else {
                    (4, 0x4000, usize::from(addr & 0x3FFF))
                }
            }
            2 => {
                if addr < 0xC000 {
                    (0, 0x4000, usize::from(addr & 0x3FFF))
                } else if addr < 0xE000 {
                    (4, 0x2000, usize::from(addr & 0x1FFF))
                } else {
                    (6, 0x2000, usize::from(addr & 0x1FFF))
                }
            }
            3 => {
                let slot = usize::from((addr - 0x8000) >> 13) * 2;
                (slot, 0x2000, usize::from(addr & 0x1FFF))
            }
            _ => {
                let slot = usize::from((addr - 0x8000) >> 12);
                (slot, 0x1000, usize::from(addr & 0x0FFF))
            }
        };
        let bank_reg = self.high_banks[reg];
        let base = usize::from(bank_reg & 0x7FFF) * size + offset;
        if (bank_reg & 0x8000) != 0 {
            CpuMemSource::WorkRam(base)
        } else {
            CpuMemSource::PrgRom(base)
        }
    }

    fn read_cpu_source(&self, cart: &CartData, src: CpuMemSource, allow_flash_id: bool) -> u8 {
        match src {
            CpuMemSource::PrgRom(off) => {
                if cart.prg.is_empty() {
                    0
                } else {
                    let abs = off % cart.prg.len();
                    if allow_flash_id && self.prg_flash.is_software_id_mode() {
                        self.prg_flash.read_software_id(abs)
                    } else {
                        self.prg_flash.read_data(&cart.prg, abs)
                    }
                }
            }
            CpuMemSource::WorkRam(off) => {
                if cart.wram.is_empty() {
                    0
                } else {
                    cart.wram[off % cart.wram.len()]
                }
            }
            CpuMemSource::FpgaRam(off) => self.fpga_ram[off & (FPGA_RAM_SIZE - 1)],
        }
    }

    fn write_cpu_source(&mut self, cart: &mut CartData, src: CpuMemSource, value: u8) {
        match src {
            CpuMemSource::PrgRom(off) => {
                if !cart.prg.is_empty() {
                    let abs = off % cart.prg.len();
                    self.prg_flash.write(&cart.prg, abs, value);
                }
            }
            CpuMemSource::WorkRam(off) => {
                if !cart.wram.is_empty() {
                    let len = cart.wram.len();
                    cart.wram[off % len] = value;
                }
            }
            CpuMemSource::FpgaRam(off) => {
                self.fpga_ram[off & (FPGA_RAM_SIZE - 1)] = value;
            }
        }
    }

    fn resolve_ppu(&self, addr: u16) -> PpuMemSource {
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            match self.chr_source {
                3 => PpuMemSource::NametableRam(usize::from(addr & 0x07FF)),
                2 => PpuMemSource::FpgaRam(usize::from(addr & 0x0FFF)),
                src => {
                    let mode = self.chr_mode.min(4);
                    let bank_size = 0x2000usize >> mode;
                    let slot = usize::from(addr) / bank_size;
                    let offset = usize::from(addr) & (bank_size - 1);
                    let abs = usize::from(self.chr_banks[slot]) * bank_size + offset;
                    if src == 0 {
                        PpuMemSource::ChrRom(abs)
                    } else {
                        PpuMemSource::ChrRam(abs)
                    }
                }
            }
        } else {
            let nt = usize::from((addr >> 10) & 0x03);
            let offset = usize::from(addr & 0x03FF);
            let bank = usize::from(self.nt_banks[nt]);
            match self.nt_control[nt].source {
                0 => PpuMemSource::NametableRam(bank * 0x400 + offset),
                1 => PpuMemSource::ChrRam(bank * 0x400 + offset),
                2 => PpuMemSource::FpgaRam((bank & 0x03) * 0x400 + offset),
                _ => PpuMemSource::ChrRom(bank * 0x400 + offset),
            }
        }
    }

    fn read_chr_rom(&self, cart: &CartData, off: usize) -> u8 {
        if cart.chr_is_ram || cart.chr.is_empty() {
            0
        } else {
            self.chr_flash.read_data(&cart.chr, off)
        }
    }

    fn read_chr_ram(&self, cart: &CartData, off: usize) -> u8 {
        if cart.chr_is_ram {
            if cart.chr.is_empty() {
                0
            } else {
                cart.chr[off % cart.chr.len()]
            }
        } else if self.extra_chr_ram.is_empty() {
            0
        } else {
            self.extra_chr_ram[off % self.extra_chr_ram.len()]
        }
    }

    fn write_chr_ram(&mut self, cart: &mut CartData, off: usize, val: u8) {
        if cart.chr_is_ram {
            if !cart.chr.is_empty() {
                let len = cart.chr.len();
                cart.chr[off % len] = val;
            }
        } else if !self.extra_chr_ram.is_empty() {
            let len = self.extra_chr_ram.len();
            self.extra_chr_ram[off % len] = val;
        }
    }

    fn internal_read_vram(&self, cart: &CartData, addr: u16) -> u8 {
        match self.resolve_ppu(addr) {
            PpuMemSource::ChrRom(off) => self.read_chr_rom(cart, off),
            PpuMemSource::ChrRam(off) => self.read_chr_ram(cart, off),
            PpuMemSource::FpgaRam(off) => self.fpga_ram[off & (FPGA_RAM_SIZE - 1)],
            PpuMemSource::NametableRam(off) => self.ciram[off & 0x07FF],
        }
    }

    fn internal_write_vram(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match self.resolve_ppu(addr) {
            PpuMemSource::ChrRom(off) => {
                // Only pattern-table writes ($0000-$1FFF) reach the CHR flash command decoder.
                if (addr & 0x3FFF) < 0x2000 && !cart.chr_is_ram && !cart.chr.is_empty() {
                    let abs = off % cart.chr.len();
                    self.chr_flash.write(&cart.chr, abs, value);
                }
            }
            PpuMemSource::ChrRam(off) => self.write_chr_ram(cart, off, value),
            PpuMemSource::FpgaRam(off) => {
                self.fpga_ram[off & (FPGA_RAM_SIZE - 1)] = value;
            }
            PpuMemSource::NametableRam(off) => {
                self.ciram[off & 0x07FF] = value;
            }
        }
    }

    fn read_chr_ext(&self, cart: &CartData, fetch_addr: usize, ppu_addr: u16) -> u8 {
        match self.chr_source {
            0 => self.read_chr_rom(cart, fetch_addr),
            1 => self.read_chr_ram(cart, fetch_addr),
            2 => self.fpga_ram[fetch_addr & (FPGA_RAM_SIZE - 1)],
            _ => self.ciram[usize::from(ppu_addr & 0x07FF)],
        }
    }

    fn process_sprite_eval(&mut self) {
        let mut sprite_count = 0usize;
        let scanline = i32::from(self.scanline_counter);
        let height = if self.large_sprites { 16 } else { 8 };
        self.oam_mappings = [0; 8];
        for (i, &y) in self.oam_pos_y.iter().enumerate() {
            let y = i32::from(y);
            if scanline >= y && scanline < y + height {
                self.oam_mappings[sprite_count] = i as u8;
                sprite_count += 1;
                if sprite_count >= 8 {
                    break;
                }
            }
        }
    }

    fn detect_scanline_start(&mut self, addr: u16) {
        if (0x2000..=0x2FFF).contains(&addr) {
            if self.last_ppu_read_addr == addr {
                self.nt_read_counter = self.nt_read_counter.wrapping_add(1);
                if self.nt_read_counter >= 2 {
                    if !self.in_frame {
                        self.in_frame = true;
                        self.scanline_counter = 0;
                    } else {
                        self.scanline_counter = self.scanline_counter.wrapping_add(1);
                    }
                    self.process_sprite_eval();
                    self.nt_fetch_counter = 0;
                    // Detection fetch is read #1 of the scanline (valid offsets 1..=170).
                    self.ppu_read_counter = 1;
                    self.nt_read_counter = 0;
                    self.in_hblank = false;
                }
            } else {
                self.nt_read_counter = 0;
            }
        } else {
            self.nt_read_counter = 0;
        }
    }

    fn update_in_window_flag(&mut self) {
        let scanline = if self.nt_fetch_counter >= 49 {
            (self.scanline_counter.wrapping_add(1)) as u8
        } else {
            self.scanline_counter as u8
        };
        let y_match = if self.window_y1 <= self.window_y2 {
            scanline >= self.window_y1 && scanline <= self.window_y2
        } else {
            scanline <= self.window_y2 || scanline >= self.window_y1
        };

        let column = self.nt_fetch_counter.wrapping_add(1) % 50;
        let x_match = if self.window_x1 <= self.window_x2 {
            column >= self.window_x1 && column <= self.window_x2
        } else {
            column <= self.window_x2 || column >= self.window_x1
        };

        self.in_window = x_match && y_match;
    }

    fn read_vram_bus(&mut self, cart: &CartData, mut addr: u16) -> u8 {
        if self.chr_flash.is_software_id_mode() {
            if let PpuMemSource::ChrRom(off) = self.resolve_ppu(addr) {
                if !cart.chr_is_ram && !cart.chr.is_empty() {
                    return self.chr_flash.read_software_id(off % cart.chr.len());
                }
            }
        }

        self.ppu_read_counter = self.ppu_read_counter.wrapping_add(1);
        self.detect_scanline_start(addr);

        if self.in_frame
            && i16::from(self.sl_irq_scanline) == self.scanline_counter
            && self.sl_irq_offset == self.ppu_read_counter
        {
            self.sl_irq_pending = true;
            self.update_irq_status();
        }

        self.ppu_idle_counter = 3;
        self.last_ppu_read_addr = addr;

        if !self.in_frame {
            return self.internal_read_vram(cart, addr);
        }

        if (0x2000..=0x2FFF).contains(&addr) {
            let is_attr_fetch = (addr & 0x3FF) >= 0x3C0;
            if !is_attr_fetch {
                self.nt_fetch_counter = self.nt_fetch_counter.wrapping_add(1);
                if self.nt_fetch_counter == 33 {
                    self.in_hblank = true;
                }
                self.in_window = false;
                if self.window_enabled {
                    self.update_in_window_flag();
                }
            }

            let ctrl = if self.in_window {
                self.window_control
            } else {
                self.nt_control[usize::from((addr >> 10) & 0x03)]
            };

            let mut shift = 0u8;
            if self.in_window {
                let scanline = if self.nt_fetch_counter >= 49 {
                    (self.scanline_counter.wrapping_add(1)) as u8
                } else {
                    self.scanline_counter as u8
                };
                let window_scanline =
                    ((u16::from(scanline) + u16::from(self.window_scroll_y)) % 240) as u8;
                let column = self.nt_fetch_counter.wrapping_add(1) % 50;
                let col_x = column.wrapping_add(self.window_scroll_x) & 0x1F;
                let nt_addr = (u16::from(window_scanline / 8) * 32) + u16::from(col_x);
                if !is_attr_fetch {
                    addr = nt_addr;
                } else {
                    addr = 0x3C0
                        + u16::from(((window_scanline >> 2) & 0xF8) | (col_x >> 2));
                    shift = (((nt_addr >> 4) & 0x04) | (nt_addr & 0x02)) as u8;
                }
            }

            if !is_attr_fetch {
                self.override_tile_fetch = ctrl.bg_ext_mode;
                if ctrl.attr_ext_mode || ctrl.bg_ext_mode {
                    let ext_idx =
                        (usize::from(ctrl.fpga_ram_src & 0x03) * 0x400) + usize::from(addr & 0x3FF);
                    self.ext_data = self.fpga_ram[ext_idx & (FPGA_RAM_SIZE - 1)];
                }
                if ctrl.fill_mode {
                    return self.fill_mode_tile_index;
                }
            } else if ctrl.fill_mode {
                return self.fill_mode_attr_index.wrapping_mul(0x55);
            } else if ctrl.attr_ext_mode {
                let attr = (self.ext_data & 0xC0) >> 6;
                return attr.wrapping_mul(0x55);
            }

            if self.in_window {
                let win_idx = (usize::from(self.window_bank & 0x03) * 0x400
                    + usize::from(addr & 0x3FF))
                    & (FPGA_RAM_SIZE - 1);
                let byte = self.fpga_ram[win_idx];
                return if is_attr_fetch {
                    ((byte >> shift) & 0x03).wrapping_mul(0x55)
                } else {
                    byte
                };
            }
        } else {
            let is_bg_fetch = self.nt_fetch_counter < 33 || self.nt_fetch_counter >= 49;
            if self.in_window && is_bg_fetch {
                let scanline = if self.nt_fetch_counter >= 49 {
                    (self.scanline_counter.wrapping_add(1)) as u8
                } else {
                    self.scanline_counter as u8
                };
                let window_scanline =
                    ((u16::from(scanline) + u16::from(self.window_scroll_y)) % 240) as u8;
                if self.override_tile_fetch {
                    let fetch_addr = usize::from(addr & 0x0FF8)
                        | usize::from(window_scanline & 0x07)
                        | (usize::from(self.ext_data & 0x3F) << 12)
                        | (usize::from(self.bg_ext_mode_offset) << 18);
                    return self.read_chr_ext(cart, fetch_addr, addr);
                } else {
                    let fetch_addr = (addr & 0x1FF8) | u16::from(window_scanline & 0x07);
                    return self.internal_read_vram(cart, fetch_addr);
                }
            } else if self.override_tile_fetch && is_bg_fetch {
                let fetch_addr = usize::from(addr & 0x0FFF)
                    | (usize::from(self.ext_data & 0x3F) << 12)
                    | (usize::from(self.bg_ext_mode_offset) << 18);
                return self.read_chr_ext(cart, fetch_addr, addr);
            } else if self.sprite_ext_mode && !is_bg_fetch {
                let slot = usize::from((self.nt_fetch_counter - 33) >> 1) & 0x07;
                let sprite_index = usize::from(self.oam_mappings[slot]) & 0x3F;
                let fetch_addr = if self.large_sprites {
                    (usize::from(self.sprite_ext_bank) << 21)
                        | (usize::from(self.sprite_ext_data[sprite_index]) << 13)
                        | usize::from(addr & 0x1FFF)
                } else {
                    (usize::from(self.sprite_ext_bank) << 20)
                        | (usize::from(self.sprite_ext_data[sprite_index]) << 12)
                        | usize::from(addr & 0x0FFF)
                };
                return self.read_chr_ext(cart, fetch_addr, addr);
            }
        }

        self.internal_read_vram(cart, addr)
    }

    fn generate_ext_update(&mut self) {
        if self.oam_code_locked {
            return;
        }
        self.oam_code_locked = true;
        let limit = usize::from(self.oam_sprite_limit & 0x3F);
        let mut i = 2usize;
        for spr in 0..=limit {
            let ram_idx = (0x1800 + usize::from(self.oam_ext_update_page & 0x07) * 0x100 + spr * 4)
                & (FPGA_RAM_SIZE - 1);
            self.oam_code[i] = 0xA9; // LDA #imm
            self.oam_code[i + 1] = self.fpga_ram[ram_idx];
            self.oam_code[i + 2] = 0x8D; // STA $42xx
            self.oam_code[i + 3] = spr as u8;
            self.oam_code[i + 4] = 0x42;
            i += 5;
        }
        self.oam_code[i] = 0x60; // RTS
    }

    fn generate_oam_slow_update(&mut self) {
        if self.oam_code_locked {
            return;
        }
        self.oam_code_locked = true;
        let oam_index_limit = usize::from(((self.oam_sprite_limit & 0x3F) << 2) | 3);
        let mut i = 0usize;
        for j in 0..=oam_index_limit {
            let ram_idx = (0x1800 + usize::from(self.oam_slow_update_page & 0x07) * 0x100 + j)
                & (FPGA_RAM_SIZE - 1);
            self.oam_code[i] = 0xA9; // LDA #imm
            self.oam_code[i + 1] = self.fpga_ram[ram_idx];
            self.oam_code[i + 2] = 0x8D; // STA $2004
            self.oam_code[i + 3] = 0x04;
            self.oam_code[i + 4] = 0x20;
            i += 5;
        }
        self.oam_code[i] = 0x60; // RTS
    }

    fn write_audio_reg(&mut self, addr: u16, value: u8) {
        match addr & 0x0F {
            0x00..=0x02 => self.vrc6.write_pulse(0, usize::from(addr & 0x0F), value),
            0x03..=0x05 => self.vrc6.write_pulse(1, usize::from((addr & 0x0F) - 3), value),
            0x06..=0x08 => self.vrc6.write_saw(usize::from((addr & 0x0F) - 6), value),
            0x09 => {
                self.audio_exp_pin6 = (value & 0x01) != 0;
                self.audio_exp_pin9 = (value & 0x02) != 0;
                self.audio_to_4011 = (value & 0x04) != 0;
            }
            0x0A => self.audio_volume = value & 0x0F,
            _ => {}
        }
    }

    fn write_reg(&mut self, addr: u16, value: u8) {
        match addr {
            0x4100 => {
                self.high_mode = value & 0x07;
                self.low_mode = (value & 0x80) >> 7;
            }
            0x4106..=0x4107 => {
                let idx = usize::from(addr - 0x4106);
                self.low_banks[idx] = (self.low_banks[idx] & 0x00FF) | (u16::from(value) << 8);
            }
            0x4108..=0x410F => {
                let idx = usize::from(addr - 0x4108);
                self.high_banks[idx] = (self.high_banks[idx] & 0x00FF) | (u16::from(value) << 8);
            }
            0x4115 => {
                self.fpga_ram_bank = value & 0x01;
            }
            0x4116..=0x4117 => {
                let idx = usize::from(addr - 0x4116);
                self.low_banks[idx] = (self.low_banks[idx] & 0xFF00) | u16::from(value);
            }
            0x4118..=0x411F => {
                let idx = usize::from(addr - 0x4118);
                self.high_banks[idx] = (self.high_banks[idx] & 0xFF00) | u16::from(value);
            }
            0x4120 => {
                self.chr_mode = value & 0x07;
                self.window_enabled = (value & 0x10) != 0;
                self.sprite_ext_mode = (value & 0x20) != 0;
                self.chr_source = (value & 0xC0) >> 6;
            }
            0x4121 => self.bg_ext_mode_offset = value & 0x1F,
            0x4124 => self.fill_mode_tile_index = value,
            0x4125 => self.fill_mode_attr_index = value & 0x03,
            0x4126..=0x4129 => self.nt_banks[usize::from(addr - 0x4126)] = value,
            0x412A..=0x412D => {
                self.nt_control[usize::from(addr - 0x412A)] = NtControl::from_byte(value);
            }
            0x412E => self.window_bank = value & 0x03,
            0x412F => {
                self.window_control = NtControl::from_byte(value);
            }
            0x4130..=0x413F => {
                let idx = usize::from(addr - 0x4130);
                self.chr_banks[idx] = (self.chr_banks[idx] & 0x00FF) | (u16::from(value) << 8);
            }
            0x4140..=0x414F => {
                let idx = usize::from(addr - 0x4140);
                self.chr_banks[idx] = (self.chr_banks[idx] & 0xFF00) | u16::from(value);
            }
            0x4150 => self.sl_irq_scanline = value,
            0x4151 => self.sl_irq_enabled = true,
            0x4152 => {
                self.sl_irq_enabled = false;
                self.sl_irq_pending = false;
                self.update_irq_status();
            }
            0x4153 => self.sl_irq_offset = value.clamp(1, 170),
            0x4157 => {
                // Hardware has a 1-cycle delay before parity reset lands.
                self.parity_counter = true;
            }
            0x4158 => {
                self.cpu_irq_reload_value =
                    (self.cpu_irq_reload_value & 0x00FF) | (u16::from(value) << 8);
            }
            0x4159 => {
                self.cpu_irq_reload_value = (self.cpu_irq_reload_value & 0xFF00) | u16::from(value);
            }
            0x415A => {
                self.cpu_irq_enabled = (value & 0x01) != 0;
                self.cpu_irq_enable_after_ack = (value & 0x02) != 0;
                self.cpu_irq_ack_on_4011 = (value & 0x04) != 0;
                self.cpu_irq_pending = false;
                if self.cpu_irq_enabled {
                    self.cpu_irq_counter = self.cpu_irq_reload_value;
                }
                self.update_irq_status();
            }
            0x415B => self.ack_cpu_irq(),
            0x415C => {
                self.fpga_ram_addr =
                    (self.fpga_ram_addr & 0x00FF) | (u16::from(value & 0x1F) << 8);
            }
            0x415D => {
                self.fpga_ram_addr = (self.fpga_ram_addr & 0xFF00) | u16::from(value);
            }
            0x415E => self.fpga_ram_inc = value,
            0x415F => {
                self.fpga_ram[usize::from(self.fpga_ram_addr & 0x1FFF)] = value;
                self.fpga_ram_addr =
                    self.fpga_ram_addr.wrapping_add(u16::from(self.fpga_ram_inc)) & 0x1FFF;
            }
            0x416B => {
                self.nmi_vector_enabled = (value & 0x01) != 0;
                self.irq_vector_enabled = (value & 0x02) != 0;
            }
            0x416C => {
                self.nmi_vector_addr = (self.nmi_vector_addr & 0x00FF) | (u16::from(value) << 8);
            }
            0x416D => {
                self.nmi_vector_addr = (self.nmi_vector_addr & 0xFF00) | u16::from(value);
            }
            0x416E => {
                self.irq_vector_addr = (self.irq_vector_addr & 0x00FF) | (u16::from(value) << 8);
            }
            0x416F => {
                self.irq_vector_addr = (self.irq_vector_addr & 0xFF00) | u16::from(value);
            }
            0x4170 => self.window_x1 = value & 0x1F,
            0x4171 => self.window_x2 = value & 0x1F,
            0x4172 => self.window_y1 = value,
            0x4173 => self.window_y2 = value,
            0x4174 => self.window_scroll_x = value & 0x1F,
            0x4175 => self.window_scroll_y = value.min(239),
            0x4190 => {
                self.esp_enabled = (value & 0x01) != 0;
                self.wifi_irq_enabled = (value & 0x02) != 0;
            }
            0x4191 => self.data_received = false,
            0x4192 => self.data_sent = false,
            0x4193 => self.recv_dst_addr = value & 0x07,
            0x4194 => self.send_src_addr = value & 0x07,
            0x41A0..=0x41AA => self.write_audio_reg(addr, value),
            0x4200..=0x423F => self.sprite_ext_data[usize::from(addr - 0x4200)] = value,
            0x4240 => self.sprite_ext_bank = value & 0x07,
            0x4241 => self.oam_slow_update_page = value & 0x07,
            0x4242 => self.oam_ext_update_page = value & 0x07,
            0x4243 => self.oam_sprite_limit = value & 0x3F,
            _ => {}
        }
    }
}

impl Mapper for Mapper682 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn handles_apu_regs(&self) -> bool {
        true
    }

    fn observes_ppu_writes(&self) -> bool {
        true
    }

    fn on_ppu_reg_write(&mut self, reg: u8, val: u8) {
        match reg {
            0 => self.large_sprites = (val & 0x20) != 0,
            3 => self.oam_addr = val,
            4 => {
                if (self.oam_addr & 0x03) == 0 {
                    self.oam_pos_y[usize::from(self.oam_addr >> 2)] = val;
                }
                self.oam_addr = self.oam_addr.wrapping_add(1);
            }
            _ => {}
        }
    }

    fn power_on(&mut self, _cart: &mut CartData) {
        self.apply_reset_registers();
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.apply_reset_registers();
    }

    fn clear_irq_line(&mut self) {
        self.irq_asserted = false;
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.jitter_counter = self.jitter_counter.wrapping_add(1);
        self.parity_counter = !self.parity_counter;

        if self.cpu_irq_enabled && self.cpu_irq_counter != 0 {
            self.cpu_irq_counter -= 1;
            if self.cpu_irq_counter == 0 {
                self.cpu_irq_counter = self.cpu_irq_reload_value;
                self.cpu_irq_pending = true;
                self.update_irq_status();
            }
        }

        if self.ppu_idle_counter != 0 {
            self.ppu_idle_counter -= 1;
            if self.ppu_idle_counter == 0 {
                self.exit_frame(true);
            }
        }
    }

    fn cpu_read_apu_reg(&mut self, _cart: &CartData, addr: u16, val: u8) -> u8 {
        if addr == 0x4011 {
            if self.cpu_irq_ack_on_4011 {
                self.ack_cpu_irq();
            }
            if self.audio_to_4011 {
                return self.audio_last_output.wrapping_shl(1);
            }
        }
        val
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if (0x4800..=0x4FFF).contains(&addr) {
            return self.fpga_ram[0x1800 + usize::from(addr & 0x07FF)];
        }
        if (0x5000..=0x5FFF).contains(&addr) {
            let base = usize::from(self.fpga_ram_bank & 0x01) * 0x1000;
            return self.fpga_ram[base + usize::from(addr & 0x0FFF)];
        }
        match addr {
            0x4100 => self.high_mode | (self.low_mode << 7),
            0x4120 => {
                self.chr_mode
                    | (u8::from(self.window_enabled) << 4)
                    | (u8::from(self.sprite_ext_mode) << 5)
                    | (self.chr_source << 6)
            }
            0x412A..=0x412D => self.nt_control[usize::from(addr - 0x412A)].to_byte(),
            0x412F => self.window_control.to_byte(),
            0x4150 => {
                if self.in_frame {
                    self.scanline_counter as u8
                } else {
                    0xFF
                }
            }
            0x4151 => {
                self.sl_irq_pending = false;
                self.update_irq_status();
                (u8::from(self.in_hblank) << 7) | (u8::from(self.in_frame) << 6)
            }
            0x4154 => self.jitter_counter,
            0x4157 => u8::from(self.parity_counter) << 7,
            0x415F => {
                let value = self.fpga_ram[usize::from(self.fpga_ram_addr & 0x1FFF)];
                self.fpga_ram_addr =
                    self.fpga_ram_addr.wrapping_add(u16::from(self.fpga_ram_inc)) & 0x1FFF;
                value
            }
            0x4160 => MAPPER_VERSION,
            0x4161 => {
                u8::from(self.wifi_irq_enabled && self.wifi_irq_pending)
                    | (u8::from(self.cpu_irq_enabled && self.cpu_irq_pending) << 6)
                    | (u8::from(self.sl_irq_enabled && self.sl_irq_pending) << 7)
            }
            0x4190 => u8::from(self.esp_enabled) | (u8::from(self.wifi_irq_enabled) << 1),
            0x4191 => (u8::from(self.data_ready) << 6) | (u8::from(self.data_received) << 7),
            0x4192 => u8::from(self.data_sent) << 7,
            0x4280..=0x47FF => {
                if addr == 0x4280 {
                    self.generate_oam_slow_update();
                } else if addr == 0x4282 {
                    self.generate_ext_update();
                }
                if addr >= 0x4282 {
                    self.oam_code_locked = false;
                }
                let off = usize::from(addr - 0x4280);
                if off < OAM_CODE_SIZE {
                    self.oam_code[off]
                } else {
                    ctx.open_bus
                }
            }
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if (0x4800..=0x4FFF).contains(&addr) {
            self.fpga_ram[0x1800 + usize::from(addr & 0x07FF)] = val;
            return;
        }
        if (0x5000..=0x5FFF).contains(&addr) {
            let base = usize::from(self.fpga_ram_bank & 0x01) * 0x1000;
            self.fpga_ram[base + usize::from(addr & 0x0FFF)] = val;
            return;
        }
        if (0x4100..=0x4785).contains(&addr) {
            self.write_reg(addr, val);
        }
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let src = self.resolve_low(addr);
        self.read_cpu_source(cart, src, true)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let src = self.resolve_low(addr);
        self.write_cpu_source(cart, src, val);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match addr {
            0xFFFA | 0xFFFB => {
                self.exit_frame(false);
                if self.nmi_vector_enabled {
                    return if (addr & 1) != 0 {
                        (self.nmi_vector_addr >> 8) as u8
                    } else {
                        self.nmi_vector_addr as u8
                    };
                }
                let src = self.resolve_high(addr);
                return self.read_cpu_source(cart, src, false);
            }
            0xFFFE | 0xFFFF => {
                if self.irq_vector_enabled {
                    return if (addr & 1) != 0 {
                        (self.irq_vector_addr >> 8) as u8
                    } else {
                        self.irq_vector_addr as u8
                    };
                }
                let src = self.resolve_high(addr);
                return self.read_cpu_source(cart, src, false);
            }
            _ => {}
        }
        let src = self.resolve_high(addr);
        self.read_cpu_source(cart, src, true)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match addr {
            0xFFFA | 0xFFFB if self.nmi_vector_enabled => {
                return if (addr & 1) != 0 {
                    (self.nmi_vector_addr >> 8) as u8
                } else {
                    self.nmi_vector_addr as u8
                };
            }
            0xFFFE | 0xFFFF if self.irq_vector_enabled => {
                return if (addr & 1) != 0 {
                    (self.irq_vector_addr >> 8) as u8
                } else {
                    self.irq_vector_addr as u8
                };
            }
            _ => {}
        }
        let src = self.resolve_high(addr);
        self.read_cpu_source(cart, src, false)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let src = self.resolve_high(addr);
        self.write_cpu_source(cart, src, val);
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_vram_bus(cart, addr & 0x1FFF)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.internal_write_vram(cart, addr & 0x1FFF, val);
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.read_vram_bus(cart, 0x2000 | (addr & 0x0FFF))
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.internal_read_vram(cart, 0x2000 | (addr & 0x0FFF))
    }

    fn write_nt(&mut self, cart: &mut CartData, addr: u16, val: u8) {
        self.internal_write_vram(cart, 0x2000 | (addr & 0x0FFF), val);
    }

    fn audio_clock(&mut self, _machine: Machine) {
        self.vrc6.clock();
        self.audio_last_output = self.vrc6.raw_output();
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        if self.audio_exp_pin6 || self.audio_exp_pin9 {
            self.vrc6.output() * (f32::from(self.audio_volume) / 15.0)
        } else {
            0.0
        }
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Vrc6
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        if self.prg_flash.overlay.pages.is_empty() && self.chr_flash.overlay.pages.is_empty() {
            return Vec::new();
        }
        let mut w = StateWriter::new();
        w.write_bytes(&FLASH_BATTERY_MAGIC);
        self.prg_flash.overlay.save_state(&mut w);
        self.chr_flash.overlay.save_state(&mut w);
        vec![w.into_bytes()]
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        let Some(block) = blocks.first() else {
            return;
        };
        if block.len() < FLASH_BATTERY_MAGIC.len() || block[..4] != FLASH_BATTERY_MAGIC {
            return;
        }
        let mut r = StateReader::new(&block[4..]);
        let mut prg = FlashOverlay::default();
        let mut chr = FlashOverlay::default();
        if prg.load_state(&mut r, self.prg_rom_len).is_ok()
            && chr.load_state(&mut r, self.chr_rom_len).is_ok()
        {
            self.prg_flash.overlay = prg;
            self.chr_flash.overlay = chr;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(self.fpga_ram.as_slice());
        w.write_bytes(self.ciram.as_slice());
        w.write_u32(self.extra_chr_ram.len() as u32);
        w.write_bytes(&self.extra_chr_ram);

        self.vrc6.save_state(w);
        w.write_bool(self.audio_exp_pin6);
        w.write_bool(self.audio_exp_pin9);
        w.write_bool(self.audio_to_4011);
        w.write_u8(self.audio_volume);
        w.write_u8(self.audio_last_output);

        self.prg_flash.save_state(w);
        self.chr_flash.save_state(w);

        for &b in &self.high_banks {
            w.write_u16(b);
        }
        for &b in &self.low_banks {
            w.write_u16(b);
        }
        for &b in &self.chr_banks {
            w.write_u16(b);
        }
        w.write_u8(self.fpga_ram_bank);
        w.write_u8(self.high_mode);
        w.write_u8(self.low_mode);
        w.write_u8(self.chr_mode);
        w.write_u8(self.chr_source);
        w.write_bool(self.window_enabled);
        w.write_bool(self.sprite_ext_mode);
        w.write_u8(self.bg_ext_mode_offset);
        w.write_bytes(&self.nt_banks);
        for ctrl in &self.nt_control {
            ctrl.save_state(w);
        }
        w.write_u8(self.fill_mode_tile_index);
        w.write_u8(self.fill_mode_attr_index);
        self.window_control.save_state(w);
        w.write_u8(self.window_bank);
        w.write_u8(self.window_x1);
        w.write_u8(self.window_x2);
        w.write_u8(self.window_y1);
        w.write_u8(self.window_y2);
        w.write_u8(self.window_scroll_x);
        w.write_u8(self.window_scroll_y);
        w.write_bool(self.in_window);

        w.write_bool(self.sl_irq_enabled);
        w.write_bool(self.sl_irq_pending);
        w.write_u8(self.sl_irq_scanline);
        w.write_u8(self.sl_irq_offset);

        w.write_u16(self.last_ppu_read_addr);
        w.write_i16(self.scanline_counter);
        w.write_u8(self.ppu_idle_counter);
        w.write_u8(self.nt_read_counter);
        w.write_u8(self.ppu_read_counter);
        w.write_bool(self.in_frame);
        w.write_bool(self.in_hblank);
        w.write_u8(self.jitter_counter);
        w.write_bool(self.parity_counter);
        w.write_bool(self.irq_asserted);

        w.write_u16(self.cpu_irq_counter);
        w.write_u16(self.cpu_irq_reload_value);
        w.write_bool(self.cpu_irq_enabled);
        w.write_bool(self.cpu_irq_pending);
        w.write_bool(self.cpu_irq_enable_after_ack);
        w.write_bool(self.cpu_irq_ack_on_4011);

        w.write_u16(self.fpga_ram_addr);
        w.write_u8(self.fpga_ram_inc);
        w.write_bool(self.nmi_vector_enabled);
        w.write_bool(self.irq_vector_enabled);
        w.write_u16(self.nmi_vector_addr);
        w.write_u16(self.irq_vector_addr);

        w.write_bool(self.override_tile_fetch);
        w.write_u8(self.ext_data);
        w.write_u8(self.nt_fetch_counter);
        w.write_bytes(&self.sprite_ext_data);
        w.write_bytes(&self.oam_pos_y);
        w.write_bytes(&self.oam_mappings);
        w.write_u8(self.sprite_ext_bank);
        w.write_bool(self.large_sprites);
        w.write_u8(self.oam_addr);
        w.write_u8(self.oam_sprite_limit);
        w.write_u8(self.oam_ext_update_page);
        w.write_u8(self.oam_slow_update_page);
        w.write_bytes(self.oam_code.as_slice());
        w.write_bool(self.oam_code_locked);

        w.write_bool(self.esp_enabled);
        w.write_bool(self.wifi_irq_enabled);
        w.write_bool(self.wifi_irq_pending);
        w.write_bool(self.data_sent);
        w.write_bool(self.data_received);
        w.write_bool(self.data_ready);
        w.write_u8(self.send_src_addr);
        w.write_u8(self.recv_dst_addr);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> Result<(), EmuError> {
        r.read_into(self.fpga_ram.as_mut_slice())?;
        r.read_into(self.ciram.as_mut_slice())?;
        let extra_len = r.read_u32()? as usize;
        if extra_len != self.extra_chr_ram.len() {
            return Err(EmuError::corrupt_state(
                "Mapper 682 extra CHR-RAM length mismatch.",
            ));
        }
        r.read_into(&mut self.extra_chr_ram)?;

        self.vrc6.load_state(r)?;
        self.audio_exp_pin6 = r.read_bool()?;
        self.audio_exp_pin9 = r.read_bool()?;
        self.audio_to_4011 = r.read_bool()?;
        self.audio_volume = r.read_u8()? & 0x0F;
        self.audio_last_output = r.read_u8()?;

        self.prg_flash.load_state(r, self.prg_rom_len)?;
        self.chr_flash.load_state(r, self.chr_rom_len)?;

        for b in &mut self.high_banks {
            *b = r.read_u16()?;
        }
        for b in &mut self.low_banks {
            *b = r.read_u16()?;
        }
        for b in &mut self.chr_banks {
            *b = r.read_u16()?;
        }
        self.fpga_ram_bank = r.read_u8()? & 0x01;
        self.high_mode = r.read_u8()? & 0x07;
        self.low_mode = r.read_u8()? & 0x01;
        self.chr_mode = r.read_u8()? & 0x07;
        self.chr_source = r.read_u8()? & 0x03;
        self.window_enabled = r.read_bool()?;
        self.sprite_ext_mode = r.read_bool()?;
        self.bg_ext_mode_offset = r.read_u8()? & 0x1F;
        r.read_into(&mut self.nt_banks)?;
        for ctrl in &mut self.nt_control {
            ctrl.load_state(r)?;
        }
        self.fill_mode_tile_index = r.read_u8()?;
        self.fill_mode_attr_index = r.read_u8()? & 0x03;
        self.window_control.load_state(r)?;
        self.window_bank = r.read_u8()? & 0x03;
        self.window_x1 = r.read_u8()? & 0x1F;
        self.window_x2 = r.read_u8()? & 0x1F;
        self.window_y1 = r.read_u8()?;
        self.window_y2 = r.read_u8()?;
        self.window_scroll_x = r.read_u8()? & 0x1F;
        self.window_scroll_y = r.read_u8()?.min(239);
        self.in_window = r.read_bool()?;

        self.sl_irq_enabled = r.read_bool()?;
        self.sl_irq_pending = r.read_bool()?;
        self.sl_irq_scanline = r.read_u8()?;
        self.sl_irq_offset = r.read_u8()?.clamp(1, 170);

        self.last_ppu_read_addr = r.read_u16()?;
        self.scanline_counter = r.read_i16()?;
        self.ppu_idle_counter = r.read_u8()?;
        self.nt_read_counter = r.read_u8()?;
        self.ppu_read_counter = r.read_u8()?;
        self.in_frame = r.read_bool()?;
        self.in_hblank = r.read_bool()?;
        self.jitter_counter = r.read_u8()?;
        self.parity_counter = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;

        self.cpu_irq_counter = r.read_u16()?;
        self.cpu_irq_reload_value = r.read_u16()?;
        self.cpu_irq_enabled = r.read_bool()?;
        self.cpu_irq_pending = r.read_bool()?;
        self.cpu_irq_enable_after_ack = r.read_bool()?;
        self.cpu_irq_ack_on_4011 = r.read_bool()?;

        self.fpga_ram_addr = r.read_u16()? & 0x1FFF;
        self.fpga_ram_inc = r.read_u8()?;
        self.nmi_vector_enabled = r.read_bool()?;
        self.irq_vector_enabled = r.read_bool()?;
        self.nmi_vector_addr = r.read_u16()?;
        self.irq_vector_addr = r.read_u16()?;

        self.override_tile_fetch = r.read_bool()?;
        self.ext_data = r.read_u8()?;
        self.nt_fetch_counter = r.read_u8()?;
        r.read_into(&mut self.sprite_ext_data)?;
        r.read_into(&mut self.oam_pos_y)?;
        r.read_into(&mut self.oam_mappings)?;
        self.sprite_ext_bank = r.read_u8()? & 0x07;
        self.large_sprites = r.read_bool()?;
        self.oam_addr = r.read_u8()?;
        self.oam_sprite_limit = r.read_u8()? & 0x3F;
        self.oam_ext_update_page = r.read_u8()? & 0x07;
        self.oam_slow_update_page = r.read_u8()? & 0x07;
        r.read_into(self.oam_code.as_mut_slice())?;
        self.oam_code_locked = r.read_bool()?;

        self.esp_enabled = r.read_bool()?;
        self.wifi_irq_enabled = r.read_bool()?;
        self.wifi_irq_pending = r.read_bool()?;
        self.data_sent = r.read_bool()?;
        self.data_received = r.read_bool()?;
        self.data_ready = r.read_bool()?;
        self.send_src_addr = r.read_u8()? & 0x07;
        self.recv_dst_addr = r.read_u8()? & 0x07;
        Ok(())
    }
}
