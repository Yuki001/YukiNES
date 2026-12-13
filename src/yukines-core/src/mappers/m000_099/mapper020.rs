//! iNES mapper 20: FDS RAM adapter and disk drive.
//!
//! Famicom Disk System (FDS) disk drive controller, gap/scan scheduling,
//! register acknowledgement, and motor state machine.

use crate::audio::fds::FdsAudio;
use crate::audio::AudioChannel;
use crate::error::{EmuError, EmuResult};
use crate::mappers::{CpuBusCtx, Mapper, PpuBusCtx};
use crate::ppu::Mirroring;
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

/// FDS disk drive / RAM adapter (mapper 20).
pub struct MapperFds {
    sides: Vec<Vec<u8>>,
    fingerprint: [u8; 32],
    audio: FdsAudio,
    side: i32,
    position: i32,
    delay: i32,
    reload: u16,
    counter: u16,
    crc: u16,
    timer_enabled: bool,
    repeat: bool,
    timer_irq: bool,
    disk_irq: bool,
    disk_enabled: bool,
    sound_enabled: bool,
    motor: bool,
    reset_transfer: bool,
    read_mode: bool,
    crc_control: bool,
    ready: bool,
    irq_enabled: bool,
    end_of_head: bool,
    scanning: bool,
    gap_ended: bool,
    transferred: bool,
    previous_crc: bool,
    bad_crc: bool,
    read_data: u8,
    write_data: u8,
    external: u8,
    pending_side: i32,
    change_delay: i32,
    write_protected: bool,
    mirroring: Mirroring,
    machine: Machine,
    // Host-side FDS convenience state (saved in optional FDSA trailing block).
    manual_ejected: bool,
    auto_insert_enabled: bool,
    auto_insert_disabled_ambiguous: bool,
    // -1 until the drive scans the disk, 0 when status polling may eject it.
    auto_eject_frames: i32,
    auto_switch_frames: i32,
    auto_restart_frames: i32,
    last_4032_frame: u64,
    successive_4032_checks: u32,
    current_frame: u64,
}

impl MapperFds {
    /// Extracts the 10-byte BIOS header comparison signature (manufacturer,
    /// game name, type, revision, side, disk number, disk type, unknown) from
    /// an expanded disk-side byte stream.
    fn extract_side_header(stream: &[u8]) -> [u8; 10] {
        let mut out = [0u8; 10];
        if let Some(pos) = stream
            .windows(16)
            .position(|w| w[0] == 0x80 && w[1] == 0x01 && &w[2..16] == b"*NINTENDO-HVC*")
        {
            let start = pos + 16;
            if start + 10 <= stream.len() {
                out.copy_from_slice(&stream[start..start + 10]);
            }
        }
        out
    }

    /// Creates an FDS board from expanded sides and the image fingerprint.
    pub fn new(sides: Vec<Vec<u8>>, fingerprint: [u8; 32]) -> MapperFds {
        let mut board = MapperFds {
            sides,
            fingerprint,
            audio: FdsAudio::new(),
            side: 0,
            position: 0,
            delay: 0,
            reload: 0,
            counter: 0,
            crc: 0,
            timer_enabled: false,
            repeat: false,
            timer_irq: false,
            disk_irq: false,
            disk_enabled: false,
            sound_enabled: false,
            motor: false,
            reset_transfer: false,
            read_mode: false,
            crc_control: false,
            ready: false,
            irq_enabled: false,
            end_of_head: true,
            scanning: false,
            gap_ended: false,
            transferred: false,
            previous_crc: false,
            bad_crc: false,
            read_data: 0,
            write_data: 0,
            external: 0x80,
            pending_side: -1,
            change_delay: 0,
            write_protected: false,
            mirroring: Mirroring::Vertical,
            machine: Machine::Ntsc,
            manual_ejected: false,
            auto_insert_enabled: false,
            auto_insert_disabled_ambiguous: false,
            auto_eject_frames: -1,
            auto_switch_frames: -1,
            auto_restart_frames: -1,
            last_4032_frame: 0,
            successive_4032_checks: 0,
            current_frame: 0,
        };
        board.stop_drive();
        board
    }

    /// Number of disk sides.
    pub fn side_count(&self) -> usize {
        self.sides.len()
    }

    /// Currently inserted side (`-1` when ejected).
    pub fn current_side(&self) -> i32 {
        self.side
    }

    /// Side waiting to be inserted after a disk change.
    pub fn pending_side(&self) -> i32 {
        self.pending_side
    }

    /// Write-protect switch.
    pub fn write_protected(&self) -> bool {
        self.write_protected
    }

    /// Sets the write-protect switch.
    pub fn set_write_protected(&mut self, value: bool) {
        self.write_protected = value;
    }

    /// Updates the machine mode used for the disk-change delay.
    pub fn set_machine(&mut self, machine: Machine) {
        self.machine = machine;
    }

    fn cancel_auto_insert_timers(&mut self) {
        self.auto_eject_frames = -1;
        self.auto_switch_frames = -1;
        self.auto_restart_frames = -1;
        self.successive_4032_checks = 0;
    }

    fn eject_disk_inner(&mut self, manual: bool) {
        self.cancel_auto_insert_timers();
        self.manual_ejected = manual;
        self.pending_side = -1;
        self.change_delay = 0;
        self.side = -1;
        self.stop_drive();
    }

    /// Ejects the current disk manually (blocks auto-insert until user re-inserts).
    pub fn eject_disk(&mut self) {
        self.eject_disk_inner(true);
    }

    /// Inserts a side immediately.
    pub fn insert_disk(&mut self, side: i32) -> EmuResult<()> {
        if side < 0 || side as usize >= self.sides.len() {
            return Err(EmuError::invalid_rom("FDS side out of range."));
        }
        self.cancel_auto_insert_timers();
        self.manual_ejected = false;
        self.pending_side = -1;
        self.change_delay = 0;
        self.side = side;
        self.stop_drive();
        Ok(())
    }

    /// Lets running software observe an ejected disk before inserting another
    /// Side.
    pub fn change_disk(&mut self, side: i32) -> EmuResult<()> {
        if side < 0 || side as usize >= self.sides.len() {
            return Err(EmuError::invalid_rom("FDS side out of range."));
        }
        self.cancel_auto_insert_timers();
        self.manual_ejected = false;
        if self.side == side {
            return Ok(());
        }
        if self.pending_side >= 0 {
            self.pending_side = side;
            return Ok(());
        }
        if self.side < 0 {
            return self.insert_disk(side);
        }
        self.eject_disk_inner(false);
        self.pending_side = side;
        self.change_delay = match self.machine {
            Machine::Pal => 2660171,
            Machine::Dendy => 2837517,
            _ => 2863637,
        };
        Ok(())
    }

    fn stop_drive(&mut self) {
        self.end_of_head = true;
        self.scanning = false;
        self.gap_ended = false;
        self.transferred = false;
        self.disk_irq = false;
        self.position = 0;
        self.delay = 0;
    }

    // Games can keep the motor on with transfer reset asserted while they
    // wait for a new side. An ongoing scan must still run to completion.
    fn drive_idle(&self) -> bool {
        !self.motor || (self.reset_transfer && !self.scanning)
    }

    fn tick_inner(&mut self) {
        if self.pending_side >= 0 {
            self.change_delay -= 1;
            if self.change_delay <= 0 {
                let side = self.pending_side;
                let _ = self.insert_disk(side);
            }
        }
        // Hardware timer: test zero before decrement; reload N fires after
        // N+1 clocks.
        if self.timer_enabled {
            if self.counter == 0 {
                self.timer_irq = true;
                self.counter = self.reload;
                if !self.repeat {
                    self.timer_enabled = false;
                }
            } else {
                self.counter -= 1;
            }
        }
        if self.side < 0 || !self.motor {
            self.end_of_head = true;
            self.scanning = false;
            return;
        }
        if self.reset_transfer && !self.scanning {
            return;
        }
        if self.end_of_head {
            self.delay = 50000;
            self.end_of_head = false;
            self.position = 0;
            self.gap_ended = false;
            return;
        }
        if self.delay > 0 {
            self.delay -= 1;
            return;
        }
        if !self.scanning {
            // The BIOS polls $4032 throughout its logo animation. Only a real
            // scan starts a new interval in which a game can request ejection.
            self.successive_4032_checks = 0;
            self.auto_restart_frames = -1;
            self.auto_eject_frames = 77;
        }
        self.scanning = true;
        let side = self.side as usize;
        let mut data = self.sides[side][self.position as usize];
        let mut request = self.irq_enabled;
        if self.read_mode {
            if !self.previous_crc {
                self.crc = crate::rom::fds::crc(self.crc, data);
            }
            if !self.ready {
                self.gap_ended = false;
                self.crc = 0;
                self.bad_crc = false;
            } else if data != 0 && !self.gap_ended {
                self.gap_ended = true;
                request = false;
            }
            if self.gap_ended {
                self.transferred = true;
                self.read_data = data;
                if request {
                    self.disk_irq = true;
                }
            }
            if !self.previous_crc && self.crc_control {
                self.bad_crc = self.crc != 0;
            }
        } else {
            data = self.write_data;
            if !self.crc_control {
                self.transferred = true;
                if request {
                    self.disk_irq = true;
                }
            }
            if !self.ready {
                data = 0;
                self.crc = 0;
            }
            if !self.crc_control {
                self.crc = crate::rom::fds::crc(self.crc, data);
            } else {
                data = self.crc as u8;
                self.crc >>= 8;
            }
            if !self.write_protected {
                self.sides[side][self.position as usize] = data;
            }
            self.gap_ended = false;
            self.bad_crc = false;
        }
        self.previous_crc = self.crc_control;
        self.position += 1;
        if self.position as usize >= self.sides[side].len() {
            self.motor = false;
            if self.irq_enabled {
                self.disk_irq = true;
            }
        } else {
            self.delay = 149;
        }
    }
}

impl Mapper for MapperFds {
    fn irq_line(&self) -> bool {
        self.timer_irq || self.disk_irq
    }

    fn wants_cpu_tick(&self) -> bool {
        true
    }

    fn wants_audio_clock(&self) -> bool {
        true
    }

    fn wram_enabled(&self) -> bool {
        false
    }

    fn power_on(&mut self, cart: &mut CartData) {
        self.pending_side = -1;
        self.change_delay = 0;
        self.reload = 0;
        self.counter = 0;
        self.crc = 0;
        self.timer_enabled = false;
        self.repeat = false;
        self.timer_irq = false;
        self.disk_irq = false;
        self.disk_enabled = false;
        self.sound_enabled = false;
        self.motor = false;
        self.crc_control = false;
        self.ready = false;
        self.irq_enabled = false;
        self.previous_crc = false;
        self.bad_crc = false;
        self.reset_transfer = true;
        self.read_mode = true;
        self.external = 0x80;
        self.read_data = 0;
        self.write_data = 0;
        cart.mirroring = Mirroring::Vertical;
        self.mirroring = Mirroring::Vertical;
        self.audio = FdsAudio::new();
        self.auto_insert_disabled_ambiguous = false;
        self.cancel_auto_insert_timers();
        self.last_4032_frame = 0;
        self.current_frame = 0;
        self.stop_drive();
    }

    fn reset(&mut self, _cart: &mut CartData) {
        self.timer_enabled = false;
        self.timer_irq = false;
        self.motor = false;
        if self.side >= 0 {
            self.cancel_auto_insert_timers();
        }
        self.stop_drive();
    }

    fn cpu_read(&mut self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xE000 {
            return cart
                .wram
                .get(addr.wrapping_sub(0x6000) as usize)
                .copied()
                .unwrap_or(0);
        }
        cart.prg.get((addr & 0x1FFF) as usize).copied().unwrap_or(0)
    }

    fn peek_cpu(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        if addr < 0xE000 {
            return cart
                .wram
                .get(addr.wrapping_sub(0x6000) as usize)
                .copied()
                .unwrap_or(0);
        }
        cart.prg.get((addr & 0x1FFF) as usize).copied().unwrap_or(0)
    }

    fn cpu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if addr < 0xE000 {
            let index = addr.wrapping_sub(0x6000) as usize;
            if index < cart.wram.len() {
                cart.wram[index] = value;
            }
        }
    }

    fn peek_cpu_wram(&self, cart: &CartData, addr: u16, _ctx: &CpuBusCtx) -> u8 {
        cart.wram
            .get(addr.wrapping_sub(0x6000) as usize)
            .copied()
            .unwrap_or(0)
    }

    fn cpu_write_wram(&mut self, cart: &mut CartData, addr: u16, val: u8, _ctx: &CpuBusCtx) {
        let index = addr.wrapping_sub(0x6000) as usize;
        if index < cart.wram.len() {
            cart.wram[index] = val;
        }
    }

    fn has_exp_reads(&self) -> bool {
        true
    }

    fn peek_cpu_exp(&self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        let open = ctx.open_bus;
        if addr >= 0x4040 {
            return self.audio.read(addr, open);
        }
        match addr {
            0x4030 => {
                (open & 0x24)
                    | u8::from(self.timer_irq)
                    | (u8::from(self.transferred) << 1)
                    | (u8::from(cart.mirroring == Mirroring::Horizontal) << 3)
                    | (u8::from(self.bad_crc) << 4)
            }
            0x4031 => self.read_data,
            0x4032 => {
                (open & 0xF8)
                    | if self.side < 0 {
                        5
                    } else if self.write_protected {
                        4
                    } else {
                        0
                    }
                    | if self.side < 0 || !self.scanning {
                        2
                    } else {
                        0
                    }
            }
            0x4033 => self.external,
            _ => open,
        }
    }

    fn cpu_read_exp(&mut self, cart: &CartData, addr: u16, ctx: &CpuBusCtx) -> u8 {
        if addr == 0x4032
            && self.auto_insert_enabled
            && !self.manual_ejected
            && !self.auto_insert_disabled_ambiguous
            && self.drive_idle()
            && !self.fds_is_writing()
            && self.pending_side < 0
            && self.side >= 0
            && self.sides.len() > 1
            && self.auto_eject_frames == 0
            && self.current_frame != self.last_4032_frame
        {
            if self.current_frame.saturating_sub(self.last_4032_frame) < 100 {
                self.successive_4032_checks = self.successive_4032_checks.saturating_add(1);
            } else {
                self.successive_4032_checks = 1;
            }
            self.last_4032_frame = self.current_frame;

            if self.successive_4032_checks > 20 {
                self.last_4032_frame = 0;
                self.eject_disk_inner(false);
                self.auto_switch_frames = 77;
            }
        }
        let result = self.peek_cpu_exp(cart, addr, ctx);
        if addr == 0x4030 {
            self.timer_irq = false;
        }
        if matches!(addr, 0x4030 | 0x4031) {
            self.disk_irq = false;
            self.transferred = false;
        }
        result
    }

    fn cpu_write_exp(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &CpuBusCtx) {
        if !self.disk_enabled && (0x4024..=0x4026).contains(&addr) {
            return;
        }
        if addr >= 0x4040 {
            if self.sound_enabled {
                self.audio.write(addr, value);
            }
            return;
        }
        match addr {
            0x4020 => self.reload = (self.reload & 0xFF00) | u16::from(value),
            0x4021 => self.reload = (self.reload & 255) | (u16::from(value) << 8),
            0x4022 => {
                self.repeat = (value & 1) != 0;
                self.timer_enabled = self.disk_enabled && (value & 2) != 0;
                if self.timer_enabled {
                    self.counter = self.reload;
                } else {
                    self.timer_irq = false;
                }
            }
            0x4023 => {
                self.disk_enabled = (value & 1) != 0;
                self.sound_enabled = (value & 2) != 0;
                if !self.disk_enabled {
                    self.timer_enabled = false;
                    self.timer_irq = false;
                    self.motor = false;
                    self.stop_drive();
                }
                if !self.sound_enabled {
                    self.audio.write(0x4080, 0x80);
                    self.audio.write(0x4085, 0);
                }
            }
            0x4024 => {
                self.write_data = value;
                self.disk_irq = false;
                self.transferred = false;
            }
            0x4025 => {
                self.motor = (value & 1) != 0;
                self.reset_transfer = (value & 2) != 0;
                self.read_mode = (value & 4) != 0;
                self.crc_control = (value & 16) != 0;
                self.ready = (value & 64) != 0;
                self.irq_enabled = (value & 128) != 0;
                self.mirroring = if (value & 8) != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
                cart.mirroring = self.mirroring;
                self.disk_irq = false;
            }
            0x4026 => self.external = value,
            _ => {}
        }
    }

    fn cpu_tick(&mut self, _cart: &mut CartData, _ctx: &CpuBusCtx) {
        self.tick_inner();
    }

    fn insert_fds_disk(&mut self, side: i32) -> EmuResult<()> {
        self.insert_disk(side)
    }

    fn eject_fds_disk(&mut self) {
        self.eject_disk();
    }

    fn change_fds_disk(&mut self, side: i32) -> EmuResult<()> {
        self.change_disk(side)
    }

    fn fds_is_loading(&self) -> bool {
        (self.motor && self.side >= 0 && (self.scanning || self.delay > 0))
            || self.pending_side >= 0
            || self.auto_switch_frames > 0
    }

    fn fds_is_writing(&self) -> bool {
        self.motor && self.side >= 0 && !self.read_mode && !self.write_protected
    }

    fn fds_auto_insert(&self) -> bool {
        self.auto_insert_enabled
    }

    fn set_fds_auto_insert(&mut self, enabled: bool) {
        self.auto_insert_enabled = enabled;
        if !enabled {
            self.auto_restart_frames = -1;
            self.successive_4032_checks = 0;
        }
    }

    fn fds_observe_bios_header_check(&mut self, expected: &[u8; 10]) {
        if !self.auto_insert_enabled
            || self.manual_ejected
            || self.auto_insert_disabled_ambiguous
            || self.pending_side >= 0
            || self.fds_is_writing()
        {
            return;
        }
        let mut match_count = 0usize;
        let mut match_index = -1i32;
        for (idx, stream) in self.sides.iter().enumerate() {
            let header = Self::extract_side_header(stream);
            let matched = expected
                .iter()
                .zip(header.iter())
                .all(|(&exp, &got)| exp == 0xFF || exp == got);
            if matched {
                match_count += 1;
                match_index = if match_count > 1 { -1 } else { idx as i32 };
            }
        }
        if match_count > 1 {
            self.auto_insert_disabled_ambiguous = true;
        } else if match_index >= 0 && self.side != match_index {
            let _ = self.insert_disk(match_index);
        }
        self.cancel_auto_insert_timers();
    }

    fn fds_end_frame(&mut self, frame_count: u64) {
        self.current_frame = frame_count;
        if self.manual_ejected || self.auto_insert_disabled_ambiguous {
            return;
        }
        // Finish an in-flight insertion even when auto-insert has been turned off.
        if self.auto_switch_frames > 0 {
            self.auto_switch_frames -= 1;
            if self.auto_switch_frames == 0 {
                // Side 0 lets the BIOS resume its `$E445` header check.
                let _ = self.insert_disk(0);
                if self.auto_insert_enabled {
                    self.auto_restart_frames = 200;
                }
            }
            return;
        }
        if self.auto_eject_frames > 0 && self.drive_idle() {
            self.auto_eject_frames -= 1;
        } else if self.auto_restart_frames > 0 {
            self.auto_restart_frames -= 1;
            if self.auto_restart_frames == 0 {
                self.auto_restart_frames = -1;
                self.auto_eject_frames = 34;
            }
        }
    }

    fn fds_reset_auto_insert_runtime(&mut self) {
        self.cancel_auto_insert_timers();
        self.last_4032_frame = 0;
        self.current_frame = 0;
        self.manual_ejected = false;
        self.auto_insert_disabled_ambiguous = false;
    }

    fn save_fds_auto_state(&self, w: &mut StateWriter) {
        w.write_bool(self.manual_ejected);
        w.write_bool(self.auto_insert_disabled_ambiguous);
        w.write_i32(self.auto_eject_frames);
        w.write_i32(self.auto_switch_frames);
        w.write_i32(self.auto_restart_frames);
        w.write_i64(self.last_4032_frame as i64);
        w.write_u32(self.successive_4032_checks);
        w.write_i64(self.current_frame as i64);
    }

    fn load_fds_auto_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.manual_ejected = r.read_bool()?;
        self.auto_insert_disabled_ambiguous = r.read_bool()?;
        self.auto_eject_frames = r.read_i32()?;
        self.auto_switch_frames = r.read_i32()?;
        self.auto_restart_frames = r.read_i32()?;
        self.last_4032_frame = r.read_i64()? as u64;
        self.successive_4032_checks = r.read_u32()?;
        self.current_frame = r.read_i64()? as u64;
        Ok(())
    }

    fn set_machine_hint(&mut self, machine: Machine) {
        self.machine = machine;
    }

    fn side_count(&self) -> usize {
        self.sides.len()
    }

    fn fds_side_state(&self) -> (i32, i32) {
        (self.side, self.pending_side)
    }

    fn fds_write_protected(&self) -> bool {
        self.write_protected
    }

    fn set_fds_write_protected(&mut self, value: bool) {
        self.write_protected = value;
    }

    fn ppu_read(&mut self, cart: &CartData, addr: u16, _ctx: &PpuBusCtx) -> u8 {
        cart.chr.get((addr & 0x1FFF) as usize).copied().unwrap_or(0)
    }

    fn ppu_write(&mut self, cart: &mut CartData, addr: u16, value: u8, _ctx: &PpuBusCtx) {
        let index = (addr & 0x1FFF) as usize;
        if index < cart.chr.len() {
            cart.chr[index] = value;
        }
    }

    fn audio_clock(&mut self, _machine: Machine) {
        self.audio.clock();
    }

    fn expansion_audio_level(&self, _cart: &CartData) -> f32 {
        self.audio.output()
    }

    fn expansion_audio_channel(&self) -> AudioChannel {
        AudioChannel::Fds
    }

    fn get_battery_blocks(&self) -> Vec<Vec<u8>> {
        self.sides.clone()
    }

    fn set_battery_blocks(&mut self, blocks: &[Vec<u8>]) {
        if blocks.len() != self.sides.len()
            || blocks
                .iter()
                .zip(&self.sides)
                .any(|(b, s)| b.len() != s.len())
        {
            return;
        }
        for (dst, src) in self.sides.iter_mut().zip(blocks) {
            dst.copy_from_slice(src);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.write_bytes(&self.fingerprint);
        w.write_i32(self.side);
        w.write_i32(self.position);
        w.write_i32(self.delay);
        w.write_u16(self.reload);
        w.write_u16(self.counter);
        w.write_u16(self.crc);
        w.write_u8(self.external);
        w.write_u8(self.read_data);
        w.write_u8(self.write_data);
        for flag in [
            self.timer_enabled,
            self.repeat,
            self.timer_irq,
            self.disk_irq,
            self.disk_enabled,
            self.sound_enabled,
            self.motor,
            self.reset_transfer,
            self.read_mode,
            self.crc_control,
            self.ready,
            self.irq_enabled,
            self.end_of_head,
            self.scanning,
            self.gap_ended,
            self.transferred,
            self.previous_crc,
            self.bad_crc,
            self.write_protected,
        ] {
            w.write_bool(flag);
        }
        w.write_i32(self.mirroring_code());
        self.audio.save_state(w);
        for side in &self.sides {
            w.write_bytes(side);
        }
        w.write_i32(self.pending_side);
        w.write_i32(self.change_delay);
    }

    fn load_state(
        &mut self,
        cart: &mut CartData,
        r: &mut StateReader<'_>,
        version: i32,
    ) -> EmuResult<()> {
        let got = r.read_bytes(32)?;
        if got != self.fingerprint {
            return Err(EmuError::invalid_rom(
                "FDS state requires the same disk image and BIOS.",
            ));
        }
        self.side = r.read_i32()?;
        self.position = r.read_i32()?;
        self.delay = r.read_i32()?;
        if self.side < -1
            || (self.side >= 0 && self.side as usize >= self.sides.len())
            || self.position < 0
            || (self.side >= 0 && self.position as usize > self.sides[self.side as usize].len())
        {
            return Err(EmuError::invalid_rom("Invalid FDS drive state."));
        }
        self.reload = r.read_u16()?;
        self.counter = r.read_u16()?;
        self.crc = r.read_u16()?;
        self.external = r.read_u8()?;
        self.read_data = r.read_u8()?;
        self.write_data = r.read_u8()?;
        self.timer_enabled = r.read_bool()?;
        self.repeat = r.read_bool()?;
        self.timer_irq = r.read_bool()?;
        self.disk_irq = r.read_bool()?;
        self.disk_enabled = r.read_bool()?;
        self.sound_enabled = r.read_bool()?;
        self.motor = r.read_bool()?;
        self.reset_transfer = r.read_bool()?;
        self.read_mode = r.read_bool()?;
        self.crc_control = r.read_bool()?;
        self.ready = r.read_bool()?;
        self.irq_enabled = r.read_bool()?;
        self.end_of_head = r.read_bool()?;
        self.scanning = r.read_bool()?;
        self.gap_ended = r.read_bool()?;
        self.transferred = r.read_bool()?;
        self.previous_crc = r.read_bool()?;
        self.bad_crc = r.read_bool()?;
        self.write_protected = r.read_bool()?;
        let mirroring = r.read_i32()?;
        self.mirroring = match mirroring {
            0 => Mirroring::Horizontal,
            2 => Mirroring::SingleLow,
            3 => Mirroring::SingleHigh,
            4 => Mirroring::FourScreen,
            _ => Mirroring::Vertical,
        };
        cart.mirroring = self.mirroring;
        self.audio.load_state(r)?;
        for side in &mut self.sides {
            r.read_into(side)?;
        }
        self.pending_side = if version >= 12 { r.read_i32()? } else { -1 };
        self.change_delay = if version >= 12 { r.read_i32()? } else { 0 };
        if self.pending_side < -1
            || (self.pending_side >= 0 && self.pending_side as usize >= self.sides.len())
            || (self.pending_side >= 0 && (self.side != -1 || self.change_delay <= 0))
        {
            return Err(EmuError::invalid_rom("Invalid FDS disk-change state."));
        }
        Ok(())
    }
}

impl MapperFds {
    fn mirroring_code(&self) -> i32 {
        match self.mirroring {
            Mirroring::Horizontal => 0,
            Mirroring::Vertical => 1,
            Mirroring::SingleLow => 2,
            Mirroring::SingleHigh => 3,
            Mirroring::FourScreen => 4,
        }
    }
}
