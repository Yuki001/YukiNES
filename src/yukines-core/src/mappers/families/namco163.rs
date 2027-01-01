//! Namco 163 (mappers 19 and 532) and Namco 175/340 (iNES mapper 210).
//!
//! The sound registers live in the 128-byte internal RAM; wavetable synthesis
//! itself lives in [`crate::audio::n163::N163Audio`], which shares that RAM.

use crate::audio::calibration::{
    N163_DEFAULT_STEP, N163_SUBMAPPER3_STEP, N163_SUBMAPPER4_STEP, N163_SUBMAPPER5_STEP,
};
use crate::audio::channel::AudioChannel;
use crate::audio::n163::N163Audio;
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chip {
    N163,
    N175,
    N340,
}

/// Namco 163 / 175 / 340.
pub struct MapperNamco163 {
    chip: Chip,
    header_mirroring: Mirroring,
    // 15-bit CPU-cycle IRQ counter
    irq_count: u16,
    irq_enabled: bool,
    irq_asserted: bool,
    ram_control: u8, // N163 $F800 IRAM address/WRAM protection, N175 $C000 WRAM enable
    chr_ram_disable: u8, // N163 $E800 bits 6-7
    mirror_select: u8, // N340 $E000 bits 6-7, 0xff until written
    prg: [u8; 3],
    chr: [u8; 8],
    nta_page: [u8; 4],
    nta_ram: Vec<u8>,
    submapper: u8,
    battery: bool,
    audio: N163Audio,
}

impl MapperNamco163 {
    /// Creates the N163 board or CHINA_ER_SAN2.
    pub fn new(cart: &mut CartData) -> MapperNamco163 {
        let mut board = Self::with_mode(cart, Chip::N163);
        // The initial 32 KiB window ends at the fixed page $3F. Some
        // programs call into $C000 before they ever write to $F000.
        board.prg = [0x3c, 0x3d, 0x3e];
        if cart.mapper_number == 532 {
            board.chr = [0, 1, 2, 3, 4, 5, 6, 7];
            board.nta_page = [0xe0, 0xe1, 0xe0, 0xe1];
            // With a dedicated CHR RAM chip the high pages address that chip
            // instead of the two internal nametables.
            if !cart.chr_is_ram && cart.chr_ram_size > 0 {
                board
                    .nta_ram
                    .resize(cart.chr_ram_size.clamp(1024, 32768), 0);
            }
            board.chr_ram_disable = 0;
            board.ram_control = 0xff;
        }
        board
    }

    /// Namco 175/340 (mapper 210): a simplified mapper 19 without the nametable
    /// registers, without `$4800/$5000/$5800` reads and without IRQ.
    pub fn create210(cart: &mut CartData) -> MapperNamco163 {
        // Only the 175 can have external RAM. Older headers for Dream Master
        // misidentify its 340 as a 175 despite its use of programmable mirroring.
        let has_wram = if cart.nes2 {
            cart.prg_ram_size + cart.prg_ram_save_size != 0
        } else {
            cart.battery
        };
        let chip = match cart.submapper {
            1 if cart.quirk != RomQuirk::Namco340 => Chip::N175,
            0 if has_wram => Chip::N175,
            _ => Chip::N340,
        };
        Self::with_mode(cart, chip)
    }

    fn with_mode(cart: &mut CartData, chip: Chip) -> MapperNamco163 {
        // four-screen carts expose 4 CIRAM pages, otherwise 2
        let nt_len = if cart.mirroring == Mirroring::FourScreen {
            4096
        } else {
            2048
        };
        MapperNamco163 {
            chip,
            header_mirroring: cart.mirroring,
            irq_count: 0,
            irq_enabled: false,
            irq_asserted: false,
            ram_control: 0,
            chr_ram_disable: 0xFF,
            mirror_select: if chip == Chip::N163 { 0 } else { 0xFF },
            prg: [0; 3],
            chr: [0; 8],
            nta_page: [0xFF; 4],
            nta_ram: vec![0u8; nt_len],
            submapper: cart.submapper,
            battery: chip == Chip::N163 && cart.battery,
            audio: N163Audio::new(vec![0u8; 128]),
        }
    }

    fn nta_page_mask(&self) -> u8 {
        (self.nta_ram.len() / 1024 - 1) as u8
    }

    fn board_audio_step(&self) -> f32 {
        match self.submapper {
            3 => N163_SUBMAPPER3_STEP,
            4 => N163_SUBMAPPER4_STEP,
            5 => N163_SUBMAPPER5_STEP,
            _ => N163_DEFAULT_STEP,
        }
    }

    fn prg_banks8(&self, cart: &CartData) -> i32 {
        i32::max(1, cart.prg.len() as i32 / 8192)
    }

    fn prg_read(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.prg[0])
        } else if addr < 0xC000 {
            i32::from(self.prg[1])
        } else if addr < 0xE000 {
            i32::from(self.prg[2])
        } else {
            0x3F
        };
        let banks = self.prg_banks8(cart);
        let index = (bank % banks * 8192) as usize | usize::from(addr & 0x1FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    }

    fn wram_index(&self, cart: &CartData, addr: u16) -> Option<usize> {
        let offset = usize::from(addr & 0x1FFF);
        match self.chip {
            Chip::N163 => Some(offset),
            Chip::N175 if !cart.nes2 => Some(offset),
            // Smaller chips mirror throughout $6000-$7FFF. The backing buffer
            // is always at least 8 KiB, even when no RAM is fitted.
            Chip::N175 => offset.checked_rem(cart.prg_ram_size + cart.prg_ram_save_size),
            Chip::N340 => None,
        }
    }

    /// The N163 protects each 2 KiB window separately. The N175 has one
    /// write enable for its entire chip. Neither control gates reads.
    fn wram_page_writable(&self, addr: u16) -> bool {
        match self.chip {
            Chip::N163 => {
                let bit = 1u8 << ((addr >> 11) & 3);
                (self.ram_control & (0xF0 | bit)) == 0x40
            }
            Chip::N175 => self.ram_control & 1 != 0,
            Chip::N340 => false,
        }
    }

    /// N163 banks at or above `0xE0` can address nametable RAM as CHR RAM.
    fn chr_overlay_index(&self, addr: u16) -> Option<usize> {
        if self.chip != Chip::N163 {
            return None;
        }
        let index = usize::from((addr & 0x1FFF) >> 10);
        let bank = self.chr[index];
        if ((self.chr_ram_disable >> ((index >> 2) + 6)) & 1) != 0 || bank < 0xE0 {
            return None;
        }
        Some(usize::from(bank & self.nta_page_mask()) << 10 | usize::from(addr & 0x3FF))
    }

    /// `$E000` write, also feeding the audio sound-disable bit.
    fn write_e000(&mut self, cart: &mut CartData, value: u8) {
        self.prg[0] = value & 0x3F;
        if self.chip == Chip::N163 {
            self.mirror_select = value & 0xC0;
            self.audio.set_sound_disabled((value & 0x40) != 0);
        } else if self.chip == Chip::N340 {
            self.mirror_select = value >> 6;
            self.update_mirroring(cart);
        }
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let a = addr & 0xF800;
        if (0x8000..=0xB800).contains(&a) {
            self.chr[usize::from((a - 0x8000) >> 11)] = value;
            return;
        }
        match a {
            0x4800 if self.chip == Chip::N163 => {
                self.audio.iram[usize::from(self.ram_control & 0x7F)] = value;
                if (self.ram_control & 0x80) != 0 {
                    self.ram_control = 0x80 | (self.ram_control.wrapping_add(1) & 0x7F);
                }
            }
            0x5000 if self.chip == Chip::N163 => {
                self.irq_count = (self.irq_count & 0xFF00) | u16::from(value);
                self.irq_asserted = false;
            }
            0x5800 if self.chip == Chip::N163 => {
                self.irq_count = (self.irq_count & 0x00FF) | (u16::from(value & 0x7F) << 8);
                self.irq_enabled = (value & 0x80) != 0;
                self.irq_asserted = false;
            }
            0xC000 if self.chip == Chip::N175 => self.ram_control = value & 1,
            0xE000 => self.write_e000(cart, value),
            0xE800 => {
                self.chr_ram_disable = value & 0xC0;
                self.prg[1] = value & 0x3F;
            }
            0xF000 => self.prg[2] = value & 0x3F,
            0xF800 if self.chip == Chip::N163 => self.ram_control = value,
            _ => {}
        }
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = match self.mirror_select {
            0 => Mirroring::SingleLow,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleHigh,
            3 => Mirroring::Horizontal,
            _ => self.header_mirroring,
        };
    }
}

impl Mapper for MapperNamco163 {
    fn observes_ppu_bus(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        let mut fresh = if self.chip == Chip::N163 {
            Self::new(cart)
        } else {
            cart.mirroring = self.header_mirroring;
            Self::create210(cart)
        };
        if self.battery {
            std::mem::swap(&mut fresh.audio.iram, &mut self.audio.iram);
        }
        *self = fresh;
    }

    fn wants_cpu_tick(&self) -> bool {
        self.chip == Chip::N163
    }

    fn irq_line(&self) -> bool {
        self.chip == Chip::N163 && self.irq_asserted
    }

    fn handles_nametables(&self) -> bool {
        self.chip == Chip::N163
    }

    fn wants_audio_clock(&self) -> bool {
        self.chip == Chip::N163
    }

    fn audio_clock(&mut self, _machine: crate::machine::Machine) {
        self.audio.clock();
    }

    fn expansion_audio_level(&self, cart: &CartData) -> f32 {
        self.audio.mix_output(cart.multiplex_n163) * self.board_audio_step()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Namco163
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    // the bus routes $4020-$5FFF expansion reads here
    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.prg_read(cart, addr)
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.chip != Chip::N163 {
            return 0xFF;
        }
        match addr & 0xF800 {
            0x4800 => self.audio.iram[usize::from(self.ram_control & 0x7F)],
            0x5000 => self.irq_count as u8,
            0x5800 => (self.irq_count >> 8) as u8 | (u8::from(self.irq_enabled) << 7),
            _ => 0xFF,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let result = self.peek_cpu_exp(cart, addr, ctx);
        if self.chip == Chip::N163 && addr & 0xF800 == 0x4800 && self.ram_control & 0x80 != 0 {
            self.ram_control = 0x80 | (self.ram_control.wrapping_add(1) & 0x7F);
        }
        result
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram_index(cart, addr)
            .map_or(0xFF, |index| cart.wram[index])
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if self.wram_page_writable(addr) || (cart.quirk == RomQuirk::N163MenuRam && addr < 0x6800) {
            if let Some(index) = self.wram_index(cart, addr) {
                cart.wram[index] = value;
            }
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // hardware routes $4020-$5FFF writes through Mapper19_write
        self.write_reg(cart, addr, value);
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // mapper 19 also has the nametable registers at $C000-$DFFF
        if self.chip == Chip::N163 && (0xC000..0xE000).contains(&addr) {
            self.nta_page[usize::from((addr - 0xC000) >> 11)] = value;
            return;
        }
        self.write_reg(cart, addr, value);
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        // Saturation leaves the enable bit set. Rewriting the low byte
        // acknowledges the IRQ and can restart the counter on its own.
        if !self.irq_enabled || self.irq_count >= 0x7FFF {
            return;
        }
        self.irq_count += 1;
        if self.irq_count == 0x7FFF {
            self.irq_asserted = true;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        if let Some(index) = self.chr_overlay_index(addr) {
            return self.nta_ram[index];
        }
        if cart.chr.is_empty() {
            return 0xFF;
        }
        let bank = i32::from(self.chr[usize::from(addr >> 10)]);
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        cart.chr
            .get((bank % banks * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let addr = addr & 0x1FFF;
        if let Some(index) = self.chr_overlay_index(addr) {
            self.nta_ram[index] = value;
            return;
        }
        if !cart.chr_is_ram || cart.chr.is_empty() {
            return;
        }
        let bank = i32::from(self.chr[usize::from(addr >> 10)]);
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let index = (bank % banks * 1024) as usize | usize::from(addr & 0x3FF);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn read_nt(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let v = self.nta_page[page];
        if v >= 0xE0 {
            let index = ((v & self.nta_page_mask()) as usize) << 10 | usize::from(addr & 0x3FF);
            return self.nta_ram[index];
        }
        // nametable mapped into CHR ROM
        if cart.chr.is_empty() {
            return 0xFF;
        }
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(v) & (banks - 1);
        cart.chr
            .get((bank * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_nt(&self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let page = usize::from((addr >> 10) & 3);
        let v = self.nta_page[page];
        if v >= 0xE0 {
            let index = ((v & self.nta_page_mask()) as usize) << 10 | usize::from(addr & 0x3FF);
            return self.nta_ram[index];
        }
        if cart.chr.is_empty() {
            return 0xFF;
        }
        let banks = i32::max(1, cart.chr.len() as i32 / 1024);
        let bank = i32::from(v) & (banks - 1);
        cart.chr
            .get((bank * 1024) as usize | usize::from(addr & 0x3FF))
            .copied()
            .unwrap_or(0)
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let page = usize::from((addr >> 10) & 3);
        let v = self.nta_page[page];
        if v >= 0xE0 {
            let index = ((v & self.nta_page_mask()) as usize) << 10 | usize::from(addr & 0x3FF);
            self.nta_ram[index] = value;
        }
        // CHR ROM nametables are read-only
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
        w.write_bytes(&self.nta_page);
        w.write_bytes(&self.nta_ram);
        w.write_bytes(&self.audio.iram);
        w.write_u16(self.irq_count);
        w.write_bool(self.irq_enabled);
        w.write_bool(self.irq_asserted);
        w.write_u8(self.ram_control);
        w.write_u8(self.chr_ram_disable);
        w.write_u8(self.mirror_select);
        self.audio.save_state(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        r.read_into(&mut self.chr)?;
        r.read_into(&mut self.nta_page)?;
        r.read_into(&mut self.nta_ram)?;
        r.read_into(&mut self.audio.iram)?;
        self.irq_count = r.read_u16()?;
        self.irq_enabled = r.read_bool()?;
        self.irq_asserted = r.read_bool()?;
        // Older N163 states cleared the enable bit when raising the IRQ.
        self.irq_enabled |= self.irq_asserted;
        self.ram_control = r.read_u8()?;
        self.chr_ram_disable = r.read_u8()?;
        self.mirror_select = r.read_u8()?;
        self.audio.load_state(r)?;
        if self.chip == Chip::N340 {
            self.update_mirroring(cart);
        }
        Ok(())
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        // the 128-byte internal RAM is battery-backed
        if self.battery {
            vec![self.audio.iram.clone()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if self.chip != Chip::N163 {
            return;
        }
        if let Some(block) = blocks.first() {
            let n = block.len().min(128);
            self.audio.iram[..n].copy_from_slice(&block[..n]);
        }
    }
}
