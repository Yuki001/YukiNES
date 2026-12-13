//! iNES mapper 105: NES-EVENT (Nintendo World Championships) — an MMC1
//! variant with the NWC watchdog timer and PRG/CHR hooks.
//!
//! Split out of
//! `mappers/misc1.rs` with unchanged behaviour and save-state layout.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

/// The NWC watchdog base count (`nwcdip` with `cspecial = 0`).
const NWC_DIP: u32 = 0x2000_0000;

/// Mapper 105.
pub struct Mapper105 {
    dregs: [u8; 4],
    buffer: u8,
    buffer_shift: u8,
    chr: [u8; 2],
    prg16: [i32; 2],
    prg32_bank: i32,
    nwc_rec: u8,
    nwc_irq_count: u32,
    irq_asserted: bool,
}

impl Mapper105 {
    /// Creates the board.
    pub fn new(cart: &mut CartData) -> Mapper105 {
        let mut board = Mapper105 {
            dregs: [0x0C, 0, 0, 0], // MMC1CMReset
            buffer: 0,
            buffer_shift: 0,
            chr: [0; 2],
            prg16: [0; 2],
            prg32_bank: 0,
            nwc_rec: 0,
            nwc_irq_count: 0,
            irq_asserted: false,
        };
        board.chr_sync();
        board.prg_sync();
        board.update_mirroring(cart);
        board
    }

    fn update_mirroring(&self, cart: &mut CartData) {
        cart.mirroring = match self.dregs[0] & 3 {
            0 => Mirroring::SingleLow,
            1 => Mirroring::SingleHigh,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        };
    }

    // MMC1CHR with MMC1CHRHook4 = NWCCHRHook.
    fn chr_sync(&mut self) {
        if (self.dregs[0] & 0x10) != 0 {
            self.nwc_chr_hook(0, self.dregs[1]);
            self.nwc_chr_hook(1, self.dregs[2]);
        } else {
            self.nwc_chr_hook(0, self.dregs[1] & 0xFE);
            self.nwc_chr_hook(1, self.dregs[1] | 1);
        }
    }

    fn nwc_chr_hook(&mut self, slot: usize, v: u8) {
        if (v & 0x10) != 0 {
            // IRQ acknowledge / timer reset
            self.nwc_irq_count = 0;
            self.irq_asserted = false;
        }
        self.nwc_rec = v;
        self.chr[slot] = v;
        if (v & 0x08) != 0 {
            self.prg_sync(); // MMC1 16 KiB modes (into banks 8-15)
        } else {
            self.prg32_bank = i32::from((v >> 1) & 3);
        }
    }

    // MMC1PRG with MMC1PRGHook16 = NWCPRGHook.
    fn prg_sync(&mut self) {
        let offs = i32::from(self.dregs[1] & 0x10);
        if (self.nwc_rec & 0x08) == 0 {
            self.prg32_bank = i32::from((self.nwc_rec >> 1) & 3);
            return;
        }
        let prg = i32::from(self.dregs[3]);
        match self.dregs[0] & 0xC {
            0xC => {
                self.prg16[0] = 8 | ((prg + offs) & 7);
                self.prg16[1] = 8 | ((0xF + offs) & 7);
            }
            0x8 => {
                self.prg16[1] = 8 | ((prg + offs) & 7);
                self.prg16[0] = 8 | (offs & 7);
            }
            _ => {
                self.prg16[0] = 8 | (((prg & !1) + offs) & 7);
                self.prg16[1] = 8 | (((prg & !1) + offs + 1) & 7);
            }
        }
    }
}

impl Mapper for Mapper105 {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(cart);
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn irq_line(&self) -> bool {
        self.irq_asserted
    }

    // MMC1WRAMEnabled
    fn wram_enabled(&self) -> bool {
        (self.dregs[3] & 0x10) == 0
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.nwc_rec & 0x08) != 0 {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let bank = if addr < 0xC000 {
                self.prg16[0]
            } else {
                self.prg16[1]
            };
            return cart
                .prg
                .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg32_bank.rem_euclid(banks32) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if (self.nwc_rec & 0x08) != 0 {
            let banks = i32::max(1, cart.prg.len() as i32 / 16384);
            let bank = if addr < 0xC000 {
                self.prg16[0]
            } else {
                self.prg16[1]
            };
            return cart
                .prg
                .get((bank.rem_euclid(banks) * 16384) as usize | usize::from(addr & 0x3FFF))
                .copied()
                .unwrap_or(0);
        }
        let banks32 = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg32_bank.rem_euclid(banks32) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if (value & 0x80) != 0 {
            self.dregs[0] |= 0x0C;
            self.buffer = 0;
            self.buffer_shift = 0;
            self.prg_sync();
            return;
        }

        self.buffer |= (value & 1) << self.buffer_shift;
        self.buffer_shift += 1;
        if self.buffer_shift != 5 {
            return;
        }
        self.buffer_shift = 0;

        let n = usize::from((addr >> 13) - 4); // $8000-$FFFF -> 0..3
        self.dregs[n] = self.buffer;
        self.buffer = 0;
        match n {
            0 => {
                self.update_mirroring(cart);
                self.chr_sync();
                self.prg_sync();
            }
            1 => {
                self.chr_sync();
                self.prg_sync();
            }
            2 => self.chr_sync(),
            _ => self.prg_sync(),
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 4096);
        let bank = if addr < 0x1000 {
            i32::from(self.chr[0])
        } else {
            i32::from(self.chr[1])
        };
        cart.chr
            .get((bank.rem_euclid(banks) * 4096) as usize | usize::from(addr & 0xFFF))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if cart.chr_is_ram {
            let index = usize::from(addr & 0x1FFF);
            if index < cart.chr.len() {
                cart.chr[index] = value;
            }
        }
    }

    // NWCIRQHook via MapIRQHook; the counter advances once per CPU cycle.
    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        if (self.nwc_rec & 0x10) != 0 {
            return;
        }
        self.nwc_irq_count = self.nwc_irq_count.saturating_add(1);
        if self.nwc_irq_count >= NWC_DIP {
            self.nwc_irq_count = 0;
            self.irq_asserted = true;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.dregs);
        w.write_u8(self.buffer);
        w.write_u8(self.buffer_shift);
        w.write_u32(self.nwc_irq_count);
        w.write_bool(self.irq_asserted);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.dregs)?;
        self.buffer = r.read_u8()?;
        self.buffer_shift = r.read_u8()?;
        // Rebuild the two CHR outputs first. Their write strobes can
        // acknowledge the timer, which must not alter a restored count.
        self.chr_sync();
        self.nwc_irq_count = r.read_u32()?;
        self.irq_asserted = r.read_bool()?;
        self.prg_sync();
        self.update_mirroring(cart);
        Ok(())
    }
}
