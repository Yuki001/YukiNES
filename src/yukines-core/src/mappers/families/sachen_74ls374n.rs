//! Sachen S74LS374N — mappers 150 (SA-015/SA-630) and 243 (SA-020A).
//!
//!
//! The `setmirrorw(0,1,1,1)` mode is not representable by the standard
//! [`Mirroring`] enum, so the family manages its own 2 KiB nametable RAM
//! through [`Mapper::handles_nametables`].

use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

fn nt_mirroring(page: [i32; 4], cart: &mut CartData) {
    cart.mirroring = if page == [0, 0, 1, 1] {
        Mirroring::Horizontal
    } else if page == [0, 1, 0, 1] {
        Mirroring::Vertical
    } else if page == [0, 0, 0, 0] {
        Mirroring::SingleLow
    } else {
        Mirroring::SingleHigh
    };
}

/// Mappers 150 and 243.
pub struct Mapper74Ls374n {
    is150: bool,
    cmd: u8,
    dip: u8,
    latch: [u8; 8],
    nt_ram: Vec<u8>,
    nt_page: [i32; 4],
    prg_bank32: i32,
    chr_bank8: i32,
}

impl Mapper74Ls374n {
    /// Creates the board (`is150` selects mapper 150 over mapper 243).
    pub fn new(is150: bool, cart: &mut CartData) -> Mapper74Ls374n {
        let mut board = Mapper74Ls374n {
            is150,
            cmd: 0,
            dip: 0,
            latch: [0; 8],
            nt_ram: vec![0u8; 2048],
            nt_page: [0; 4],
            prg_bank32: 0,
            chr_bank8: 0,
        };
        board.sync(cart);
        board
    }

    fn sync(&mut self, cart: &mut CartData) {
        if self.is150 {
            self.chr_bank8 = i32::from(self.latch[6] & 3)
                | (i32::from(self.latch[4]) << 2 & 4)
                | (i32::from(self.latch[2]) << 3);
        } else {
            self.chr_bank8 = i32::from(self.latch[2] & 1)
                | (i32::from(self.latch[4]) << 1 & 2)
                | (i32::from(self.latch[6]) << 2);
        }

        self.prg_bank32 = i32::from(self.latch[2] & 1) | i32::from(self.latch[5]);

        let page = match (self.latch[7] >> 1) & 3 {
            0 => [0, 1, 1, 1], // setmirrorw(0, 1, 1, 1)
            1 => [0, 0, 1, 1], // MI_H
            2 => [0, 1, 0, 1], // MI_V
            _ => [0, 0, 0, 0], // MI_0
        };
        self.nt_page = page;
        nt_mirroring(page, cart);
    }

    fn write_reg(&mut self, cart: &mut CartData, addr: u16, value: u8) {
        let mut v = value;
        if (self.dip & 1) != 0 {
            v |= 4;
        }
        match addr & 0xC101 {
            0x4100 => self.cmd = v & 7,
            0x4101 => {
                self.latch[usize::from(self.cmd)] = v & 7;
                self.sync(cart);
            }
            _ => {}
        }
    }

    fn nt_index(&self, addr: u16) -> usize {
        (self.nt_page[usize::from((addr >> 10) & 3)] as usize) << 10 | usize::from(addr & 0x3FF)
    }

    fn read_reg(&self, addr: u16) -> u8 {
        // mapper 150: SetReadHandler(0x4100, 0x7FFF, S74LS374NRead); 243 is write-only
        if !self.is150 {
            return 0xFF;
        }
        if (addr & 0xC101) == 0x4101 {
            let latch = self.latch[usize::from(self.cmd)];
            if (self.dip & 1) != 0 {
                // (latch[cmd] & 3) | (X.DB & 0xFC), DB=0xFF
                return (latch & 3) | 0xFC;
            }
            // (latch[cmd] & 7) | (X.DB & 0xF8)
            return (latch & 7) | 0xF8;
        }
        0xFF
    }
}

impl Mapper for Mapper74Ls374n {
    fn power_on(&mut self, cart: &mut CartData) {
        *self = Self::new(self.is150, cart);
    }

    fn handles_nametables(&self) -> bool {
        true
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    /// Console reset behaviour.
    fn reset(&mut self, cart: &mut CartData) {
        self.dip ^= 1;
        self.latch = [0; 8];
        self.sync(cart);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg_bank32.rem_euclid(banks) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        let banks = i32::max(1, cart.prg.len() as i32 / 32768);
        cart.prg
            .get((self.prg_bank32.rem_euclid(banks) * 32768) as usize | usize::from(addr & 0x7FFF))
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write(&mut self, _cart: &mut CartData, _addr: u16, _value: u8, _ctx: &CpuBusCtx) {}

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        self.write_reg(cart, addr, value);
    }

    fn cpu_read_exp(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_reg(addr)
    }

    // handler spans $4100-$7FFF
    fn cpu_read_wram(&mut self, _cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        self.read_reg(addr)
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        let addr = addr & 0x1FFF;
        let banks = i32::max(1, cart.chr.len() as i32 / 8192);
        cart.chr
            .get((self.chr_bank8.rem_euclid(banks) * 8192) as usize | usize::from(addr))
            .copied()
            .unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = usize::from(addr & 0x1FFF);
        if cart.chr_is_ram && index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn read_nt(&mut self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram[self.nt_index(addr)]
    }

    fn peek_nt(&self, _cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        self.nt_ram[self.nt_index(addr)]
    }

    fn write_nt(&mut self, _cart: &mut CartData, addr: u16, value: u8) {
        let index = self.nt_index(addr);
        self.nt_ram[index] = value;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_u8(self.cmd);
        w.write_u8(self.dip);
        w.write_bytes(&self.latch);
        w.write_bytes(&self.nt_ram);
        for p in self.nt_page {
            w.write_i32(p);
        }
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _version: i32,
    ) -> EmuResult<()> {
        self.cmd = r.read_u8()?;
        self.dip = r.read_u8()?;
        r.read_into(&mut self.latch)?;
        r.read_into(&mut self.nt_ram)?;
        for p in &mut self.nt_page {
            *p = r.read_i32()?;
        }
        // clamp savestate value
        self.cmd &= 7;
        self.sync(cart);
        Ok(())
    }
}
