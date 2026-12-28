//! Front Far East Super Magic Card — iNES mappers 6, 8, 12 (submapper 1) and 17.
//!
//! GPL-2.0+.
//!
//! The 4 KiB bootstrap occupies scratch RAM at CPU $5000–$5FFF.
//! Super Magic Card NMIs pass through its handler before entering the game.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::{CartData, RomQuirk};
use crate::savestate::{StateReader, StateWriter};

/// Embedded 4 KiB FFE bootstrap ROM payload.
const BOOTSTRAP: &[u8; 4096] = include_bytes!("../ffe_bootstrap.bin");

mod transfer;
pub(crate) use transfer::{
    discard_partial_page, interrupted_trainer, release_copy_guard, CopierBoot,
};

/// Which FFE board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfeKind {
    /// Mapper 6 (1M PRG, submapper selects the mode).
    M6,
    /// Mapper 8 (treated as mapper 6 submapper 4).
    M8,
    /// Mapper 12 submapper 1 (multicart).
    M12,
    /// Mapper 17.
    M17,
}

/// Mappers 6 / 8 / 12.1 / 17.
pub struct MapperFfe {
    kind: FfeKind,
    nes2: bool,
    submapper: u8,
    original_prg: Vec<u8>,
    initial_banks: [u8; 4],
    prg8k: [u8; 4],
    boot: CopierBoot,
    chr1k: [u8; 12],
    latch_mmc4: [u8; 2],
    // WRAM: $0000-$1FFF = CPU $6000-$7FFF, $2000-$2FFF = CPU $5000-$5FFF
    wram: Vec<u8>,
    // 256 KiB CHR-RAM; iNES CHR-ROM contents are copied in at load time
    chr_ram: Vec<u8>,
    ciram: Vec<u8>,
    mc1_mode: u8,
    mc2_mode: u8,
    ext_mode: u8,
    latch: u8,
    lock_chr: u8,
    smc_irq: bool,
    a12_high: bool,
    fds_io: u8,
    fds_counter: i16,
    irq_counter: u16,
    irq_asserted: bool,
}

impl MapperFfe {
    /// Creates the board.
    pub fn new(kind: FfeKind, cart: &mut CartData) -> MapperFfe {
        let mapper_number = cart.mapper_number;
        let original_prg_banks8 = i32::max(1, cart.prg.len() as i32 / 8192);

        // A split 4 Mbit dump packs the second PRG chip in the CHR field.
        // A linear 512 KiB dump already contains both halves.
        if mapper_number == 12 && !cart.chr_is_ram {
            cart.prg.resize(512 * 1024, 0xFF);
            let len = cart.chr.len().min(256 * 1024);
            cart.prg[256 * 1024..256 * 1024 + len].copy_from_slice(&cart.chr[..len]);
        }

        let mut board = MapperFfe {
            kind,
            nes2: cart.nes2,
            submapper: cart.submapper,
            original_prg: cart.prg.clone(),
            initial_banks: std::array::from_fn(|i| (original_prg_banks8 + i as i32 - 4) as u8),
            prg8k: [0; 4],
            boot: CopierBoot::default(),
            chr1k: [0; 12],
            latch_mmc4: [0; 2],
            wram: vec![0u8; 16384],
            chr_ram: vec![0xFF; 262144],
            ciram: vec![0u8; 2048],
            mc1_mode: 0,
            mc2_mode: 0,
            ext_mode: 0,
            latch: 0,
            lock_chr: 0,
            smc_irq: false,
            a12_high: false,
            fds_io: 0,
            fds_counter: 0,
            irq_counter: 0,
            irq_asserted: false,
        };

        board.power_on(cart);
        board
    }

    fn load_copier_image(&mut self, cart: &mut CartData) {
        self.mc1_mode = self.mc1_mode_initial(cart.mirroring);
        self.mc2_mode = self.mc2_mode_initial();
        self.ext_mode = if self.kind == FfeKind::M17 {
            0x47
        } else {
            0x42
        };
        self.latch = 0;
        self.lock_chr = 0;
        self.latch_mmc4 = [0; 2];
        self.prg8k = self.initial_banks;
        self.chr1k = std::array::from_fn(|i| (i & 7) as u8);
        cart.prg.copy_from_slice(&self.original_prg);
        self.chr_ram.fill(0xFF);
        if self.kind != FfeKind::M12 && !cart.chr_is_ram {
            let len = cart.chr.len().min(self.chr_ram.len());
            // Only the fixed CNROM mode starts with page 3 selected.
            let dst = if len == 8192 && self.mc1_mode >> 5 == 7 {
                24576
            } else {
                0
            };
            self.chr_ram[dst..dst + len].copy_from_slice(&cart.chr[..len]);
        }
        self.install_bootstrap(cart);
    }

    fn trainer_addr(&self) -> u16 {
        if self.kind == FfeKind::M17 && self.submapper != 0 {
            0x5C00 | (u16::from(self.submapper & 3) << 8)
        } else {
            0x7000
        }
    }

    fn mc1_mode_initial(&self, mirroring: Mirroring) -> u8 {
        // mapper 8 is treated as mapper 6 submapper 4; iNES 1.0 mapper 6 uses
        // submapper 1
        let sub = match self.kind {
            FfeKind::M8 => 4,
            FfeKind::M6 => {
                if self.nes2 {
                    self.submapper
                } else {
                    1
                }
            }
            _ => 1,
        };
        (sub << 5)
            | if mirroring == Mirroring::Vertical {
                0x03
            } else {
                0x13
            }
    }

    fn mc2_mode_initial(&self) -> u8 {
        if matches!(self.kind, FfeKind::M12 | FfeKind::M17) {
            0x00
        } else {
            0x03
        }
    }

    fn install_bootstrap(&mut self, cart: &mut CartData) {
        self.wram[0x2000..0x3000].copy_from_slice(BOOTSTRAP);
        // The bootstrap forwards NMIs to the original game vector.
        self.wram[0x204F] = self.read_prg(cart, 0xFFFA);
        self.wram[0x2050] = self.read_prg(cart, 0xFFFB);
        if self.kind == FfeKind::M17 {
            // Keep the BIOS delay before the game handler. Some trainers
            // schedule their M2 IRQ relative to the start of this routine.
            let vector = self.prg_index(cart, 0xFFFA);
            if let Some(bytes) = cart.prg.get_mut(vector..vector + 2) {
                bytes.copy_from_slice(&0x5032u16.to_le_bytes());
            }
        }
    }

    fn write_reg(&mut self, addr: u16, value: u8) {
        match addr {
            0x4024 => self.irq_asserted = false,
            0x4025 => {
                self.irq_asserted = false;
                if !self.smc_irq {
                    self.fds_io = value;
                    if (value & 0x42) != 0 {
                        self.fds_counter = 0;
                    }
                }
            }
            0x42FC..=0x42FF => {
                self.mc1_mode = (value & 0xF0) | (addr as u8 & 0x03);
                if self.mc1_mode >= 0x80 {
                    self.lock_chr = 0;
                }
            }
            0x43FC..=0x43FF => {
                self.mc2_mode = (value & 0xF0) | (addr as u8 & 0x03);
                self.latch = value;
            }
            0x4500 => self.ext_mode = value,
            0x4501 => {
                self.smc_irq = false;
                self.irq_asserted = false;
            }
            0x4502 => {
                self.irq_counter = (self.irq_counter & 0xFF00) | u16::from(value);
                self.irq_asserted = false;
            }
            0x4503 => {
                self.smc_irq = true;
                self.irq_counter = (self.irq_counter & 0x00FF) | (u16::from(value) << 8);
                self.irq_asserted = false;
            }
            0x4504..=0x4507 => {
                let mut v = value;
                if self.mc2_mode & 2 != 0 {
                    v >>= 2;
                }
                self.prg8k[usize::from(addr & 3)] = v;
                self.wram[0x2500 | usize::from(addr & 0x1F)] = v;
                return;
            }
            0x4510..=0x451B => self.chr1k[usize::from(addr & 0x0F)] = value,
            _ => {}
        }
        // SMC register content is cached at WRAM $5500-$551F
        if (0x4500..=0x451F).contains(&addr) {
            self.wram[0x2500 | usize::from(addr & 0x1F)] = value;
        }
    }

    fn chr_writable(&self) -> bool {
        (self.mc1_mode & 0xE1) < 0x81 && self.lock_chr == 0
    }

    fn chr_bank_number(&self, addr: u16) -> usize {
        if (self.ext_mode & 0x01) != 0 {
            if (self.ext_mode & 0x04) != 0 {
                return usize::from(self.chr1k[usize::from(addr >> 10)]);
            }
            // MMC4-style 4 KiB banks selected by the FD/FE latch
            let half = usize::from((addr >> 12) & 1);
            let idx = (half << 2) | usize::from(self.latch_mmc4[half]);
            let bank = self.chr1k[idx];
            return (usize::from(bank) & 0xFC) | usize::from((addr >> 10) & 3);
        }
        let bank8 = match self.mc1_mode >> 5 {
            0 | 2 => 0,
            1 | 4 | 5 => self.latch & 3,
            3 => (self.latch >> 4) & 3,
            6 => self.latch & 1,
            _ => 3,
        };
        (usize::from(bank8) << 3) | usize::from((addr >> 10) & 7)
    }

    fn ciram_offset(&self, addr: u16) -> usize {
        let ofs = usize::from(addr & 0x3FF);
        if (self.mc1_mode & 1) != 0 {
            // MI_V (bit4=0) or MI_H (bit4=1)
            return if (self.mc1_mode & 0x10) != 0 {
                (if ((addr >> 10) & 2) != 0 { 0x400 } else { 0 }) | ofs
            } else {
                usize::from(addr & 0x400) | ofs
            };
        }
        // MI_0 (bit4=0) or MI_1 (bit4=1)
        (if (self.mc1_mode & 0x10) != 0 {
            0x400
        } else {
            0
        }) | ofs
    }

    fn clock_smc_counter(&mut self) {
        if !self.smc_irq {
            return;
        }
        if self.irq_counter == 0xFFFF {
            self.smc_irq = false;
            self.irq_asserted = true;
        } else {
            self.irq_counter += 1;
        }
    }

    fn prg_index(&self, cart: &CartData, addr: u16) -> usize {
        let (bank, size) = if self.mc2_mode & 1 == 0 {
            (self.prg8k[usize::from((addr >> 13) & 3)], 8192)
        } else {
            let high = addr >= 0xC000;
            match self.mc1_mode >> 5 {
                0 => (if high { 7 } else { self.latch & 7 }, 16384),
                1 => (if high { 7 } else { (self.latch >> 2) & 15 }, 16384),
                2 => (if high { 15 } else { self.latch & 15 }, 16384),
                3 => (if high { self.latch & 15 } else { 15 }, 16384),
                4 => ((self.latch >> 4) & 3, 32768),
                _ => (3, 32768),
            }
        };
        usize::from(bank) % (cart.prg.len() / size).max(1) * size + (usize::from(addr) & (size - 1))
    }

    fn read_prg(&self, cart: &CartData, addr: u16) -> u8 {
        cart.prg
            .get(self.prg_index(cart, addr))
            .copied()
            .unwrap_or(0)
    }
}

impl Mapper for MapperFfe {
    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn inhibit_frame_irq_on_boot(&self) -> bool {
        true
    }

    fn trainer_handoff(&mut self, next_pc: u16) {
        if next_pc == 0x5006 && self.kind != FfeKind::M17 && !self.boot.ready {
            self.boot = CopierBoot {
                ready: true,
                prg: self.prg8k,
                mc1: self.mc1_mode,
                mc2: self.mc2_mode,
                ext: self.ext_mode,
                latch: self.latch,
            };
        }
    }

    fn interrupt_trainer(&mut self, cart: &mut CartData, booting: bool, copying: bool) -> bool {
        if !self.boot.ready && booting {
            self.load_copier_image(cart);
            self.wram[0x1000..0x1200].copy_from_slice(&cart.trainer_data[..512]);
            return true;
        }
        if self.boot.ready && copying {
            discard_partial_page(&cart.trainer_data, &mut self.wram);
            self.prg8k = self.boot.prg;
            self.mc1_mode = self.boot.mc1;
            self.mc2_mode = self.boot.mc2;
            self.ext_mode = self.boot.ext;
            self.latch = self.boot.latch;
        }
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.reset(cart);
        self.boot = CopierBoot::default();
        self.wram.fill(0);
        if self.kind == FfeKind::M17 {
            // Use an erased work area at power-up. An all-zero block can
            // look like valid initialized data to the SMC game routines.
            self.wram[..0x2000].fill(0xFF);
        }
        self.ciram.fill(0);
        self.load_copier_image(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        if cart.trainer && self.trainer_addr() == 0x7000 {
            release_copy_guard(&cart.trainer_data, &mut self.wram);
        }
        // F4067 checks $8000 immediately after writing $42FF. Return
        // from its 8 KiB mapping without discarding the copied program.
        if self.kind == FfeKind::M6 && cart.quirk == RomQuirk::FfeResetMapping {
            self.mc2_mode = self.mc2_mode_initial();
            self.latch = 0;
        }
        self.smc_irq = false;
        self.a12_high = false;
        self.irq_counter = 0;
        self.irq_asserted = false;
        self.fds_io = 0;
        self.fds_counter = 0;
    }

    fn original_prg(&self) -> Option<&[u8]> {
        Some(&self.original_prg)
    }

    fn persistent_prg(&self) -> bool {
        false
    }

    fn hard_reset_pc(&self, cart: &CartData) -> Option<u16> {
        // The Magic Card bootstrap calls $7003 and then follows the updated
        // reset vector. Super Magic Card trainers are entered directly.
        cart.trainer.then(|| {
            if self.kind == FfeKind::M17 {
                self.trainer_addr()
            } else {
                0x5000
            }
        })
    }

    // the board has no ordinary WRAM; $6000-$7FFF is the first WRAM page
    fn wram_enabled(&self) -> bool {
        false
    }

    fn load_trainer(&mut self, _cart: &mut CartData, trainer: &[u8]) {
        let len = trainer.len().min(512);
        let addr = self.trainer_addr();
        for (i, &value) in trainer[..len].iter().enumerate() {
            let a = usize::from(addr) + i;
            let offset = if a < 0x6000 {
                0x2000 | (a & 0xFFF)
            } else {
                a & 0x1FFF
            };
            self.wram[offset] = value;
        }
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram[usize::from(addr & 0x1FFF)]
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.wram[usize::from(addr & 0x1FFF)] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_prg(cart, addr)
    }

    fn peek_cpu_exp(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x4500 => self.ext_mode,
            0x5000..=0x5FFF => self.wram[0x2000 | usize::from(addr & 0xFFF)],
            _ => (addr >> 8) as u8,
        }
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr >= 0x5000 {
            // $5000-$5FFF: second WRAM page
            self.wram[0x2000 | usize::from(addr & 0xFFF)] = value;
            return;
        }
        if addr < 0x4800 {
            self.write_reg(addr, value);
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // With write protection disabled, trainers patch the selected PRG
        // DRAM directly instead of changing the bank latch.
        if (self.mc1_mode & 0x02) != 0 {
            self.latch = value;
            if (self.mc2_mode & 0x03) != 0 {
                self.prg8k[usize::from((addr >> 13) & 3)] = value >> 2;
            }
        } else {
            let index = self.prg_index(cart, addr);
            if let Some(byte) = cart.prg.get_mut(index) {
                *byte = value;
            }
        }
    }

    fn ppu_read(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let bank = self.chr_bank_number(addr) & 0xFF;
        self.chr_ram[(bank * 1024) | usize::from(addr & 0x3FF)]
    }

    fn ppu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let addr = addr & 0x1FFF;
        // in modes 5-7 with single-screen mirroring, a $2007 write to CHR
        // locks or unlocks CHR-RAM depending on the single-screen bit
        if self.mc1_mode >= 0xA0 && (self.mc1_mode & 1) == 0 {
            self.lock_chr = u8::from((self.mc1_mode & 0x10) != 0);
        }
        if self.chr_writable() {
            let bank = self.chr_bank_number(addr) & 0xFF;
            self.chr_ram[(bank * 1024) | usize::from(addr & 0x3FF)] = value;
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if (self.ext_mode & 0x02) != 0 {
            return self.ciram[self.ciram_offset(addr)];
        }
        let bank = self.chr1k[8 + usize::from((addr >> 10) & 3)];
        self.chr_ram[(usize::from(bank) * 1024) | usize::from(addr & 0x3FF)]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        if (self.ext_mode & 0x02) != 0 {
            return self.ciram[self.ciram_offset(addr)];
        }
        let bank = self.chr1k[8 + usize::from((addr >> 10) & 3)];
        self.chr_ram[(usize::from(bank) * 1024) | usize::from(addr & 0x3FF)]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        if (self.ext_mode & 0x02) != 0 {
            let index = self.ciram_offset(addr);
            self.ciram[index] = value;
        } else {
            let bank = self.chr1k[8 + usize::from((addr >> 10) & 3)];
            let index = (usize::from(bank) * 1024) | usize::from(addr & 0x3FF);
            self.chr_ram[index] = value;
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        // FDS data IRQ counter (3 PPU dots per CPU cycle)
        self.fds_counter = self.fds_counter.wrapping_add(3);
        while self.fds_counter >= 448 && (self.fds_io & 0x80) != 0 {
            self.irq_asserted = true;
            self.fds_counter -= 448;
        }
        if (self.ext_mode & 0x08) == 0 {
            self.clock_smc_counter();
        }
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        let high = addr_bus & 0x1000 != 0;
        if self.ext_mode & 8 != 0 && high && !self.a12_high {
            self.clock_smc_counter();
        }
        self.a12_high = high;
        // Only pattern fetches reach the MMC4-style FD/FE latches.
        if addr_bus < 0x2000 && self.ext_mode & 5 == 1 {
            let a = addr_bus & 0x0FF8;
            if a == 0x0FD8 || a == 0x0FE8 {
                let slot = usize::from((addr_bus >> 12) & 1);
                self.latch_mmc4[slot] = ((addr_bus >> 10) & 4) as u8 | ((addr_bus >> 4) & 2) as u8;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg8k);
        w.write_bytes(&self.chr1k);
        w.write_bytes(&self.latch_mmc4);
        w.write_u8(self.mc1_mode);
        w.write_u8(self.mc2_mode);
        w.write_u8(self.ext_mode);
        w.write_u8(self.latch);
        w.write_u8(self.lock_chr);
        w.write_bool(self.smc_irq);
        w.write_u8(self.fds_io);
        w.write_i16(self.fds_counter);
        w.write_u16(self.irq_counter);
        w.write_bool(self.irq_asserted);
        w.write_bytes(&self.wram);
        w.write_bytes(&self.chr_ram);
        w.write_bytes(&self.ciram);
        w.write_bytes(b"SMCA");
        w.write_bool(self.a12_high);
        self.boot.save(w);
    }

    fn load_state(
        &mut self,
        _cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.prg8k)?;
        r.read_into(&mut self.chr1k)?;
        r.read_into(&mut self.latch_mmc4)?;
        self.mc1_mode = r.read_u8()?;
        self.mc2_mode = r.read_u8()?;
        self.ext_mode = r.read_u8()?;
        self.latch = r.read_u8()?;
        self.lock_chr = r.read_u8()?;
        self.smc_irq = r.read_bool()?;
        self.fds_io = r.read_u8()?;
        self.fds_counter = r.read_i16()?;
        self.irq_counter = r.read_u16()?;
        self.irq_asserted = r.read_bool()?;
        r.read_into(&mut self.wram)?;
        r.read_into(&mut self.chr_ram)?;
        r.read_into(&mut self.ciram)?;
        self.a12_high = r.consume_prefix(b"SMCA") && r.read_bool()?;
        self.boot = CopierBoot::load(r)?;
        Ok(())
    }
}
