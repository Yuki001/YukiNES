//! Front Far East Super Magic Card — iNES mappers 6, 8, 12 (submapper 1) and 17.
//!
//! GPL-2.0+.
//!
//! The board boots from an embedded 4 KiB bootstrap image.
//! deflate-compressed base64 blob; the inflated bytes live in the parent
//! `mappers/` directory as `ffe_bootstrap.bin` (SHA-256
//! `9a5d8eea38252d3484f4d391fe21351bb0f8de2905905bb8ba96fb6f93ff6fd4`) and are
//! installed at WRAM `$2000-$2FFF`, exactly like `InstallBootstrap` does.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Embedded 4 KiB FFE bootstrap ROM payload.
const BOOTSTRAP: &[u8; 4096] = include_bytes!("../ffe_bootstrap.bin");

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
    trainer: bool,
    prg8k: [u8; 4],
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

        let mut chr_ram = vec![0xFFu8; 262144];
        if mapper_number == 12 {
            // Mapper 12 multicarts expose the dump's CHR payload on the upper
            // half of their 4-Mbit PRG address space. Pattern memory itself is
            // writable RAM.
            let mut expanded = vec![0xFFu8; 512 * 1024];
            let prg_n = cart.prg.len().min(256 * 1024);
            expanded[..prg_n].copy_from_slice(&cart.prg[..prg_n]);
            let chr_n = cart.chr.len().min(256 * 1024);
            expanded[256 * 1024..256 * 1024 + chr_n].copy_from_slice(&cart.chr[..chr_n]);
            cart.prg = expanded;
        } else if !cart.chr.is_empty() {
            // Other FFE boards seed their battery-backed CHR-RAM from CHR-ROM.
            let src = cart.chr.len().min(262144);
            let dst = if cart.chr.len() == 8192 { 24576 } else { 0 };
            chr_ram[dst..dst + src].copy_from_slice(&cart.chr[..src]);
        }

        let mut board = MapperFfe {
            kind,
            nes2: cart.nes2,
            submapper: cart.submapper,
            trainer: cart.trainer,
            prg8k: [0; 4],
            chr1k: [0; 12],
            latch_mmc4: [0; 2],
            wram: vec![0u8; 16384],
            chr_ram,
            ciram: vec![0u8; 2048],
            mc1_mode: 0,
            mc2_mode: 0,
            ext_mode: 0,
            latch: 0,
            lock_chr: 0,
            smc_irq: false,
            fds_io: 0,
            fds_counter: 0,
            irq_counter: 0,
            irq_asserted: false,
        };

        // power-on register defaults
        board.mc1_mode = board.mc1_mode_initial(cart.mirroring);
        board.mc2_mode = board.mc2_mode_initial();
        board.ext_mode = if kind == FfeKind::M17 { 0x47 } else { 0x42 };
        for i in 0..4i32 {
            board.prg8k[(3 - i) as usize] = (original_prg_banks8 - i - 1) as u8;
        }
        for i in 0..8 {
            board.chr1k[i] = i as u8;
        }
        for i in 8..12 {
            board.chr1k[i] = (i & 7) as u8;
        }
        board.install_bootstrap(cart);
        board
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
        (sub << 5) | u8::from(mirroring == Mirroring::Vertical) | 0x12
    }

    fn mc2_mode_initial(&self) -> u8 {
        if self.kind == FfeKind::M17 {
            0x00
        } else {
            0x03
        }
    }

    fn install_bootstrap(&mut self, cart: &CartData) {
        self.wram[0x2000..0x3000].copy_from_slice(BOOTSTRAP);
        // The bootstrap forwards NMIs to the original game vector.
        self.wram[0x204F] = read_prg(cart, &self.prg8k, self.mc1_mode, self.mc2_mode, self.latch, 0xFFFA);
        self.wram[0x2050] = read_prg(cart, &self.prg8k, self.mc1_mode, self.mc2_mode, self.latch, 0xFFFB);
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
                self.mc2_mode = addr as u8 & 0x03;
                self.latch = (self.latch & 0xFC) | (value & 0x03);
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
                if self.mc2_mode != 0 {
                    v >>= 2;
                }
                self.prg8k[usize::from(addr & 3)] = v;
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
}

/// PRG read over the FFE register set (free function so the constructor can
/// resolve the NMI vector before the board exists).
fn read_prg(
    cart: &CartData,
    prg8k: &[u8; 4],
    mc1_mode: u8,
    mc2_mode: u8,
    latch: u8,
    addr: u16,
) -> u8 {
    let banks8 = i32::max(1, cart.prg.len() as i32 / 8192);
    let banks16 = i32::max(1, cart.prg.len() as i32 / 16384);
    let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);

    let read8 = |bank: i32, addr: u16| -> u8 {
        let index = (bank.rem_euclid(banks8) * 8192) as usize | usize::from(addr & 0x1FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    };
    let read16 = |bank: i32, addr: u16| -> u8 {
        let index = (bank.rem_euclid(banks16) * 16384) as usize | usize::from(addr & 0x3FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    };
    let read32 = |bank: i32, addr: u16| -> u8 {
        let index = (bank.rem_euclid(banks32) * 32768) as usize | usize::from(addr & 0x7FFF);
        cart.prg.get(index).copied().unwrap_or(0)
    };

    if (mc2_mode & 0x01) == 0 {
        // 4M PRG mode
        return read8(i32::from(prg8k[usize::from((addr >> 13) & 3)]), addr);
    }
    let (lo, hi) = match mc1_mode >> 5 {
        0 => (i32::from(latch & 7), 7),
        1 => (i32::from((latch >> 2) & 15), 7),
        2 => (i32::from(latch & 15), 15),
        3 => (15, i32::from(latch & 15)),
        4 => return read32(i32::from((latch >> 4) & 3), addr),
        _ => return read32(3, addr), // modes 5-7 select fixed 32 KiB bank 3
    };
    if addr < 0xC000 {
        read16(lo, addr)
    } else {
        read16(hi, addr)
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

    fn hard_reset_pc(&self, cart: &CartData) -> Option<u16> {
        if cart.mapper_number == 12 && self.trainer {
            Some(0x5000)
        } else {
            None
        }
    }

    // the board has no ordinary WRAM; $6000-$7FFF is the first WRAM page
    fn wram_enabled(&self) -> bool {
        false
    }

    fn load_trainer(&mut self, _cart: &mut CartData, trainer: &[u8]) {
        let len = trainer.len().min(512);
        self.wram[0x1000..0x1000 + len].copy_from_slice(&trainer[..len]);
    }

    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.wram[usize::from(addr & 0x1FFF)]
    }

    fn cpu_write_wram(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.wram[usize::from(addr & 0x1FFF)] = value;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        read_prg(
            cart,
            &self.prg8k,
            self.mc1_mode,
            self.mc2_mode,
            self.latch,
            addr,
        )
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        read_prg(
            cart,
            &self.prg8k,
            self.mc1_mode,
            self.mc2_mode,
            self.latch,
            addr,
        )
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr >= 0x5000 {
            return self.wram[0x2000 | usize::from(addr & 0xFFF)];
        }
        if addr < 0x4800 && addr == 0x4500 {
            return self.ext_mode;
        }
        (addr >> 8) as u8 // open bus approximation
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

    fn cpu_write(&mut self, _cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        // $8000-$FFFF: latch register (only writable when PRG-DRAM
        // write-enable is set)
        if (self.mc1_mode & 0x02) != 0 {
            self.latch = value;
            if (self.mc2_mode & 0x03) != 0 {
                self.prg8k[usize::from((addr >> 13) & 3)] = value >> 2;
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

    fn ppu_clock(&mut self, _cart: &mut CartData, addr_bus: u16, ctx: &PpuBusCtx) {
        // in A12 mode the SMC counter is clocked eight times per scanline
        if (self.ext_mode & 0x08) != 0 && ctx.dot == 320 {
            for _ in 0..8 {
                self.clock_smc_counter();
            }
        }
        // MMC4-style latch on FD/FE tile fetches
        if (self.ext_mode & 0x01) != 0 && (self.ext_mode & 0x04) == 0 {
            let a = addr_bus & 0x0FF8;
            if a == 0x0FD8 || a == 0x0FE8 {
                let slot = usize::from((addr_bus >> 12) & 1);
                self.latch_mmc4[slot] =
                    ((addr_bus >> 10) & 4) as u8 | ((addr_bus >> 4) & 2) as u8;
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
        Ok(())
    }
}
