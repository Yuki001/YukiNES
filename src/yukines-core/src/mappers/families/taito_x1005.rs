//! Taito X1-005 family — mappers 80, 95 and 207.
//!
//! Mapper 95 uses the
//! `$8000`/`$8001` command interface; 80 and 207 expose their registers at
//! `$7EF0-$7EFF`. Mappers 95/207 track extended single-screen mirroring per CHR
//! page fetch.

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn prg8(cart: &CartData, bank: i32, addr: u16) -> u8 {
    let banks = i32::max(1, cart.prg.len() as i32 / 8192);
    let b = bank.rem_euclid(banks);
    cart.prg
        .get((b * 8192) as usize | usize::from(addr & 0x1FFF))
        .copied()
        .unwrap_or(0)
}

/// Which X1-005 flavour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum X1005Kind {
    /// Mapper 80: registers at `$7EF0-$7EFF` plus 128 bytes of mirrored WRAM.
    M80,
    /// Mapper 95: `$8000/$8001` command interface, extended mirroring.
    M95,
    /// Mapper 207: `$7EF0-$7EFF` registers, extended mirroring, no WRAM.
    M207,
}

/// Mappers 80, 95 and 207.
pub struct MapperX1005 {
    kind: X1005Kind,
    preg: [u8; 3],
    creg: [u8; 6],
    mcache: [u8; 8], // per-CHR-page mirror bits
    mirr: u8,
    last_ppu: i32,
    last_mirr: i32,
    cmd: u8,
    wram: Vec<u8>,
    wram_enable: u8,
}

impl MapperX1005 {
    /// Creates the board.
    pub fn new(kind: X1005Kind, cart: &mut CartData) -> MapperX1005 {
        let mut board = MapperX1005 {
            kind,
            preg: [0; 3],
            creg: [0; 6],
            mcache: [0; 8],
            mirr: 0,
            last_ppu: 0,
            last_mirr: -1,
            cmd: 0,
            wram: vec![0u8; 256],
            wram_enable: 0xFF, // M80Power power-on value
        };
        if kind == X1005Kind::M95 {
            board.preg[2] = 0xFE; // ~1 (M95Power)
        }
        board.update_mirror(cart);
        board
    }

    fn is_ex_mirr(&self) -> bool {
        matches!(self.kind, X1005Kind::M95 | X1005Kind::M207)
    }

    fn update_mirror(&mut self, cart: &mut CartData) {
        if self.is_ex_mirr() {
            // setmirror(MI_0 + mcache[lastppu])
            let cur = self.mcache[self.last_ppu as usize];
            cart.mirroring = if cur != 0 {
                Mirroring::SingleHigh
            } else {
                Mirroring::SingleLow
            };
            self.last_mirr = i32::from(cur);
        } else {
            cart.mirroring = if (self.mirr & 1) != 0 {
                Mirroring::Vertical
            } else {
                Mirroring::Horizontal
            };
        }
    }

    /// M80Write: register interface at `$7EF0-$7EFF`.
    fn write_x1005(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr {
            0x7EF0 => {
                self.creg[0] = value;
                self.mcache[0] = value >> 7;
                self.mcache[1] = value >> 7;
                self.update_mirror(cart);
            }
            0x7EF1 => {
                self.creg[1] = value;
                self.mcache[2] = value >> 7;
                self.mcache[3] = value >> 7;
                self.update_mirror(cart);
            }
            0x7EF2 => {
                self.creg[2] = value;
                self.mcache[4] = value >> 7;
                self.update_mirror(cart);
            }
            0x7EF3 => {
                self.creg[3] = value;
                self.mcache[5] = value >> 7;
                self.update_mirror(cart);
            }
            0x7EF4 => {
                self.creg[4] = value;
                self.mcache[6] = value >> 7;
                self.update_mirror(cart);
            }
            0x7EF5 => {
                self.creg[5] = value;
                self.mcache[7] = value >> 7;
                self.update_mirror(cart);
            }
            0x7EF6 => {
                self.mirr = value & 1;
                self.update_mirror(cart);
            }
            0x7EF8 => self.wram_enable = value,
            0x7EFA | 0x7EFB => self.preg[0] = value,
            0x7EFC | 0x7EFD => self.preg[1] = value,
            0x7EFE | 0x7EFF => self.preg[2] = value,
            _ => {}
        }
    }

    /// M95Write: `$8000` command / `$8001` data.
    fn write_95(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        match addr & 0xF001 {
            0x8000 => self.cmd = value,
            0x8001 => {
                match self.cmd & 0x07 {
                    0 => {
                        self.creg[0] = value & 0x1F;
                        self.mcache[0] = (value >> 5) & 1;
                        self.mcache[1] = (value >> 5) & 1;
                    }
                    1 => {
                        self.creg[1] = value & 0x1F;
                        self.mcache[2] = (value >> 5) & 1;
                        self.mcache[3] = (value >> 5) & 1;
                    }
                    2 => {
                        self.creg[2] = value & 0x1F;
                        self.mcache[4] = (value >> 5) & 1;
                    }
                    3 => {
                        self.creg[3] = value & 0x1F;
                        self.mcache[5] = (value >> 5) & 1;
                    }
                    4 => {
                        self.creg[4] = value & 0x1F;
                        self.mcache[6] = (value >> 5) & 1;
                    }
                    5 => {
                        self.creg[5] = value & 0x1F;
                        self.mcache[7] = (value >> 5) & 1;
                    }
                    6 => self.preg[0] = value,
                    _ => self.preg[1] = value,
                }
                // hardware Sync() re-applies mcache[lastppu]
                self.update_mirror(cart);
            }
            _ => {}
        }
    }

    fn chr_map(&self, cart: &CartData, addr: u16) -> usize {
        let addr = addr & 0x1FFF;
        let banks2 = i32::max(1, cart.chr.len() as i32 / 2048);
        let banks1 = i32::max(1, cart.chr.len() as i32 / 1024);
        if addr < 0x0800 {
            let b = (i32::from(self.creg[0] >> 1) & 0x3F).rem_euclid(banks2);
            return (b * 2048) as usize | usize::from(addr & 0x7FF);
        }
        if addr < 0x1000 {
            let b = (i32::from(self.creg[1] >> 1) & 0x3F).rem_euclid(banks2);
            return (b * 2048) as usize | usize::from(addr & 0x7FF);
        }
        let i = 2 + usize::from((addr - 0x1000) >> 10);
        let b = i32::from(self.creg[i]).rem_euclid(banks1);
        (b * 1024) as usize | usize::from(addr & 0x3FF)
    }
}

impl Mapper for MapperX1005 {
    fn observes_ppu_bus(&self) -> bool {
        self.is_ex_mirr()
    }

    fn power_on(&mut self, cart: &mut CartData) {
        let mut fresh = Self::new(self.kind, cart);
        if self.kind == X1005Kind::M80 {
            std::mem::swap(&mut fresh.wram, &mut self.wram);
        }
        *self = fresh;
    }

    // No normal 8 KiB WRAM: the whole $6000-$7FFF range is mapper-controlled.
    fn wram_enabled(&self) -> bool {
        false
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            -1 // ~0 -> last 8 KiB
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let bank = if addr < 0xA000 {
            i32::from(self.preg[0])
        } else if addr < 0xC000 {
            i32::from(self.preg[1])
        } else if addr < 0xE000 {
            i32::from(self.preg[2])
        } else {
            -1
        };
        prg8(cart, bank, addr)
    }

    fn peek_cpu_wram(&self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if self.kind == X1005Kind::M80 && addr >= 0x7F00 && self.wram_enable == 0xA3 {
            return self.wram[usize::from(addr & 0x7F)];
        }
        0xFF
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match self.kind {
            X1005Kind::M80 => {
                if addr >= 0x7F00 {
                    if self.wram_enable == 0xA3 {
                        let index = usize::from(addr & 0x7F);
                        self.wram[index] = value;
                        // Keep both halves coherent for older 256-byte saves.
                        self.wram[index + 128] = value;
                    }
                } else if addr >= 0x7EF0 {
                    self.write_x1005(cart, addr, value);
                }
            }
            X1005Kind::M207 => {
                if (0x7EF0..=0x7EFF).contains(&addr) {
                    self.write_x1005(cart, addr, value);
                }
            }
            X1005Kind::M95 => {}
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        match self.kind {
            X1005Kind::M80 | X1005Kind::M207 => self.write_x1005(cart, addr, value),
            X1005Kind::M95 => self.write_95(cart, addr, value),
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let index = self.chr_map(cart, addr);
        cart.chr.get(index).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        if !cart.chr_is_ram {
            return;
        }
        let index = self.chr_map(cart, addr);
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    /// `MExMirrPPU`: mirroring follows the high bit of
    /// the CHR bank register of the 1 KiB page currently being fetched.
    fn ppu_clock(&mut self, cart: &mut CartData, addr_bus: u16, _ctx: &PpuBusCtx) {
        if !self.is_ex_mirr() {
            return;
        }
        if addr_bus < 0x2000 {
            self.last_ppu = i32::from(addr_bus >> 10);
            let cur = i32::from(self.mcache[self.last_ppu as usize]);
            if cur != self.last_mirr {
                cart.mirroring = if cur != 0 {
                    Mirroring::SingleHigh
                } else {
                    Mirroring::SingleLow
                };
                self.last_mirr = cur;
            }
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.preg);
        w.write_bytes(&self.creg);
        w.write_bytes(&self.mcache);
        w.write_u8(self.mirr);
        w.write_i32(self.last_ppu);
        match self.kind {
            X1005Kind::M80 => {
                w.write_bytes(&self.wram);
                w.write_u8(self.wram_enable);
            }
            X1005Kind::M95 => w.write_u8(self.cmd),
            X1005Kind::M207 => {}
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        r.read_into(&mut self.preg)?;
        r.read_into(&mut self.creg)?;
        r.read_into(&mut self.mcache)?;
        self.mirr = r.read_u8()?;
        self.last_ppu = r.read_i32()?;
        match self.kind {
            X1005Kind::M80 => {
                r.read_into(&mut self.wram)?;
                self.wram.copy_within(..128, 128);
                self.wram_enable = r.read_u8()?;
            }
            X1005Kind::M95 => self.cmd = r.read_u8()?,
            X1005Kind::M207 => {}
        }
        self.update_mirror(cart);
        Ok(())
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        // Preserve the 256-byte battery block used by earlier saves.
        if self.kind == X1005Kind::M80 {
            vec![self.wram.clone()]
        } else {
            Vec::new()
        }
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if self.kind != X1005Kind::M80 {
            return;
        }
        if let Some(block) = blocks.first() {
            let n = block.len().min(128);
            self.wram[..n].copy_from_slice(&block[..n]);
            self.wram.copy_within(..128, 128);
        }
    }
}
