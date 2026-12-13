//! BlazePro FDS conversion. The FPGA exposes a menu or a RAM/BIOS window,
//! and streams disk bytes from the last 32 KiB of each 256 KiB PRG block.
use crate::error::EmuResult;
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};

const IDLE_CYCLES: u32 = 1_789_772 * 3;
const CHANGE_DELAY: u32 = 50_000;

#[derive(Default)]
pub struct Mapper469 {
    mode: u8,
    bank: u8,
    disk: u8,
    pointer: u16,
    control: u8,
    data_phase: u16,
    data_irq: bool,
    timer: u16,
    reload: u16,
    enabled: bool,
    repeat: bool,
    timer_irq: bool,
    idle: u32,
    delay: u32,
    change: u8,
}

impl Mapper469 {
    fn fds(&self) -> bool {
        self.mode >> 4 == 4
    }

    fn mirror(&self, cart: &mut CartData) {
        cart.mirroring = if self.fds() && self.control & 8 == 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
    }

    fn poll_disk(&mut self) -> u8 {
        // A long pause between polls starts a simulated eject/flip/insert.
        if self.delay == 0 {
            match self.change {
                0 if self.idle >= IDLE_CYCLES => {
                    self.change = 1;
                    self.delay = CHANGE_DELAY;
                }
                1 => {
                    self.change = 2;
                    self.delay = CHANGE_DELAY;
                }
                2 => {
                    self.disk ^= 1;
                    self.change = 0;
                }
                _ => {}
            }
        }
        self.idle = 0;
        if self.change == 2 {
            5
        } else {
            0
        }
    }
}

impl Mapper for Mapper469 {
    fn power_on(&mut self, cart: &mut CartData) {
        if cart.wram.len() < 32768 {
            cart.resize_wram_from_header(32768);
        }
        self.reset(cart);
    }

    fn reset(&mut self, cart: &mut CartData) {
        *self = Self {
            bank: 0xff,
            ..Self::default()
        };
        self.mirror(cart);
    }

    fn has_exp_reads(&self) -> bool {
        true
    }
    fn wram_enabled(&self) -> bool {
        false
    }
    fn wants_cpu_tick(&self) -> bool {
        true
    }
    fn irq_line(&self) -> bool {
        self.timer_irq || (self.control & 0x80 != 0 && self.data_irq)
    }

    fn cpu_tick(&mut self, _: &mut CartData, _: &CpuBusCtx) {
        if self.enabled {
            if self.timer == 0 {
                self.timer_irq = true;
                self.enabled = self.repeat;
                self.timer = self.reload;
            } else {
                self.timer -= 1;
            }
        }
        self.data_phase += 3;
        if self.data_phase >= 448 {
            self.data_phase -= 448;
            self.data_irq = true;
        }
        self.idle = self.idle.saturating_add(1);
        self.delay = self.delay.saturating_sub(1);
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x5030 => {
                if self.timer_irq {
                    1
                } else {
                    u8::from(self.data_irq) << 1
                }
            }
            0x5032 => {
                // A poll transitions to the ejected phase when delay expires.
                if (self.change == 1 && self.delay == 0)
                    || (self.change == 2 && self.delay != 0)
                {
                    5
                } else {
                    0
                }
            }
            0x5103 => {
                let block =
                    i32::from(self.disk.wrapping_sub(2)) * 2 + i32::from(self.pointer >> 15);
                cart.read_prg_bank(block * 8 + 7, 32768, usize::from(self.pointer))
            }
            _ => ctx.open_bus,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x5032 {
            return self.poll_disk();
        }
        let value = self.peek_cpu_exp(cart, addr, ctx);
        if addr == 0x5030 {
            self.data_irq = false;
            self.timer_irq = false;
        }
        value
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        match addr {
            0x5020 => self.reload = (self.reload & 0xff00) | u16::from(value),
            0x5021 => self.reload = (self.reload & 0xff) | (u16::from(value) << 8),
            0x5022 => {
                self.repeat = value & 1 != 0;
                self.enabled = value & 2 != 0;
                if self.enabled {
                    self.timer = self.reload;
                } else {
                    self.timer_irq = false;
                }
            }
            0x5025 => {
                self.control = value;
                self.data_phase = 0;
                self.mirror(cart);
            }
            0x5100 => {
                self.pointer = 0xfffb;
                self.idle = 0;
            }
            0x5102 => {
                self.pointer = self.pointer.wrapping_add(1);
                self.data_irq = false;
            }
            0x5110 => {
                self.disk = value;
                self.idle = 0;
            }
            0x5700 => {
                self.mode = value;
                self.mirror(cart);
            }
            0x5701 => self.bank = value,
            _ => {}
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }
    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, value: u8, ctx: &CpuBusCtx) {
        self.cpu_write(cart, addr, value, ctx);
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        self.peek_cpu(cart, addr, ctx)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        match addr {
            0x6000..=0xdfff if self.fds() => cart.wram[usize::from(addr - 0x6000)],
            0xe000..=0xffff if self.fds() => {
                cart.read_prg_bank(i32::from(self.bank) * 32 + 7, 8192, usize::from(addr))
            }
            0x8000..=0xffff => cart.read_prg_bank(i32::from(self.bank), 32768, usize::from(addr)),
            _ => ctx.open_bus,
        }
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &CpuBusCtx) {
        if self.fds() && (0x6000..=0xdfff).contains(&addr) {
            cart.wram[usize::from(addr - 0x6000)] = value;
        }
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _: &PpuBusCtx) -> u8 {
        cart.read_chr_bank(0, 8192, usize::from(addr))
    }
    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _: &PpuBusCtx) {
        cart.write_chr_bank(0, 8192, usize::from(addr), value);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&[self.mode, self.bank, self.disk, self.control, self.change]);
        w.write_u16(self.pointer);
        w.write_u16(self.data_phase);
        w.write_bool(self.data_irq);
        w.write_u16(self.timer);
        w.write_u16(self.reload);
        w.write_bool(self.enabled);
        w.write_bool(self.repeat);
        w.write_bool(self.timer_irq);
        w.write_u32(self.idle);
        w.write_u32(self.delay);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        _: i32,
    ) -> EmuResult<()> {
        self.mode = r.read_u8()?;
        self.bank = r.read_u8()?;
        self.disk = r.read_u8()?;
        self.control = r.read_u8()?;
        self.change = r.read_u8()?;
        self.pointer = r.read_u16()?;
        self.data_phase = r.read_u16()?;
        self.data_irq = r.read_bool()?;
        self.timer = r.read_u16()?;
        self.reload = r.read_u16()?;
        self.enabled = r.read_bool()?;
        self.repeat = r.read_bool()?;
        self.timer_irq = r.read_bool()?;
        self.idle = r.read_u32()?;
        self.delay = r.read_u32()?;
        if self.change > 2 || self.data_phase >= 448 {
            return Err(crate::error::EmuError::corrupt_state(
                "Invalid BlazePro disk phase.",
            ));
        }
        self.mirror(cart);
        Ok(())
    }
}
