//! UM6578 extended registers and asynchronous CPU/VRAM transfer engine.
use super::{Bus, EmuResult, StateReader, StateWriter};
use crate::input::{um6578_keyboard::AtKeyboard, um6578_mouse::UmMouse};
use crate::mappers::families::um6578::{physical, Wiring};
use crate::ppu::um6578::Video;

const KEYBOARD_IRQ: u8 = 0x20;

pub(super) struct Um6578 {
    ram: [u8; 2048],
    // CPU-visible registers can be programmed while a latched transfer runs.
    dma: [u8; 8],
    active: [u8; 8],
    queued: bool,
    offset: u16,
    wait: bool,
    wiring: Wiring,
    inactive: Option<Box<Video>>,
    unlock: u8,
    chr: u8,
    mask: u8,
    dma_mode_enabled: bool,
}

impl Default for Um6578 {
    fn default() -> Self {
        Self {
            ram: [0; 2048],
            dma: [0; 8],
            active: [0; 8],
            queued: false,
            offset: 0,
            wait: false,
            wiring: Wiring::Standard,
            inactive: None,
            unlock: 0,
            chr: 0,
            mask: 0xff,
            dma_mode_enabled: true,
        }
    }
}

impl Um6578 {
    fn start_transfer(&mut self) {
        self.active = self.dma;
        self.offset = 0;
        self.wait = self.active[0] & 0x40 == 0;
        self.queued = false;
    }
}

impl Bus {
    pub(crate) fn reset_um6578(&mut self) {
        if let Some(chip) = &mut self.um6578 {
            if let Some(keyboard) = self.input.at_keyboard.as_deref_mut() {
                *keyboard = AtKeyboard::default();
            }
            if let Some(mouse) = self.input.um_mouse.as_mut() {
                **mouse = UmMouse::new(mouse.ps2);
            }
            chip.wiring = Wiring::for_cart(&self.cart.data);
            self.apu.write_register(0x4017, 0x40);
            let video = self.ppu.um6578.as_mut().or(chip.inactive.as_mut()).unwrap();
            if chip.chr != 0 {
                video.switch_bank(&mut self.cart.data.chr, chip.chr, 0);
                chip.chr = 0;
            }
            video.control = 0;
            chip.unlock = 0;
            // Explicit extended-console images boot in FC mode. Legacy
            // mapper-only images historically start with extensions active.
            let enabled = self.cart.data.console_type != 3;
            if self.ppu.um6578.is_some() != enabled {
                std::mem::swap(&mut self.ppu.um6578, &mut chip.inactive);
            }
            self.ram_mask = if enabled { 0x1fff } else { 0x7ff };
            chip.mask = 0xff;
            chip.dma_mode_enabled = true;
            chip.dma.fill(0);
            chip.active.fill(0);
            chip.queued = false;
            if chip.wiring == Wiring::Jungletac {
                chip.dma[1] = 0x20;
            }
            chip.offset = 0;
            chip.wait = false;
        }
    }

    pub(super) fn um6578_input_irq(&self) -> u8 {
        if self.ppu.um6578.is_none() {
            return 0;
        }
        let keyboard = if self.input.at_keyboard.as_ref().is_some_and(|k| k.irq) {
            KEYBOARD_IRQ
        } else {
            0
        };
        keyboard
            | self
                .input
                .um_mouse
                .as_ref()
                .filter(|m| m.irq)
                .map_or(0, |m| m.mask())
    }

    pub(super) fn read_um6578(&self, addr: u16) -> Option<u8> {
        let chip = self.um6578.as_ref()?;
        let Some(video) = self.ppu.um6578.as_ref() else {
            return (0x4020..0x6000).contains(&addr).then_some(self.open_bus);
        };
        let mapper = self.cart.data.mapper_number;
        let mouse = self.input.um_mouse.as_ref();
        let ps2 = mouse.filter(|m| m.ps2);
        let serial = mouse.filter(|m| !m.ps2);
        Some(match addr {
            0x2008 => video.control,
            0x2040..=0x207f => video.palette[usize::from(addr & 63)],
            0x2009..=0x3fff => self.open_bus,
            0x4017 if mapper == 405 && self.cart.data.submapper == 2 => {
                let pad = self.input.controller1.live_state();
                ((pad & 8) >> 1) | ((pad & 4) << 1) | ((pad & 2) << 3)
            }
            0x4020 if ps2.is_some() => ps2.unwrap().data,
            0x4022 if ps2.is_some() => ps2.unwrap().control,
            0x4023 => serial.map_or(0, |m| m.control),
            0x4024 => serial.map_or(0xff, |m| m.data),
            0x4026 if mouse.is_some() => {
                let port = self.cart.peek_cpu(addr, &self.cpu_ctx(0));
                if serial.is_some() {
                    port & 0x7f
                } else {
                    port | 9
                }
            }
            0x4200..=0x4207 | 0x4302 if mapper == 602 => self.cart.peek_cpu(addr, &self.cpu_ctx(0)),
            0x4020 => self.input.at_keyboard.as_ref().map_or(0xff, |k| k.input),
            0x4022 => self.input.at_keyboard.as_ref().map_or(0, |k| k.control),
            0x4032 => chip.mask,
            0x4033 => {
                let timer = if matches!(mapper, 405 | 600..=602) {
                    self.cart.peek_cpu(addr, &self.cpu_ctx(0))
                } else {
                    0
                };
                timer | self.um6578_input_irq()
            }
            0x4026..=0x4027 | 0x4034..=0x4036 | 0x4040..=0x4047
                if matches!(mapper, 405 | 600..=602) =>
            {
                self.cart.peek_cpu(addr, &self.cpu_ctx(0))
            }
            0x4048..=0x404f => chip.dma[usize::from(addr & 7)],
            0x5000..=0x57ff => chip.ram[usize::from(addr & 0x7ff)],
            0x5800..=0x5fff => 0xff,
            _ => return None,
        })
    }

    pub(super) fn write_um6578(&mut self, addr: u16, val: u8) -> bool {
        let chip = self.um6578.as_mut().unwrap();
        if addr == 0x4031 {
            if val == 0x76 && chip.unlock > 0 && chip.inactive.is_some() {
                self.ppu.um6578 = chip.inactive.take();
                self.ram_mask = 0x1fff;
            }
            chip.unlock = if val == 0x65 { 8 } else { 0 };
            return true;
        }
        if chip.inactive.is_some() {
            return (0x4020..0x6000).contains(&addr);
        }
        match addr {
            0x4300 if chip.wiring == Wiring::Sb2000 => {
                let bank = val & 15;
                self.ppu.um6578.as_mut().unwrap().switch_bank(
                    &mut self.cart.data.chr,
                    chip.chr,
                    bank,
                );
                chip.chr = bank;
            }
            0x4301 if chip.wiring == Wiring::Sb2000 && val == 0x55 => {
                if let Some(k) = &mut self.input.at_keyboard {
                    k.irq = false;
                }
                if let Some(m) = &mut self.input.um_mouse {
                    m.irq = false;
                }
                chip.inactive = self.ppu.um6578.take();
                chip.dma[0] = 0;
                chip.active[0] = 0;
                chip.queued = false;
                chip.mask = 0xff;
                self.ram_mask = 0x7ff;
                self.cart.cpu_write_exp(0x4032, 0xff, &self.cpu_ctx(0));
            }
            0x2008 => self.ppu.um6578.as_mut().unwrap().control = val,
            0x2040..=0x207f => {
                self.ppu.um6578.as_mut().unwrap().palette[usize::from(addr & 63)] = val
            }
            0x2009..=0x3fff => {}
            0x4016 if chip.wiring == Wiring::Abl => {
                chip.dma[1] = (chip.dma[1] & 31) | (val << 4 & 0xe0);
                return false;
            }
            // Writing the keyboard data address sets timing controls. It
            // never consumes the receive latch or sends a keyboard command.
            0x4020 => chip.dma_mode_enabled = val & 0x80 != 0,
            0x4021 => {
                if let Some(m) = self.input.um_mouse.as_mut().filter(|m| m.ps2) {
                    m.output = val;
                }
                if let Some(k) = &mut self.input.at_keyboard {
                    k.output = val;
                }
            }
            0x4023 => {
                if let Some(m) = self.input.um_mouse.as_mut().filter(|m| !m.ps2) {
                    m.set_control(val);
                }
            }
            0x4022 => {
                if let Some(m) = self.input.um_mouse.as_mut().filter(|m| m.ps2) {
                    m.set_control(val);
                }
                if let Some(k) = &mut self.input.at_keyboard {
                    k.set_control(val);
                }
            }
            0x4032 => {
                chip.mask = val;
                if let Some(m) = &mut self.input.um_mouse {
                    m.irq &= val & m.mask() == 0;
                }
                if let Some(k) = &mut self.input.at_keyboard {
                    k.irq &= val & KEYBOARD_IRQ == 0;
                }
                return false; // The timer shares the mask and acknowledge register.
            }
            0x4026 => {
                if let Some(mouse) = &mut self.input.um_mouse {
                    mouse.modem(val);
                }
                if chip.wiring == Wiring::Jungletac {
                    chip.dma[1] = (chip.dma[1] & 31) | (val >> 2 & 32);
                }
                return false;
            }
            0x4048 => {
                chip.dma[0] = val & if chip.dma_mode_enabled { 0xe0 } else { 0x80 };
                chip.queued = chip.dma[0] & 0x80 != 0 && chip.active[0] & 0x80 != 0;
                if !chip.queued {
                    chip.start_transfer();
                }
            }
            0x4049 => chip.dma[1] = (chip.dma[1] & 0xe0) | (val & 31),
            0x404a..=0x404e => chip.dma[usize::from(addr & 7)] = val,
            0x404f => chip.dma[7] = val & 0x7f,
            0x5000..=0x57ff => chip.ram[usize::from(addr & 0x7ff)] = val,
            _ => return false,
        }
        true
    }

    // VRAM writes pause during active display and resume in VBlank.
    fn um6578_dma_ready(&self, control: u8) -> bool {
        control & 0x80 != 0
            && (control & 0x20 != 0
                || !self.ppu.render_enabled()
                || (self.ppu.scanline >= self.ppu.vblank_scanline()
                    && !self.ppu.is_pre_render_line()))
    }

    // Apply back pressure only when the next start has already been issued.
    // Polling $4048 and waiting for VBlank must still work during a transfer.
    pub(crate) fn um6578_dma_stalled(&self) -> bool {
        self.um6578.as_ref().is_some_and(|chip| chip.queued)
    }

    pub(super) fn tick_um6578(&mut self) {
        let chip = self.um6578.as_mut().unwrap();
        chip.unlock = chip.unlock.saturating_sub(1);
        if chip.inactive.is_some() {
            return;
        }
        if let Some(mouse) = &mut self.input.um_mouse {
            if mouse.tick(self.machine) && chip.mask & mouse.mask() == 0 {
                mouse.irq = true;
            }
        }
        if let Some(keyboard) = &mut self.input.at_keyboard {
            if keyboard.tick(self.machine) && chip.mask & KEYBOARD_IRQ == 0 {
                keyboard.irq = true;
            }
        }
        let [control, page, sl, sh, dl, dh, ll, lh] = chip.active;
        if !self.um6578_dma_ready(control) {
            return;
        }
        let chip = self.um6578.as_mut().unwrap();
        if chip.wait {
            chip.wait = false;
            return;
        }
        let src = u16::from_le_bytes([sl, sh]).wrapping_add(chip.offset);
        let dst = u16::from_le_bytes([dl, dh]).wrapping_add(chip.offset);
        if chip.offset >= u16::from_le_bytes([ll, lh]) {
            if chip.queued {
                chip.start_transfer();
            } else {
                chip.active[0] &= 0x7f;
                chip.dma[0] &= 0x7f;
            }
        } else {
            chip.offset += 1;
            chip.wait = control & 0x40 == 0;
        }
        let value = if src >= 0x8000 && !self.cart.data.prg.is_empty() {
            let index = usize::from(page) * 0x8000 + usize::from(src & 0x7fff);
            physical(&self.cart.data, index)
        } else {
            self.dma_cpu_read(src, 0)
        };
        if control & 0x20 == 0 {
            self.ppu.um6578.as_mut().unwrap().write(dst, value);
        } else if !(0x4048..=0x404f).contains(&dst) {
            self.cpu_write(dst, value, 0);
        }
    }

    pub(crate) fn save_um6578(&self, w: &mut StateWriter) {
        if let Some(chip) = &self.um6578 {
            w.write_bytes(b"UM78");
            w.write_bytes(&self.ram[0x800..]);
            w.write_bytes(&chip.ram);
            w.write_bytes(&chip.dma);
            w.write_u16(chip.offset);
            w.write_bool(chip.wait);
            self.ppu
                .um6578
                .as_ref()
                .or(chip.inactive.as_ref())
                .unwrap()
                .save(w);
            w.write_bytes(b"UIO1");
            w.write_u8(chip.mask);
            w.write_bool(chip.dma_mode_enabled);
            if let Some(k) = &self.input.at_keyboard {
                k.save(w);
            }
            if let Some(m) = &self.input.um_mouse {
                m.save(w);
            }
            w.write_bytes(b"UMD1");
            w.write_bool(chip.inactive.is_some());
            w.write_bytes(&[chip.unlock, chip.chr]);
            w.write_bytes(&chip.active);
            w.write_bool(chip.queued);
        }
    }
    pub(crate) fn load_um6578(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let ctx = self.cpu_ctx(0);
        if let Some(chip) = &mut self.um6578 {
            if !r.consume_prefix(b"UM78") {
                return Err(crate::EmuError::corrupt_state("Missing UM6578 state."));
            }
            r.read_into(&mut self.ram[0x800..])?;
            r.read_into(&mut chip.ram)?;
            r.read_into(&mut chip.dma)?;
            chip.offset = r.read_u16()?;
            chip.wait = r.read_bool()?;
            self.ppu
                .um6578
                .as_mut()
                .or(chip.inactive.as_mut())
                .unwrap()
                .load(r)?;
            if r.consume_prefix(b"UIO1") {
                chip.mask = r.read_u8()?;
                chip.dma_mode_enabled = r.read_bool()?;
                self.input.at_keyboard = if r.consume_prefix(b"ATKB") {
                    Some(Box::new(AtKeyboard::load(r)?))
                } else {
                    None
                };
            } else {
                chip.dma_mode_enabled = true;
                // Older images saved the shared mask only on the board.
                chip.mask = if self.cart.data.mapper_number == 405 {
                    self.cart.peek_cpu(0x4032, &ctx)
                } else {
                    0xff
                };
                if let Some(k) = self.input.at_keyboard.as_deref_mut() {
                    *k = AtKeyboard::default();
                }
            }
            self.input.um_mouse = if r.consume_prefix(b"UMSE") {
                Some(Box::new(UmMouse::load(r)?))
            } else {
                self.input
                    .at_keyboard
                    .as_ref()
                    .map(|_| Box::new(UmMouse::new(false)))
            };
            if self
                .input
                .um_mouse
                .as_ref()
                .is_some_and(|m| m.ps2 == self.input.at_keyboard.is_some())
            {
                return Err(crate::EmuError::corrupt_state(
                    "Inconsistent UM6578 input configuration.",
                ));
            }
            let inactive = if r.consume_prefix(b"UMD1") {
                let inactive = r.read_bool()?;
                chip.unlock = r.read_u8()?;
                chip.chr = r.read_u8()?;
                r.read_into(&mut chip.active)?;
                chip.queued = r.read_bool()?;
                if (chip.queued && (inactive || chip.active[0] & chip.dma[0] & 0x80 == 0))
                    || chip.unlock > 8
                    || chip.chr > 15
                    || (chip.chr != 0 && chip.wiring != Wiring::Sb2000)
                {
                    return Err(crate::EmuError::corrupt_state("Invalid UM6578 mode."));
                }
                inactive
            } else {
                chip.unlock = 0;
                chip.chr = 0;
                chip.active = chip.dma;
                chip.queued = false;
                false
            };
            if inactive != chip.inactive.is_some() {
                std::mem::swap(&mut chip.inactive, &mut self.ppu.um6578);
            }
            self.ram_mask = if inactive { 0x7ff } else { 0x1fff };
        }
        Ok(())
    }
}
