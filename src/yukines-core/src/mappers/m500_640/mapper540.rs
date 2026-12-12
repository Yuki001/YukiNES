//! Mapper 540 — 82112C (`359.c`, the `540` variant).
//!
//! Split out of `mappers/nes2_w6b.rs`. Same board family as mapper 359: four
//! `$8000` PRG registers, four `$9000` outer/mask registers, eight `$A000`
//! CHR registers and the `$C000` IRQ block, plus the FDS sound register file
//! at `$4020-$40FF`. Unlike 359 the CHR side is wired as four 2 KiB banks
//! taken from `reg2[0]`, `reg2[1]`, `reg2[6]` and `reg2[7]`, and the board has
//! no `info->Reset` (every register survives the button).

use crate::error::EmuResult;
use crate::mappers::common::fds_regs::FdsRegs;
use crate::mappers::common::page_table::{
    code_from_mirroring, ChrPage, PageTable, PrgPage, HBLANK_DOT,
};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// Mapper 540.
pub struct Mapper540 {
    pages: PageTable,
    /// `reg[4]`: `$8000-$8003` PRG banks.
    reg: [u8; 4],
    /// `exRegs[4]`: `$9000-$9003` outer bank, window mask, mirroring mode and
    /// CHR outer bank.
    ex_regs: [u8; 4],
    /// `creg[8]`: `$A000-$A003` / `$B000-$B003` CHR banks.
    creg: [u8; 8],
    /// IRQ enable bits.
    irq_a: u8,
    /// `IRQLatch`.
    irq_latch: u8,
    /// `IRQReload`.
    irq_reload: u8,
    /// `irqPA12`: selects the scanline counter instead of the CPU countdown.
    irq_pa12: u8,
    /// `IRQAutoEnable`.
    irq_auto_enable: u8,
    /// 8-bit scanline counter.
    irq_count8: u8,
    /// Signed 16-bit CPU countdown (`IRQCount16`).
    irq_count16: i16,
    /// Latched IRQ line.
    irq: bool,
    /// FDS sound register file exposed at `$4020-$40FF`.
    fds: FdsRegs,
}

impl Mapper540 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper540 {
        let mut board = Mapper540 {
            pages: PageTable::new(cart),
            reg: [0; 4],
            ex_regs: [0; 4],
            creg: [0; 8],
            irq_a: 0,
            irq_latch: 0,
            irq_reload: 0,
            irq_pa12: 0,
            irq_auto_enable: 0,
            irq_count8: 0,
            irq_count16: 0,
            irq: false,
            fds: FdsRegs::default(),
        };
        board.power_on(cart);
        board
    }

    /// Clears the register file, the IRQ state and the page table.
    fn clear_state(&mut self) {
        self.pages.prg = [PrgPage::ZERO; 64];
        self.pages.chr = [ChrPage::ZERO; 8];
        self.reg = [0; 4];
        self.ex_regs = [0; 4];
        self.creg = [0; 8];
        self.irq_a = 0;
        self.irq_latch = 0;
        self.irq_reload = 0;
        self.irq_pa12 = 0;
        self.irq_auto_enable = 0;
        self.irq_count8 = 0;
        self.irq_count16 = 0;
        self.irq = false;
        self.fds = FdsRegs::default();
    }

    /// `Mapper359_Init` / `Sync` with the 540 CHR wiring.
    fn sync(&mut self, cart: &mut CartData) {
        let mask = match self.ex_regs[1] & 3 {
            0 => 0x3Fu8,
            1 => 0x1Fu8,
            2 => 0x2Fu8,
            _ => 0x0Fu8,
        };
        let outer = (self.ex_regs[0] & 0x38) << 1;
        self.pages
            .set_prg8(0x6000, i32::from((self.reg[3] & mask) | outer));
        self.pages
            .set_prg8(0x8000, i32::from((self.reg[0] & mask) | outer));
        self.pages
            .set_prg8(0xA000, i32::from((self.reg[1] & mask) | outer));
        self.pages
            .set_prg8(0xC000, i32::from((self.reg[2] & mask) | outer));
        self.pages.set_prg8(0xE000, i32::from(mask | outer));
        if self.pages.chr_chip_ram {
            // `UNIFchrrama` points at the CHR-RAM chip, so `Sync` skips the
            // banked mapping entirely and exposes the whole 8 KiB chip.
            self.pages.set_chr8(0);
        } else {
            self.pages.set_chr2(0x0000, i32::from(self.creg[0]));
            self.pages.set_chr2(0x0800, i32::from(self.creg[1]));
            self.pages.set_chr2(0x1000, i32::from(self.creg[6]));
            self.pages.set_chr2(0x1800, i32::from(self.creg[7]));
        }
        if (self.ex_regs[2] & 2) != 0 {
            self.pages.set_mirror_code(2 + (self.ex_regs[2] & 1));
        } else {
            self.pages.set_mirror_code((self.ex_regs[2] & 1) ^ 1);
        }
        self.pages.apply_mirror(cart);
    }

    /// `M359WritePRG` / `M359WriteEx` / `M359WriteCHR` / `M359WriteIRQ`.
    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xF000 {
            0x8000 => {
                self.reg[usize::from(addr & 3)] = value;
                self.sync(cart);
            }
            0x9000 => {
                self.ex_regs[usize::from(addr & 3)] = value;
                self.sync(cart);
            }
            0xA000 | 0xB000 => {
                let index = usize::from(((addr >> 10) & 4) | (addr & 3));
                self.creg[index] = value;
                self.sync(cart);
            }
            0xC000 => match addr & 3 {
                0 => {
                    if self.irq_auto_enable != 0 {
                        self.irq_a = 0;
                    }
                    self.irq_count16 =
                        ((self.irq_count16 as u16 & 0xFF00) | u16::from(value)) as i16;
                    self.irq_reload = 1;
                    self.irq = false;
                }
                1 => {
                    if self.irq_auto_enable != 0 {
                        self.irq_a = 1;
                    }
                    self.irq_count16 =
                        ((self.irq_count16 as u16 & 0x00FF) | (u16::from(value) << 8)) as i16;
                    self.irq_latch = value;
                    self.irq = false;
                }
                2 => {
                    self.irq_a = value & 1;
                    self.irq_pa12 = (value & 2) >> 1;
                    self.irq_auto_enable = (value & 4) >> 2;
                    self.irq = false;
                }
                _ => {
                    self.irq_a = value & 1;
                    self.irq = false;
                }
            },
            _ => {}
        }
    }
}

impl Mapper for Mapper540 {
    crate::mappers::common::fds_regs::fds_audio!();

    fn irq_line(&self) -> bool {
        self.irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.clear_state();
        self.pages.mirror = cart.mirroring;
        self.pages.mirror_code = code_from_mirroring(cart.mirroring);
        self.pages.chr_writable = self.pages.chr_chip_ram;
        self.fds = FdsRegs::power_on();
        self.sync(cart);
    }

    // `540` (`359.c`) registers no `info->Reset`: every register survives.
    fn reset(&mut self, _cart: &mut CartData) {
        self.pages.chr_writable = self.pages.chr_chip_ram;
    }

    fn clear_irq_line(&mut self) {
        self.irq = false;
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.fds.read(addr, ctx.open_bus);
        }
        self.pages.read_prg(cart, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr < 0x6000 {
            return self.fds.read(addr, ctx.open_bus);
        }
        self.pages.read_prg(cart, addr)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        if addr < 0x6000 {
            self.fds.write(addr, val);
            return;
        }
        if addr >= 0x8000 {
            self.write_reg(cart, addr, val);
        }
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.fds.read(addr, ctx.open_bus)
    }

    fn cpu_write_exp(&mut self, _cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        self.fds.write(addr, val);
    }

    fn cpu_read_wram(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.pages.read_prg(cart, addr)
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if self.irq_pa12 == 0 && self.irq_a != 0 && self.irq_count16 != 0 {
            self.irq_count16 = self.irq_count16.wrapping_sub(1);
            if self.irq_count16 <= 0 {
                self.irq = true;
            }
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.pages.read_chr(cart, addr)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &PpuBusCtx) {
        self.pages.write_chr(cart, addr, val);
    }

    fn ppu_clock(&mut self, _cart: &mut CartData, _addr_bus: u16, ctx: &PpuBusCtx) {
        // `M359IRQHook`.
        if ctx.dot != HBLANK_DOT {
            return;
        }
        if self.irq_pa12 != 0 {
            if self.irq_count8 == 0 || self.irq_reload != 0 {
                self.irq_count8 = self.irq_latch;
                self.irq_reload = 0;
            } else {
                self.irq_count8 -= 1;
            }
            if self.irq_count8 == 0 && self.irq_a != 0 {
                self.irq = true;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        self.pages.save(w, false);
        w.write_bytes(&self.reg);
        w.write_bytes(&self.ex_regs);
        w.write_bytes(&self.creg);
        w.write_u8(self.irq_a);
        w.write_u8(self.irq_latch);
        w.write_u8(self.irq_reload);
        w.write_u8(self.irq_pa12);
        w.write_u8(self.irq_auto_enable);
        w.write_u8(self.irq_count8);
        w.write_i16(self.irq_count16);
        w.write_bool(self.irq);
        self.fds.save(w);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.pages.load(cart, r, false)?;
        r.read_into(&mut self.reg)?;
        r.read_into(&mut self.ex_regs)?;
        r.read_into(&mut self.creg)?;
        self.irq_a = r.read_u8()?;
        self.irq_latch = r.read_u8()?;
        self.irq_reload = r.read_u8()?;
        self.irq_pa12 = r.read_u8()?;
        self.irq_auto_enable = r.read_u8()?;
        self.irq_count8 = r.read_u8()?;
        self.irq_count16 = r.read_i16()?;
        self.irq = r.read_bool()?;
        self.fds.load(r)?;
        Ok(())
    }
}
