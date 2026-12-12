//! Asder PC-95. The last PRG window has its low bank bit tied high.
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

// Keep the host capture bounded if no printer is attached.
const PRINT_CAPACITY: usize = 65536;

pub struct Mapper365 {
    output: [Vec<u8>; 2],
    prg: [u8; 4],
    chr: [u8; 8],
}

impl Default for Mapper365 {
    fn default() -> Self {
        Self {
            output: Default::default(),
            prg: [0xfc, 0xfd, 0xfe, 0xff],
            chr: [0; 8],
        }
    }
}

impl Mapper for Mapper365 {
    fn power_on(&mut self, _: &mut CartData) {
        *self = Self::default();
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x4902 {
            let busy = self.output.iter().any(|port| port.len() == PRINT_CAPACITY);
            return (ctx.open_bus & 0x7f) | (u8::from(busy) << 7);
        }
        if addr < 0x8000 {
            return ctx.open_bus;
        }
        let bank = self.prg[usize::from(addr >> 13 & 3)];
        cart.read_prg_bank(i32::from(bank), 8192, usize::from(addr & 0x1fff))
    }

    fn cpu_write_exp(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        // The editor writes each byte to both ports. Preserve the two streams
        // separately so the host can capture either without doubling characters.
        if matches!(addr, 0x4900 | 0x4901) {
            let port = &mut self.output[usize::from(addr & 1)];
            if port.len() < PRINT_CAPACITY {
                port.push(value);
            }
        }
    }

    fn take_printer_output(&mut self) -> Option<[Vec<u8>; 2]> {
        Some(std::mem::take(&mut self.output))
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn cpu_write(&mut self, _: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x8000..=0x9fff => {
                let slot = usize::from(addr & 3);
                self.prg[slot] = value | u8::from(slot == 3);
            }
            0xa000..=0xbfff => self.chr[usize::from(addr & 7)] = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        let bank = self.chr[usize::from(addr >> 10 & 7)];
        cart.read_chr_bank(i32::from(bank), 1024, usize::from(addr & 1023))
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        let bank = self.chr[usize::from(addr >> 10 & 7)];
        cart.write_chr_bank(i32::from(bank), 1024, usize::from(addr & 1023), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.prg);
        w.write_bytes(&self.chr);
        if self.output.iter().any(|port| !port.is_empty()) {
            w.write_bytes(b"PR95");
            for port in &self.output {
                w.write_sized_bytes(port);
            }
        }
    }

    fn load_state(&mut self, _: &mut CartData, r: &mut StateReader<'_>, _: i32) -> EmuResult<()> {
        r.read_into(&mut self.prg)?;
        self.prg[3] |= 1;
        r.read_into(&mut self.chr)?;
        self.output = Default::default();
        if r.consume_prefix(b"PR95") {
            for port in &mut self.output {
                let bytes = r.read_sized_bytes()?;
                if bytes.len() > PRINT_CAPACITY {
                    return Err(crate::error::EmuError::corrupt_state(
                        "Invalid PC-95 printer length.",
                    ));
                }
                port.extend_from_slice(bytes);
            }
        }
        Ok(())
    }
}
