//! Native OneBus banking is implemented in the `vt` submodule.
//!
//! OneBus/VTxx `SoC` boards — iNES 256, 270, 408 and 436 (NES 2.0 batch W7).
//!
//! OneBus is a whole-console `SoC`: the 6502 core, the PPU and the cartridges
//! share a single register file, so the board decodes four different address ranges:
//!
//! * `$2010-$201F` — sixteen PPU-side registers (`ppu201x`); the PPU's own
//!   `$2000-$2007` decode is untouched.
//! * `$4100-$413F` and `$4242` — the CPU-side register file (`cpu410x`) that
//!   drives PRG/CHR banking, mirroring, the scanline IRQ, MMC3 emulation, the
//!   opcode-encryption configuration and (on `408`) the MMC1 shifter.
//! * `$4000-$403F` — the APU/IO wrapper (`apu40xx`), which adds the OneBus PCM
//!   channel and its `$4014`-triggered PPU DMA engine.
//! * `$8000-$FFFF` — writes only, for the MMC3-style command port the boards
//!   emulate.
//!
//! Key hardware details:
//!
//! * Without a separate CHR-ROM the CHR space is **backed by PRG-ROM**, so 1 KiB
//!   CHR banks index straight into the PRG image and CHR writes are dropped. With
//!   a real CHR-ROM that image is kept instead. `270`/`408` can additionally
//!   switch the whole 8 KiB CHR window onto a private CHR-RAM chip (`$4242` bit 0,
//!   `$4100` bit 3); `436` allocates the chip but never selects it.
//! * Opcode encryption (`submappers 10-14` of `256`) rewrites **opcode fetches
//!   only**. Operand bytes and plain data reads always see the raw ROM byte, so
//!   the transform is applied by [`crate::mappers::Mapper::decrypt_opcode`],
//!   which the CPU calls after the opcode fetch and never for operands.
//! * The APU wrapper observes `$4000-$403F` around the stock APU handlers:
//!   `$4012`/`$4013`/`$4015` program the PCM channel, `$4014` starts an 8-256
//!   byte transfer into `$2004`/`$2007`, and `$4015`/`$4017` reads are patched
//!   with the PCM IRQ flag and the `Super Joy III` DIP bit.
//! * One scanline counter serves both the native (`$4101-$4104`) and the
//!   emulated MMC3 (`$C000`/`$C001`/`$E000`/`$E001`) IRQ sources; it is clocked
//!   once per rendered scanline.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::vt::VtRegFile;

mod adpcm;
mod gpio;
mod mapper296;
mod mapper496;
mod vt;

use crate::audio::AudioChannel;
use mapper296::{Mapper296, Mode as Mode296};

/// Which OneBus `SoC` variant the board emulates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OneBusKind {
    /// `UNLOneBus_Init` + `Sync256` (mapper 256).
    M256,
    /// `Mapper270_Init` + `Sync270`.
    M270,
    /// VT32 multicart with MMC3, MMC1A, UNROM, and CNROM modes.
    M296,
    /// Win, Lose & Draw, with shared writable PRG/CHR.
    M407,
    /// `Mapper408_Init` + `Sync408` (MMC3/UNROM/MMC1 write paths).
    M408,
    /// Taikee TK-8007 MCU and speech chip.
    M419,
    /// Lexibook Compact Cyber Arcade.
    M423,
    /// Lexibook Retro TV Game Console.
    M424,
    /// Cube Tech VT369 with an outer PRG/CHR bank.
    M425,
    /// VT369 with a GPIO serial ROM.
    M426,
    /// VT369 with a GPIO inverter and optional 24C04.
    M427,
    /// `Mapper436_Init` + `Sync436`.
    M436,
    /// VT369 with a parallel controller and EEPROM.
    M496,
}

/// Where the 1 KiB CHR pages point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChrSrc {
    /// PRG-ROM doubles as the CHR chip (no separate CHR-ROM in the image).
    Prg,
    /// A real CHR-ROM image.
    Rom,
    /// The board's private 8 KiB CHR-RAM chip.
    Ram,
}

/// `cpu410x[0x7]`/`[0x8]`/`[0x9]` pin permutation (`cpuMangles`).
const CPU_MANGLES: [[u8; 4]; 16] = [
    [0, 1, 2, 3], // 0: normal
    [0, 1, 2, 3], // 1: Waixing VT03
    [1, 0, 2, 3], // 2: Trump Grand
    [0, 1, 2, 3], // 3: Zechess
    [0, 1, 2, 3], // 4: Qishenglong
    [0, 1, 2, 3], // 5: Waixing VT02
    [0, 1, 2, 3], // 6: unused
    [0, 1, 2, 3], // 7: unused
    [0, 1, 2, 3], // 8: unused
    [0, 1, 2, 3], // 9: unused
    [0, 1, 2, 3], // 10: opcode encryption
    [0, 1, 2, 3], // 11: opcode encryption
    [0, 1, 2, 3], // 12: Cheertone
    [0, 1, 2, 3], // 13: Cube Tech
    [0, 1, 2, 3], // 14: Karaoto
    [0, 1, 2, 3], // 15: Jungletac
];

/// `ppu201x[0x2]..[0x7]` pin permutation (`ppuMangles`).
const PPU_MANGLES: [[u8; 6]; 16] = [
    [0, 1, 2, 3, 4, 5], // 0: normal
    [1, 0, 5, 4, 3, 2], // 1: Waixing VT03
    [0, 1, 2, 3, 4, 5], // 2: Trump Grand
    [5, 4, 3, 2, 0, 1], // 3: Zechess
    [2, 5, 0, 4, 3, 1], // 4: Qishenglong
    [1, 0, 5, 4, 3, 2], // 5: Waixing VT02
    [0, 1, 2, 3, 4, 5], // 6: unused
    [0, 1, 2, 3, 4, 5], // 7: unused
    [0, 1, 2, 3, 4, 5], // 8: unused
    [0, 1, 2, 3, 4, 5], // 9: unused
    [0, 1, 2, 3, 4, 5], // 10: opcode encryption
    [0, 1, 2, 3, 4, 5], // 11: opcode encryption
    [0, 1, 2, 3, 4, 5], // 12: Cheertone
    [0, 1, 2, 3, 4, 5], // 13: Cube Tech
    [0, 1, 2, 3, 4, 5], // 14: Karaoto
    [0, 1, 2, 3, 4, 5], // 15: Jungletac
];

/// `$8000` write data permutation (`mmc3Mangles`).
const MMC3_MANGLES: [[u8; 8]; 16] = [
    [0, 1, 2, 3, 4, 5, 6, 7], // 0: normal
    [5, 4, 3, 2, 1, 0, 6, 7], // 1: Waixing VT03
    [0, 1, 2, 3, 4, 5, 7, 6], // 2: Trump Grand
    [0, 1, 2, 3, 4, 5, 6, 7], // 3: Zechess
    [0, 1, 2, 3, 4, 5, 6, 7], // 4: Qishenglong
    [0, 1, 2, 3, 4, 5, 6, 7], // 5: Waixing VT02
    [0, 1, 2, 3, 4, 5, 6, 7], // 6: unused
    [0, 1, 2, 3, 4, 5, 6, 7], // 7: unused
    [0, 1, 2, 3, 4, 5, 6, 7], // 8: unused
    [0, 1, 2, 3, 4, 5, 6, 7], // 9: unused
    [0, 1, 2, 3, 4, 5, 6, 7], // 10: opcode encryption
    [0, 1, 2, 3, 4, 5, 6, 7], // 11: opcode encryption
    [0, 1, 2, 3, 4, 5, 6, 7], // 12: Cheertone
    [0, 1, 2, 3, 4, 5, 6, 7], // 13: Cube Tech
    [0, 1, 2, 3, 4, 5, 6, 7], // 14: Karaoto
    [0, 1, 2, 3, 4, 5, 6, 7], // 15: Jungletac
];

/// `CSync`'s CHR width table (`midx[ppu201x[0xA] & 7]`).
const MIDX: [u8; 8] = [0, 1, 2, 0, 3, 4, 5, 0];

/// Size of the board-private CHR-RAM chip (`CHRRAMSIZE`).
const CHR_RAM_LEN: usize = 8192;
const SHARED_LEN: usize = 0x20_0000;

/// OneBus `SoC` board state.
pub struct MapperOneBus {
    kind: OneBusKind,
    submapper: u8,
    native_vt: bool,
    native_wram: bool,
    shared: Vec<u8>,
    adpcm: Option<Box<adpcm::TaikeeAdpcm>>,
    mapper296: Option<Box<Mapper296>>,
    gpio: Option<Box<gpio::Gpio>>,
    native_window_bank: u32,
    native_chr_mask: u32,
    native_chr_outer: u32,
    outer_bank: u8,
    pa12_filter: u8,
    /// Identity tables for `270`/`408`/`436`, submapper tables for `256`.
    cpu_mangle: [u8; 4],
    ppu_mangle: [u8; 6],
    mmc3_mangle: [u8; 8],
    /// True when the image carries a separate CHR-ROM.
    separate_chr_rom: bool,
    prg_size: usize,
    chr_rom_len: usize,
    /// `$4100-$413F` register file.
    cpu410x: [u8; 64],
    /// `$2010-$201F` register file.
    ppu201x: [u8; 16],
    /// `$4000-$403F` APU register mirror.
    apu40xx: [u8; 64],
    /// `$4242` CHR-RAM selector (`270`).
    reg4242: u8,
    /// Host DIP byte (`set_dip_switch`), also incremented by reset.
    dipswitch: u8,

    // ---- scanline IRQ (`IRQLatch` = cpu410x[0x1]) ----
    irq_count: u8,
    irq_a: bool,
    irq_reload: bool,
    /// Latched `FCEU_IQEXT` line shared by the scanline and PCM sources.
    irq: bool,

    // ---- OneBus PCM channel ----
    pcm_enable: u8,
    pcm_irq: u8,
    pcm_addr: i16,
    pcm_size: i16,
    pcm_latch: i16,
    pcm_clock: i16,
    /// Sample the bus engine must push into `$4011`, drained by the bus.
    pcm_sample: Option<u8>,
    /// Pending OneBus DMA transfer, drained by the bus.
    dma_request: Option<(u16, u16, u8)>,

    // ---- derived mapping ----
    prg_bank: [u32; 4],
    chr_page: [u32; 8],
    chr_src: ChrSrc,
    chr_writable: bool,
    chr_ram: Vec<u8>,
    mirror_code: u8,

    // ---- opcode encryption (`SyncEncryption`) ----
    encrypt_type: u8,
    encrypt_cfg: u8,

    // ---- mapper 408 MMC1 shifter ----
    mmc1_shift: u8,
    mmc1_bits: u8,
    mmc1_reg: [u8; 4],

    // ---- mapper 408 misc security ROM ----
    has_security: bool,
    security_state: u16,
    security_bitpos: u16,
    security_command: u8,
    security_output: u8,
}

impl MapperOneBus {
    /// Creates the board for `kind` from the cartridge header.
    pub fn new(kind: OneBusKind, cart: &CartData) -> MapperOneBus {
        // `Mapper270_Init`/`Mapper408_Init`/`Mapper436_Init` override the pin
        // permutation tables with the identity mapping after `UNLOneBus_Init`.
        let mangle_index = if matches!(kind, OneBusKind::M256 | OneBusKind::M419) {
            usize::from(cart.submapper & 0x0F)
        } else {
            0
        };
        let chr_ram = if matches!(kind, OneBusKind::M256 | OneBusKind::M407 | OneBusKind::M419) {
            Vec::new()
        } else {
            vec![0u8; CHR_RAM_LEN]
        };
        MapperOneBus {
            kind,
            submapper: cart.submapper,
            native_vt: cart.console_kind.is_onebus_vt(),
            native_wram: cart.prg_ram_size + cart.prg_ram_save_size >= 8192,
            outer_bank: 0,
            pa12_filter: 0,
            shared: if kind == OneBusKind::M407 {
                vec![0; SHARED_LEN]
            } else {
                Vec::new()
            },
            adpcm: (kind == OneBusKind::M419).then(Box::default),
            mapper296: (kind == OneBusKind::M296).then(Box::default),
            gpio: (cart.console_kind == crate::rom::ConsoleKind::Vt369)
                .then(|| Box::new(gpio::Gpio::new(cart))),
            native_window_bank: 0,
            native_chr_mask: 0,
            native_chr_outer: 0,
            cpu_mangle: CPU_MANGLES[if kind == OneBusKind::M419 {
                0
            } else {
                mangle_index
            }],
            ppu_mangle: PPU_MANGLES[mangle_index],
            mmc3_mangle: MMC3_MANGLES[mangle_index],
            separate_chr_rom: kind != OneBusKind::M407 && cart.chr_rom_size > 0,
            prg_size: if kind == OneBusKind::M407 {
                SHARED_LEN
            } else {
                cart.prg.len().max(1)
            },
            chr_rom_len: cart.chr.len().max(1),
            cpu410x: [0; 64],
            ppu201x: [0; 16],
            apu40xx: [0; 64],
            reg4242: 0,
            dipswitch: match kind {
                OneBusKind::M296 if cart.dip_switch != 0 => cart.dip_switch,
                OneBusKind::M296 => 3,
                _ => 0,
            },
            irq_count: 0,
            irq_a: false,
            irq_reload: false,
            irq: false,
            pcm_enable: 0,
            pcm_irq: 0,
            pcm_addr: 0,
            pcm_size: 0,
            pcm_latch: 0,
            pcm_clock: 0xE1,
            pcm_sample: None,
            dma_request: None,
            prg_bank: [0; 4],
            chr_page: [0; 8],
            chr_src: ChrSrc::Prg,
            chr_writable: false,
            chr_ram,
            mirror_code: 1,
            encrypt_type: 0,
            encrypt_cfg: 0,
            mmc1_shift: 0,
            mmc1_bits: 0,
            mmc1_reg: [0; 4],
            has_security: kind == OneBusKind::M408 && cart.misc_rom.len() >= 256,
            security_state: 0,
            security_bitpos: 0,
            security_command: 0,
            security_output: 0,
        }
    }

    // -----------------------------------------------------------------
    // Bank arithmetic (`cart.c` size masks + `onebus.c` Sync helpers)
    // -----------------------------------------------------------------

    /// `PRGmask8` for the padded PRG chip.
    fn prg_mask8(&self) -> u32 {
        (self.prg_size >> 13).max(1) as u32 - 1
    }

    /// `CHRmask1` for the selected CHR chip (PRG-ROM acts as the CHR chip).
    fn chr_mask1(&self) -> u32 {
        match self.chr_src {
            ChrSrc::Prg => (self.prg_size >> 10).max(1) as u32 - 1,
            ChrSrc::Rom => (self.chr_rom_len >> 10).max(1) as u32 - 1,
            ChrSrc::Ram => (CHR_RAM_LEN >> 10) as u32 - 1,
        }
    }

    /// `bankmode` mask from `cpu410x[0xB] & 7`.
    fn bank_mask(&self) -> u8 {
        match self.cpu410x[0x0B] & 7 {
            7 => 0xFF,
            mode => 0x3F >> mode,
        }
    }

    /// `mmc3cmd` is the shared `$4105`/`$8000` command register.
    fn mmc3cmd(&self) -> u8 {
        self.cpu410x[0x5]
    }

    /// Applies one `setprg8` result to the CPU slot the address selects.
    fn store_prg8(&mut self, at: u16, bank: u32) {
        let slot = usize::from(at >> 13) & 3;
        self.prg_bank[slot] = bank & self.prg_mask8();
    }

    /// `setprg16` expressed as two 8 KiB slots.
    fn store_prg16(&mut self, at: u16, bank: u32) {
        // 16 KiB bank mask (`PRGmask16`): half the 8 KiB bank count, minus one.
        let bank = bank & (self.prg_mask8().div_ceil(2) - 1);
        let first = (bank * 2) & self.prg_mask8();
        let second = (first + 1) & self.prg_mask8();
        self.store_prg8(at, first);
        self.store_prg8(at.wrapping_add(0x2000), second);
    }

    /// `setprg32` expressed as four 8 KiB slots.
    fn store_prg32(&mut self, at: u16, bank: u32) {
        // 32 KiB bank mask (`PRGmask32`): a quarter of the 8 KiB bank count.
        let bank = bank & (self.prg_mask8().div_ceil(4) - 1);
        let first = (bank * 4) & self.prg_mask8();
        for index in 0..4u16 {
            self.store_prg8(
                at.wrapping_add(index * 0x2000),
                (first + u32::from(index)) & self.prg_mask8(),
            );
        }
    }

    /// `PSync(AND, OR)`: four 8 KiB PRG slots with the MMC3 swap bit.
    fn psync(&mut self, and: u32, or: u32) {
        let mask = self.bank_mask();
        let block: u32 =
            (u32::from(self.cpu410x[0x0] & 0xF0) << 4) + u32::from(self.cpu410x[0xA] & !mask);
        let pswap = u32::from(self.mmc3cmd() & 0x40) << 8;
        let bank0 = u32::from(self.cpu410x[0x7] & mask);
        let bank1 = u32::from(self.cpu410x[0x8] & mask);
        let bank2_raw: u8 = if self.cpu410x[0x0B] & 0x40 != 0 {
            self.cpu410x[0x9]
        } else {
            0xFE
        };
        let bank2 = u32::from(bank2_raw & mask);
        let bank3 = u32::from(mask);
        let low = ((block | bank0) & and) | or;
        let mid = ((block | bank1) & and) | or;
        let high = ((block | bank2) & and) | or;
        let last = ((block | bank3) & and) | or;
        if pswap != 0 {
            self.store_prg8(0x8000, high);
            self.store_prg8(0xC000, low);
        } else {
            self.store_prg8(0x8000, low);
            self.store_prg8(0xC000, high);
        }
        self.store_prg8(0xA000, mid);
        self.store_prg8(0xE000, last);
    }

    /// `PSyncMMC1(AND, OR)`: the 16 KiB MMC1 write path of mapper 408.
    fn psync_mmc1(&mut self, and: u32, or: u32) {
        let mask = self.bank_mask();
        let block: u32 =
            (u32::from(self.cpu410x[0x0]) << 4 & 0xF00) | u32::from(self.cpu410x[0xA] & !mask);
        let mask = mask >> 1;
        let block = block >> 1;
        let and = and >> 1;
        let or = or >> 1;
        if self.mmc1_reg[0] & 0x08 != 0 {
            if self.mmc1_reg[0] & 0x04 != 0 {
                self.store_prg16(
                    0x8000,
                    ((block | u32::from(self.mmc1_reg[3] & mask)) & and) | or,
                );
                self.store_prg16(0xC000, ((block | u32::from(mask)) & and) | or);
            } else {
                self.store_prg16(0x8000, (block & and) | or);
                self.store_prg16(
                    0xC000,
                    ((block | u32::from(self.mmc1_reg[3] & mask)) & and) | or,
                );
            }
        } else {
            let bank = (((block | u32::from(self.mmc1_reg[3] & mask)) & and) | or) >> 1;
            self.store_prg32(0x8000, bank);
        }
    }

    /// `CSync(AND, OR)`: eight 1 KiB CHR pages with the MMC3 swap bit.
    fn csync(&mut self, and: u32, or: u32) {
        self.chr_src = if self.separate_chr_rom {
            ChrSrc::Rom
        } else {
            ChrSrc::Prg
        };
        self.chr_writable = false;
        let mask: u8 = 0xFF >> MIDX[usize::from(self.ppu201x[0xA] & 7)];
        let block: u32 = (u32::from(self.cpu410x[0x0] & 0x0F) << 11)
            + (u32::from(self.ppu201x[0x8] & 0x70) << 4)
            + u32::from(self.ppu201x[0xA] & !mask);
        let cswap = u32::from(self.mmc3cmd() & 0x80) << 5;
        let banks = [
            self.ppu201x[0x6] & !1,
            self.ppu201x[0x6] | 1,
            self.ppu201x[0x7] & !1,
            self.ppu201x[0x7] | 1,
            self.ppu201x[0x2],
            self.ppu201x[0x3],
            self.ppu201x[0x4],
            self.ppu201x[0x5],
        ];
        let chr_mask = self.chr_mask1();
        for (index, bank) in banks.iter().enumerate() {
            let value = (((block | u32::from(bank & mask)) & and) | or) & chr_mask;
            let slot = (((index as u32) << 10) ^ cswap) >> 10;
            self.chr_page[(slot & 7) as usize] = value;
        }
        self.set_mirror((self.cpu410x[0x6] ^ 1) & 1);
    }

    /// `setchr8r(0x10, 0)`: the whole CHR window onto the board CHR-RAM chip.
    fn select_chr_ram(&mut self) {
        self.chr_src = ChrSrc::Ram;
        self.chr_writable = true;
        for (index, page) in self.chr_page.iter_mut().enumerate() {
            *page = index as u32;
        }
        self.set_mirror((self.cpu410x[0x6] ^ 1) & 1);
    }

    /// Sets two-screen / single-screen mirroring mode `t`.
    fn set_mirror(&mut self, code: u8) {
        self.mirror_code = code & 1;
    }

    /// `SyncEncryption`: recomputes the active opcode transform.
    fn sync_encryption(&mut self) {
        let config = self.cpu410x[0x1C];
        self.encrypt_type = 0;
        self.encrypt_cfg = 0;
        match self.submapper {
            10 if config & 0x02 != 0 => self.encrypt_type = 10,
            11 => {
                self.encrypt_type = 11;
                self.encrypt_cfg = config;
            }
            12 if config & 0x40 != 0 => self.encrypt_type = 12,
            14 if config & 0x40 != 0 => self.encrypt_type = 14,
            _ => {}
        }
    }

    fn uses_408_gpio_pair(&self) -> bool {
        self.kind == OneBusKind::M408 && !self.has_security && matches!(self.submapper, 12 | 14)
    }

    /// GPIO D3 and D2 drive ROM A24 and A25 for both PRG and CHR.
    fn outer_408_gpio_pair(gpio: u8) -> u32 {
        u32::from(gpio & 8 != 0) | (u32::from(gpio & 4 != 0) << 1)
    }

    /// Per-board `Sync()`.
    fn sync(&mut self, cart: &mut CartData) {
        match self.kind {
            OneBusKind::M256
            | OneBusKind::M296
            | OneBusKind::M407
            | OneBusKind::M419
            | OneBusKind::M423
            | OneBusKind::M424
            | OneBusKind::M425
            | OneBusKind::M426
            | OneBusKind::M427 => {
                self.psync(0x0FFF, u32::from(self.outer_bank) << 12);
                self.csync(0x7FFF, u32::from(self.outer_bank) << 15);
            }
            OneBusKind::M496 => {
                self.psync(0x07ff, u32::from(self.outer_bank) << 11);
                self.csync(0x3fff, u32::from(self.outer_bank) << 14);
            }
            OneBusKind::M270 => {
                let or = match self.submapper {
                    1 => u32::from(self.cpu410x[0x2C] & 0x02 != 0) << 11,
                    2 => {
                        (u32::from(self.cpu410x[0x2C] & 0x02 != 0) << 11)
                            | (u32::from(self.cpu410x[0x2C] & 0x01 != 0) << 12)
                    }
                    3 => u32::from(self.cpu410x[0x2C] & 0x04 != 0) << 11,
                    _ => {
                        (u32::from(self.cpu410x[0x2C] & 0x06 != 0) << 11)
                            | (u32::from(self.cpu410x[0x2C] & 0x01 != 0) << 12)
                    }
                };
                self.psync(0x07FF, or);
                if self.reg4242 & 1 != 0 {
                    self.select_chr_ram();
                } else {
                    self.csync(0x3FFF, or << 3);
                }
            }
            OneBusKind::M408 => {
                let bank_select = if self.has_security {
                    u32::from(self.cpu410x[0x0F] >> 5)
                } else if self.uses_408_gpio_pair() {
                    Self::outer_408_gpio_pair(self.cpu410x[0x39])
                } else {
                    u32::from(self.cpu410x[0x39] & 0x02 != 0)
                };
                if self.cpu410x[0x0B] & 0x20 != 0 && self.cpu410x[0x0B] & 0x10 == 0 {
                    self.psync_mmc1(0x07FF, bank_select << 11);
                } else {
                    self.psync(0x07FF, bank_select << 11);
                }
                if self.cpu410x[0x00] & 0x08 != 0 {
                    self.select_chr_ram();
                } else {
                    self.csync(0x3FFF, bank_select << 14);
                }
            }
            OneBusKind::M436 => match self.submapper {
                1 => {
                    let or = if self.cpu410x[0x1C] & 0x01 != 0 && self.cpu410x[0x1C] & 0x04 == 0 {
                        0x0800
                    } else {
                        0
                    };
                    self.psync(0xF7FF, or);
                    self.csync(0xBFFF, or << 3);
                }
                _ => {
                    let prg_or = (u32::from(self.cpu410x[0x0F] & 0x20 != 0) << 10)
                        | (u32::from(self.cpu410x[0x00] & 0x40 != 0) << 11);
                    let chr_or = (u32::from(self.cpu410x[0x0F] & 0x20 != 0) << 13)
                        | (u32::from(self.cpu410x[0x00] & 0x04 != 0) << 14);
                    self.psync(0xF3FF, prg_or);
                    self.csync(0x9FFF, chr_or);
                }
            },
        }
        self.sync_encryption();
        cart.mirroring = if self.mirror_code == 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
    }

    // -----------------------------------------------------------------
    // Register ports
    // -----------------------------------------------------------------

    /// `UNLOneBusWriteCPU410X`.
    fn write_cpu_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mut index = usize::from(addr & 0x3F);
        match index {
            0x1 => {
                // IRQLatch keeps the address-bit-12/HSYNC selector in bit 0.
                self.cpu410x[0x1] = value & 0xFE;
                return;
            }
            0x2 => {
                self.irq_reload = true;
                return;
            }
            0x3 => {
                self.irq = false;
                self.irq_a = false;
                return;
            }
            0x4 => {
                self.irq_a = true;
                return;
            }
            _ => {}
        }
        if (0x7..=0xA).contains(&index) {
            index = 0x7 + usize::from(self.cpu_mangle[index - 0x7]);
        }
        self.cpu410x[index] = value;
        self.sync(cart);
    }

    /// Selects the `$4139` handler: the misc security ROM on `408`, the shared
    /// register file otherwise.
    fn is_security_port(&self, addr: u16) -> bool {
        self.has_security && addr == 0x4139
    }

    /// `UNLOneBusWritePPU201X`.
    fn write_ppu_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mut index = usize::from(addr & 0x0F);
        if (2..=7).contains(&index) {
            index = 2 + usize::from(self.ppu_mangle[index - 2]);
        }
        self.ppu201x[index] = value;
        self.sync(cart);
    }

    /// `UNLOneBusWriteCPU4242`.
    fn write_4242(&mut self, cart: &mut CartData, value: u8) {
        self.reg4242 = value;
        self.sync(cart);
    }

    /// `UNLOneBusWriteMMC3`.
    fn write_mmc3(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.cpu410x[0x0B] & 0x08 != 0 {
            return; // FWEN bit set: the command port is write-protected
        }
        let index = self.mmc3_mangle[usize::from(value & 0x07)];
        match addr & 0xE001 {
            0x8000 => {
                let value = (value & 0xF8) | index;
                self.cpu410x[0x5] = (self.cpu410x[0x5] & 0x38) | (value & 0xC7);
                self.sync(cart);
            }
            0x8001 => match self.mmc3cmd() & 7 {
                0 => {
                    self.ppu201x[0x6] = value;
                    self.sync(cart);
                }
                1 => {
                    self.ppu201x[0x7] = value;
                    self.sync(cart);
                }
                2 => {
                    self.ppu201x[0x2] = value;
                    self.sync(cart);
                }
                3 => {
                    self.ppu201x[0x3] = value;
                    self.sync(cart);
                }
                4 => {
                    self.ppu201x[0x4] = value;
                    self.sync(cart);
                }
                5 => {
                    self.ppu201x[0x5] = value;
                    self.sync(cart);
                }
                6 => {
                    self.cpu410x[0x7] = value;
                    self.sync(cart);
                }
                _ => {
                    self.cpu410x[0x8] = value;
                    self.sync(cart);
                }
            },
            0xA000 => {
                self.cpu410x[0x6] = value;
                self.sync(cart);
            }
            0xC000 => self.cpu410x[0x1] = value,
            0xC001 => self.irq_reload = true,
            0xE000 => {
                self.irq = false;
                self.irq_a = false;
            }
            _ => self.irq_a = true,
        }
    }

    /// `Mapper408_WriteEmulatedASIC`: dispatches `$8000-$FFFF` by `$410B`.
    fn write_asic(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if self.cpu410x[0x0B] & 0x20 != 0 {
            if self.cpu410x[0x0B] & 0x10 != 0 {
                self.write_unrom(cart, value);
            } else {
                self.write_mmc1(cart, addr, value);
            }
        } else {
            self.write_mmc3(cart, addr, value);
        }
    }

    /// `UNLOneBusWriteUNROM`.
    fn write_unrom(&mut self, cart: &mut CartData, value: u8) {
        self.cpu410x[0x7] = value << 1;
        self.cpu410x[0x8] = (value << 1) | 1;
        self.sync(cart);
    }

    /// `UNLOneBusWriteMMC1`.
    fn write_mmc1(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        if value & 0x80 != 0 {
            self.mmc1_reg[0] |= 0x0C;
            self.mmc1_shift = 0;
            self.mmc1_bits = 0;
        } else {
            self.mmc1_shift |= (value & 1) << self.mmc1_bits;
            self.mmc1_bits += 1;
            if self.mmc1_bits == 5 {
                self.mmc1_reg[usize::from((addr >> 13) & 3)] = self.mmc1_shift;
                self.mmc1_shift = 0;
                self.mmc1_bits = 0;
            }
        }
        if self.mmc1_reg[0] & 0x10 != 0 {
            self.ppu201x[0x6] = self.mmc1_reg[1] << 2;
            self.ppu201x[0x7] = (self.mmc1_reg[1] << 2) | 2;
            self.ppu201x[0x2] = self.mmc1_reg[2] << 2;
            self.ppu201x[0x3] = (self.mmc1_reg[2] << 2) | 1;
            self.ppu201x[0x4] = (self.mmc1_reg[2] << 2) | 2;
            self.ppu201x[0x5] = (self.mmc1_reg[2] << 2) | 3;
        } else {
            self.ppu201x[0x6] = (self.mmc1_reg[1] << 2) & !7;
            self.ppu201x[0x7] = ((self.mmc1_reg[1] << 2) & !7) | 2;
            self.ppu201x[0x2] = ((self.mmc1_reg[1] << 2) & !7) | 4;
            self.ppu201x[0x3] = ((self.mmc1_reg[1] << 2) & !7) | 5;
            self.ppu201x[0x4] = ((self.mmc1_reg[1] << 2) & !7) | 6;
            self.ppu201x[0x5] = ((self.mmc1_reg[1] << 2) & !7) | 7;
        }
        self.sync(cart);
    }

    /// `Mapper408_ReadSecurityROM`.
    fn read_security(&self) -> u8 {
        if self.cpu410x[0x38] & 0x08 != 0 {
            self.cpu410x[0x39] & !0x01
        } else {
            (self.cpu410x[0x39] & !0x09) | if self.security_output != 0 { 0x08 } else { 0 }
        }
    }

    /// `Mapper408_WriteSecurityROM`: MSB-first command then a 2048-bit stream.
    fn write_security(&mut self, cart: &mut CartData, value: u8) {
        if value & 0x04 == 0 {
            // chip select asserted
            if self.cpu410x[0x39] & 0x02 == 0 && value & 0x02 != 0 {
                // rising clock edge
                if self.security_state < 8 {
                    self.security_command = (self.security_command << 1) | (value >> 3) & 1;
                    self.security_state += 1;
                    if self.security_state == 8 && self.security_command != 0x20 {
                        self.security_state = 0;
                    } else {
                        self.security_bitpos = 0;
                    }
                } else {
                    let index = usize::from((self.security_bitpos >> 3) & 0xFF);
                    let byte = cart.misc_rom.get(index).copied().unwrap_or(0);
                    let shift = 7 - (self.security_bitpos & 7) as u8;
                    self.security_output = (byte >> shift) & 1;
                    self.security_bitpos += 1;
                    if self.security_bitpos >= 2048 {
                        self.security_state = 0;
                    }
                }
            }
        } else {
            self.security_state = 0;
            self.security_command = 0;
            self.security_bitpos = 0;
        }
        self.cpu410x[0x39] = value;
    }

    /// `UNLOneBusWriteAPU40XX`.
    ///
    /// Returns the value the stock APU handler must see, or `None` when the
    /// Board consumed the write itself (hardware `return` before
    /// `defapuwrite`).
    fn write_apu_reg(&mut self, index0: u16, value: u8) -> Option<u8> {
        let index = usize::from(index0 & 0x3F);
        self.apu40xx[index] = value;
        match index {
            0x12 => {
                if self.apu40xx[0x30] & 0x10 != 0 {
                    self.pcm_addr = i16::from(value) << 6;
                }
            }
            0x13 => {
                if self.apu40xx[0x30] & 0x10 != 0 {
                    self.pcm_size = (i16::from(value) << 4) + 1;
                }
            }
            0x14 => {
                // OneBus DMA: four extra address bits and a `$2004`/`$2007`
                // destination chosen by the low bit of `$4034`.
                let base = (u16::from(value) << 8) | u16::from(self.apu40xx[0x34] & 0xF0);
                let mut shift = (self.apu40xx[0x34] >> 1) & 7;
                if shift == 0 {
                    shift = 8;
                }
                let count = 1u16 << shift;
                let target = if self.apu40xx[0x34] & 1 != 0 {
                    7 // $2007 data port
                } else {
                    4 // $2004 OAM data port
                };
                self.dma_request = Some((base, count, target));
                // returns before the stock `$4014` handler, so the
                // OAM DMA the plain register would start is not triggered.
                return None;
            }
            0x15 => {
                if self.apu40xx[0x30] & 0x10 != 0 {
                    self.pcm_enable = value & 0x10;
                    if self.pcm_irq != 0 {
                        self.irq = false;
                        self.pcm_irq = 0;
                    }
                    if self.pcm_enable != 0 {
                        self.pcm_latch = self.pcm_clock;
                    }
                    return Some(value & 0xEF);
                }
            }
            _ => {}
        }
        Some(value)
    }

    /// `UNLOneBusReadAPU40XX` post-processing.
    fn read_apu_reg(&self, addr: u16, value: u8) -> u8 {
        match addr & 0x3F {
            0x15 => {
                if self.apu40xx[0x30] & 0x10 != 0 {
                    (value & 0x7F) | self.pcm_irq
                } else {
                    value
                }
            }
            0x17 => {
                if self.cpu410x[0x0B] == 0x14 {
                    // Super Joy III pad: D2 mirrors the first DIP switch.
                    (value & !0x04) | if self.dipswitch & 1 != 0 { 0x04 } else { 0 }
                } else {
                    value
                }
            }
            _ => value,
        }
    }

    /// `UNLOneBusIRQHook`: one scanline of the shared counter.
    fn scanline_hook(&mut self) {
        let count = self.irq_count;
        if count == 0 || self.irq_reload {
            self.irq_count = self.cpu410x[0x1];
            self.irq_reload = false;
        } else {
            self.irq_count -= 1;
        }
        if count != 0 && self.irq_count == 0 && self.irq_a {
            self.irq = true;
        }
    }

    /// `UNLOneBusCpuHook`: the OneBus PCM channel.
    fn pcm_tick(&mut self, cart: &mut CartData, ctx: &CpuBusCtx) {
        if self.pcm_enable == 0 {
            return;
        }
        self.pcm_latch -= 1;
        if self.pcm_latch > 0 {
            return;
        }
        self.pcm_latch += self.pcm_clock;
        self.pcm_size -= 1;
        if self.pcm_size < 0 {
            self.pcm_irq = 0x80;
            self.pcm_enable = 0;
            self.irq = true;
            return;
        }
        let addr = (self.pcm_addr as u16) | ((u16::from(self.apu40xx[0x30]) ^ 3) << 14);
        let raw = self.cpu_read(&*cart, addr, ctx) >> 1;
        self.pcm_sample = Some(raw);
        self.pcm_addr = self.pcm_addr.wrapping_add(1) & 0x7FFF;
    }

    // -----------------------------------------------------------------
    // Power-on / reset (`UNLOneBusPower`, `UNLOneBusReset`)
    // -----------------------------------------------------------------

    /// Shared part of power-on and reset.
    fn reset_regs(&mut self) {
        if let Some(chip) = self.adpcm.as_deref_mut() {
            *chip = adpcm::TaikeeAdpcm::default();
        }
        self.cpu410x = [0; 64];
        self.ppu201x = [0; 16];
        self.apu40xx = [0; 64];
        self.cpu410x[0x0F] = 0xFF;
        if self.submapper == 10 || self.submapper == 11 {
            self.cpu410x[0x1C] = 0x02;
        }
        if self.submapper == 12 || self.submapper == 14 {
            self.cpu410x[0x1C] = 0x40;
        }
        self.irq_reload = false;
        self.irq_count = 0;
        self.irq_a = false;
        self.irq = false;
    }

    /// `info->Power` for the active board.
    fn power_on_board(&mut self, cart: &mut CartData) {
        if self.kind == OneBusKind::M407 {
            self.shared.fill(0);
            let size = cart.prg.len().min(0x8_0000);
            self.shared[..size].copy_from_slice(&cart.prg[..size]);
            self.shared.copy_within(..0x8_0000, 0x18_0000);
        }
        self.reset_regs();
        self.outer_bank = 0;
        self.reg4242 = 0;
        if let Some(board) = self.mapper296.as_deref_mut() {
            *board = Mapper296::default();
            self.chr_ram.fill(0);
        } else {
            self.dipswitch = 0;
        }
        self.pcm_enable = 0;
        self.pcm_irq = 0;
        self.pcm_addr = 0;
        self.pcm_size = 0;
        self.pcm_latch = 0;
        self.pcm_clock = 0xE1;
        self.pcm_sample = None;
        self.dma_request = None;
        self.mmc1_shift = 0;
        self.mmc1_bits = 0;
        self.mmc1_reg = [0; 4];
        self.security_state = 0;
        self.security_bitpos = 0;
        self.security_command = 0;
        self.security_output = 0;
        match self.kind {
            OneBusKind::M408 => {
                // `Mapper408_Power` re-arms the MMC1 shifter after the shared
                // power-on and resets the security ROM protocol.
                self.mmc1_reg[0] = 0x0C;
            }
            OneBusKind::M270 | OneBusKind::M436 => {
                if !self.chr_ram.is_empty() {
                    self.chr_ram.fill(0);
                }
            }
            OneBusKind::M256
            | OneBusKind::M296
            | OneBusKind::M407
            | OneBusKind::M419
            | OneBusKind::M423
            | OneBusKind::M424
            | OneBusKind::M425
            | OneBusKind::M426
            | OneBusKind::M427
            | OneBusKind::M496 => {}
        }
        self.sync(cart);
    }

    /// `info->Reset` (the shared `UNLOneBusReset`, even on `270`/`408`/`436`).
    fn reset_board(&mut self, cart: &mut CartData) {
        self.reset_regs();
        self.outer_bank = 0;
        self.reg4242 = 0;
        if !self.native_vt && self.kind != OneBusKind::M296 {
            self.dipswitch = self.dipswitch.wrapping_add(1);
        }
        self.sync(cart);
    }
}

// ---------------------------------------------------------------------------
// Mapper trait
// ---------------------------------------------------------------------------

impl MapperOneBus {
    fn prg_offset(&self, addr: u16) -> usize {
        let slot = usize::from(addr >> 13) & 3;
        self.prg_bank[slot] as usize * 0x2000 + usize::from(addr & 0x1FFF)
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        let memory = if self.kind == OneBusKind::M407 {
            &self.shared
        } else {
            &cart.prg
        };
        memory.get(self.prg_offset(addr)).copied().unwrap_or(0xFF)
    }

    fn write_shared_prg(&mut self, addr: u16, value: u8) {
        let offset = self.prg_offset(addr);
        if (0x80..=0x87).contains(&(offset >> 13)) {
            self.shared[offset] = value;
        }
    }

    fn chr_data<'a>(&'a self, cart: &'a CartData) -> &'a [u8] {
        match self.chr_src {
            ChrSrc::Prg if self.kind == OneBusKind::M407 => &self.shared,
            ChrSrc::Prg => &cart.prg,
            ChrSrc::Rom => &cart.chr,
            ChrSrc::Ram => &self.chr_ram,
        }
    }
}

impl Mapper for MapperOneBus {
    fn wram_enabled(&self) -> bool {
        self.kind != OneBusKind::M407 && (!self.native_vt || self.native_wram)
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn handles_ppu_regs(&self) -> bool {
        true
    }

    fn handles_apu_regs(&self) -> bool {
        !self.native_vt || self.adpcm.is_some()
    }

    fn has_opcode_fetch_hook(&self) -> bool {
        !self.native_vt
    }

    fn has_bus_engine(&self) -> bool {
        !self.native_vt
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.power_on_board(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        self.reset_board(cart);
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn set_dip_switch(&mut self, _cart: &mut CartData, value: u8) -> bool {
        self.dipswitch = value;
        true
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.read_prg(cart, addr)
        } else {
            ctx.open_bus
        }
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x8000 {
            self.read_prg(cart, addr)
        } else if self.kind == OneBusKind::M296 && addr == 0x412D {
            self.dipswitch
        } else {
            ctx.open_bus
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x8000 {
            if self.kind == OneBusKind::M407 {
                self.write_shared_prg(addr, value);
            }
            match self.kind {
                OneBusKind::M408 => self.write_asic(cart, addr, value),
                _ => self.write_mmc3(cart, addr, value),
            }
        }
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x412D if self.kind == OneBusKind::M296 => self.dipswitch,
            0x412C => {
                // `readDIP_FamilyPocket`
                if self.dipswitch & 1 != 0 {
                    8
                } else {
                    0
                }
            }
            0x4139 if self.has_security => self.read_security(),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if let Some(chip) = self.adpcm.as_deref_mut().filter(|_| addr == 0x410F) {
            chip.set_data(value);
            return;
        }
        if matches!(
            (self.kind, addr),
            (OneBusKind::M423, 0x4150) | (OneBusKind::M424, 0x411E) | (OneBusKind::M496, 0x4142)
        ) {
            self.outer_bank = value;
            self.sync(cart);
            return;
        }
        if addr < 0x4040 {
            // The APU wrapper also covers `$4020-$403F`, where hardware's
            // default handlers are no-ops (`$4034` programs the DMA engine).
            self.write_apu_reg(addr, value);
            return;
        }
        if (0x4100..=0x413F).contains(&addr) {
            if self.is_security_port(addr) {
                self.write_security(cart, value);
            } else {
                self.write_cpu_reg(cart, addr, value);
            }
            return;
        }
        if addr == 0x4242 {
            self.write_4242(cart, value);
        }
    }

    fn cpu_write_apu_reg(&mut self, _cart: &mut CartData, addr: u16, value: u8) -> Option<u8> {
        if let Some(chip) = self.adpcm.as_deref_mut().filter(|_| addr == 0x4016) {
            chip.set_clock(value & 4 != 0);
        }
        if self.native_vt {
            Some(value)
        } else {
            self.write_apu_reg(addr, value)
        }
    }

    fn cpu_read_apu_reg(&mut self, _cart: &CartData, addr: u16, value: u8) -> u8 {
        let value = if self.native_vt {
            value
        } else {
            self.read_apu_reg(addr, value)
        };
        if let Some(chip) = self.adpcm.as_deref().filter(|_| addr == 0x4017) {
            chip.status(value)
        } else {
            value
        }
    }

    fn cpu_write_ppu_reg(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_ppu_reg(cart, addr, value);
    }

    fn decrypt_opcode(&mut self, opcode: u8) -> u8 {
        let b = u32::from(opcode);
        let mixed = |mask: u32, low: u32, high: u32| {
            ((b & !mask) | ((b >> 1) & low) | ((b << 1) & high)) as u8
        };
        match self.encrypt_type {
            10 => mixed(0x36, 0x12, 0x24),
            11 => {
                let mut value = opcode;
                if self.encrypt_cfg & 0x02 != 0 {
                    let b = u32::from(value);
                    value = ((b & !0x30) | ((b >> 1) & 0x10) | ((b << 1) & 0x20)) as u8;
                }
                if self.encrypt_cfg & 0x40 != 0 {
                    let b = u32::from(value);
                    value = ((b & !0xC6) | ((b >> 1) & 0x42) | ((b << 1) & 0x84)) as u8;
                }
                value
            }
            12 => mixed(0xC6, 0x42, 0x84),
            14 => mixed(0xC0, 0x40, 0x80),
            _ => opcode,
        }
    }

    fn take_dma_request(&mut self) -> Option<(u16, u16, u8)> {
        self.dma_request.take()
    }

    fn take_pcm_sample(&mut self) -> Option<u8> {
        self.pcm_sample.take()
    }

    fn cpu_tick(&mut self, cart: &mut CartData, ctx: &CpuBusCtx) {
        if let Some(chip) = self.adpcm.as_deref_mut() {
            chip.tick();
        }
        if self.native_vt {
            if let Some(gpio) = self.gpio.as_deref_mut() {
                gpio.tick();
            }
            match self.mapper296.as_deref_mut() {
                Some(board) if board.mode == Mode296::Mmc1 => board.mmc1.cpu_tick(),
                Some(board) if board.mode != Mode296::Mmc3 => {}
                _ => self.pa12_filter = self.pa12_filter.saturating_sub(1),
            }
        } else {
            self.pcm_tick(cart, ctx);
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let page = self.chr_page[usize::from((addr >> 10) & 7)] as usize;
        let offset = page * 0x400 + usize::from(addr & 0x3FF);
        self.chr_data(cart).get(offset).copied().unwrap_or(0xFF)
    }

    fn ppu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !self.chr_writable || self.chr_src != ChrSrc::Ram {
            return;
        }
        let page = self.chr_page[usize::from((addr >> 10) & 7)] as usize;
        let offset = page * 0x400 + usize::from(addr & 0x3FF);
        if let Some(cell) = self.chr_ram.get_mut(offset) {
            *cell = value;
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        if !ctx.rendered_hblank() {
            return;
        }
        self.scanline_hook();
    }

    fn reset_vt(&mut self, cart: &mut CartData, regs: &mut VtRegFile, hard: bool) {
        self.reset_native(cart, regs, hard);
        if let Some(gpio) = self.gpio.as_deref_mut() {
            *gpio = gpio::Gpio::new(cart);
        }
    }

    fn sync_vt(&mut self, cart: &mut CartData, regs: &mut VtRegFile) {
        self.sync_native(cart, regs);
    }

    fn read_is_input_poll(&self, _cart: &CartData, addr: u16) -> bool {
        self.gpio
            .as_deref()
            .is_some_and(|gpio| gpio.is_input_poll(addr))
    }

    fn cpu_read_vt(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx, regs: &VtRegFile) -> u8 {
        if (0x4140..=0x415F).contains(&addr) && addr != 0x415C {
            if let Some(gpio) = self.gpio.as_deref_mut() {
                return gpio.read(addr, cart);
            }
        }
        self.peek_cpu_vt(cart, addr, ctx, regs)
    }

    fn peek_cpu_vt(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx, regs: &VtRegFile) -> u8 {
        match addr {
            0x412D if self.kind == OneBusKind::M296 => self.dipswitch,
            0x412C if self.kind == OneBusKind::M270 => self.dipswitch,
            0x415C => 0x10,
            0x4140..=0x415F => self
                .gpio
                .as_deref()
                .map_or(0xFF, |gpio| gpio.peek(addr, cart)),
            0x6000..=0x7FFF if self.gpio.is_some() && regs.reg4100[0x1C] & 0x40 != 0 => {
                crate::vt::vt369_rom_byte(
                    &cart.prg,
                    (self.native_window_bank as usize) << 13 | usize::from(addr & 0x1FFF),
                )
            }
            0x418A | 0x41B7 => 4,
            0x41B9 => 0x80,
            0x4100..=0x410D | 0x4160..=0x41FF => regs.reg4100[usize::from(addr & 0xFF)],
            0x8000..=0xFFFF => self.peek_cpu(cart, addr, ctx),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write_vt(
        &mut self,
        cart: &mut CartData,
        addr: u16,
        value: u8,
        ctx: &CpuBusCtx,
        regs: &mut VtRegFile,
    ) {
        if let Some(chip) = self.adpcm.as_deref_mut().filter(|_| addr == 0x410F) {
            chip.set_data(value);
            return;
        }
        if self.kind == OneBusKind::M407 && addr >= 0x8000 {
            self.write_shared_prg(addr, value);
        }
        if let Some(gpio) = self
            .gpio
            .as_deref_mut()
            .filter(|_| (0x4140..=0x415F).contains(&addr))
        {
            gpio.write(addr, value, cart, ctx);
        }
        self.write_native(cart, addr, value, regs);
    }

    fn ppu_read_vt(&mut self, cart: &CartData, addr: u16, ctx: &PpuBusCtx, regs: &VtRegFile) -> u8 {
        let caps = crate::vt::VtCapabilities::for_console(cart.console_kind);
        let value = if caps.bpp4_ext_palette && self.chr_src != ChrSrc::Ram {
            self.read_extended_chr(cart, addr, ctx, regs)
        } else {
            self.ppu_read(cart, addr, ctx)
        };
        if self.kind == OneBusKind::M296
            && self.prg_size >= 256 * 1024 * 1024
            && regs.reg4100[0x1E] & 0xC0 != 0
            && !ctx.vt_plane_hi
        {
            // Mapper 296 installs its read handler on the low-plane windows.
            ((value << 4) & 0x90) | ((value >> 4) & 0x09) | ((value << 1) & 0x44) | ((value >> 1) & 0x22)
        } else {
            value
        }
    }

    fn wants_audio_clock(&self) -> bool {
        self.adpcm.is_some()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        if self.adpcm.is_some() {
            AudioChannel::TaikeeAdpcm
        } else {
            AudioChannel::Count
        }
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.adpcm.as_deref().map_or(0.0, adpcm::TaikeeAdpcm::level)
    }

    fn ppu_clock_vt(&mut self, cart: &mut CartData, addr: u16, ctx: &PpuBusCtx, regs: &VtRegFile) {
        if self
            .mapper296
            .as_deref()
            .is_none_or(|board| board.mode == Mode296::Mmc3)
        {
            self.clock_native(cart, addr, ctx, regs);
        }
    }

    fn save_vt_state(&self, w: &mut StateWriter) {
        w.write_u8(self.pa12_filter);
        if let Some(board) = self.mapper296.as_deref() {
            board.save(w);
        }
    }

    fn load_vt_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.pa12_filter = r.read_u8()?;
        if let Some(board) = self.mapper296.as_deref_mut() {
            board.load(r)?;
        }
        Ok(())
    }

    fn save_vt369_state(&self, w: &mut StateWriter) {
        if let Some(gpio) = self.gpio.as_deref() {
            gpio.save(w);
        }
    }

    fn load_vt369_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if let Some(gpio) = self.gpio.as_deref_mut() {
            gpio.load(r)?;
        }
        Ok(())
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.cpu410x);
        w.write_bytes(&self.ppu201x);
        w.write_bytes(&self.apu40xx);
        w.write_u8(self.reg4242);
        w.write_u8(self.dipswitch);
        w.write_u8(self.irq_count);
        w.write_bool(self.irq_a);
        w.write_bool(self.irq_reload);
        w.write_bool(self.irq);
        w.write_u8(self.pcm_enable);
        w.write_u8(self.pcm_irq);
        w.write_i16(self.pcm_addr);
        w.write_i16(self.pcm_size);
        w.write_i16(self.pcm_latch);
        w.write_i16(self.pcm_clock);
        w.write_u8(self.encrypt_type);
        w.write_u8(self.encrypt_cfg);
        for bank in self.prg_bank {
            w.write_u32(bank);
        }
        for page in self.chr_page {
            w.write_u32(page);
        }
        w.write_u8(match self.chr_src {
            ChrSrc::Prg => 0,
            ChrSrc::Rom => 1,
            ChrSrc::Ram => 2,
        });
        w.write_bool(self.chr_writable);
        w.write_sized_bytes(&self.chr_ram);
        w.write_u8(self.mirror_code);
        w.write_u8(self.mmc1_shift);
        w.write_u8(self.mmc1_bits);
        w.write_bytes(&self.mmc1_reg);
        w.write_u16(self.security_state);
        w.write_u16(self.security_bitpos);
        w.write_u8(self.security_command);
        w.write_u8(self.security_output);
        if !self.native_vt
            && matches!(self.kind, OneBusKind::M423 | OneBusKind::M424 | OneBusKind::M496)
        {
            w.write_u8(self.outer_bank);
        }
        w.write_bytes(&self.shared);
        if let Some(chip) = self.adpcm.as_deref() {
            chip.save(w);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.cpu410x)?;
        r.read_into(&mut self.ppu201x)?;
        r.read_into(&mut self.apu40xx)?;
        self.reg4242 = r.read_u8()?;
        self.dipswitch = r.read_u8()?;
        self.irq_count = r.read_u8()?;
        self.irq_a = r.read_bool()?;
        self.irq_reload = r.read_bool()?;
        self.irq = r.read_bool()?;
        self.pcm_enable = r.read_u8()?;
        self.pcm_irq = r.read_u8()?;
        self.pcm_addr = r.read_i16()?;
        self.pcm_size = r.read_i16()?;
        self.pcm_latch = r.read_i16()?;
        self.pcm_clock = r.read_i16()?;
        self.encrypt_type = r.read_u8()?;
        self.encrypt_cfg = r.read_u8()?;
        for bank in &mut self.prg_bank {
            *bank = r.read_u32()?;
        }
        for page in &mut self.chr_page {
            *page = r.read_u32()?;
        }
        self.chr_src = match r.read_u8()? {
            0 => ChrSrc::Prg,
            1 => ChrSrc::Rom,
            _ => ChrSrc::Ram,
        };
        self.chr_writable = r.read_bool()?;
        let chr_ram = r.read_sized_bytes()?.to_vec();
        if !chr_ram.is_empty() {
            self.chr_ram = chr_ram;
        }
        self.mirror_code = r.read_u8()?;
        self.mmc1_shift = r.read_u8()?;
        self.mmc1_bits = r.read_u8()?;
        r.read_into(&mut self.mmc1_reg)?;
        self.security_state = r.read_u16()?;
        self.security_bitpos = r.read_u16()?;
        self.security_command = r.read_u8()?;
        self.security_output = r.read_u8()?;
        if !self.native_vt
            && matches!(self.kind, OneBusKind::M423 | OneBusKind::M424 | OneBusKind::M496)
        {
            self.outer_bank = r.read_u8()?;
        }
        r.read_into(&mut self.shared)?;
        if let Some(chip) = self.adpcm.as_deref_mut() {
            chip.load(r)?;
        }
        self.pcm_sample = None;
        self.dma_request = None;
        self.pa12_filter = 0;
        // Mirroring lives on `CartData`, so re-derive it (and the page tables,
        // which are pure functions of the register file).
        if !self.native_vt {
            self.sync(cart);
        }
        Ok(())
    }
}
