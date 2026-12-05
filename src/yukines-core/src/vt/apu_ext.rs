//! OneBus four-channel extension and byte-oriented DPCM output.

use super::{dmc_periods, noise_periods, Apu, SAMPLE_BUFFER_LEN};
use crate::error::{EmuError, EmuResult};
use crate::machine::Machine;
use crate::savestate::{StateReader, StateWriter, CURRENT_STATE_VERSION};
use crate::vt::vt32_apu::Vt32Apu;

pub(super) enum ApuExtension {
    OneBus(Box<VtApuExt>),
    Vt32(Box<Vt32Apu>),
    Vt369(Vt369Audio),
}

impl ApuExtension {
    pub(super) fn onebus(&self) -> Option<&VtApuExt> {
        match self {
            Self::OneBus(apu) => Some(apu),
            _ => None,
        }
    }

    pub(super) fn onebus_mut(&mut self) -> Option<&mut VtApuExt> {
        match self {
            Self::OneBus(apu) => Some(apu),
            _ => None,
        }
    }

    pub(super) fn vt32_mut(&mut self) -> Option<&mut Vt32Apu> {
        match self {
            Self::Vt32(apu) => Some(apu),
            _ => None,
        }
    }
}

pub(super) struct VtApuExt {
    channels: Apu,
    control: u8,
    enabled_channels: u8,
    pub(super) dmc_buffer_full: bool,
    pub(super) dmc_rate: u8,
    pub(super) stereo_accum: f64,
}

impl VtApuExt {
    fn new(machine: Machine) -> Self {
        let mut channels = Apu::new();
        channels.machine = machine;
        channels.noise_period = i32::from(noise_periods(machine)[0]);
        Self {
            channels,
            control: 0,
            enabled_channels: 0,
            dmc_buffer_full: false,
            dmc_rate: 0,
            stereo_accum: 0.0,
        }
    }

    pub(super) fn clock_timers(&mut self, put_cycle: bool) {
        if self.control & 8 == 0 {
            return;
        }
        let apu = &mut self.channels;
        if !put_cycle {
            apu.clock_pulse_timer(0);
            apu.clock_pulse_timer(1);
        }
        apu.tri_period_cnt -= 1;
        if apu.tri_period_cnt <= 0 {
            apu.tri_period_cnt = apu.tri_period + 1;
            apu.clock_triangle();
        }
        apu.noise_period_cnt -= 1;
        if apu.noise_period_cnt <= 0 {
            apu.noise_period_cnt = apu.noise_period;
            apu.clock_noise();
        }
    }

    pub(super) fn quarter_frame(&mut self) {
        if self.control & 8 != 0 {
            self.channels.clock_envelope(0);
            self.channels.clock_envelope(1);
            self.channels.clock_triangle_linear();
            self.channels.clock_noise_envelope();
        }
    }

    pub(super) fn half_frame(&mut self) {
        if self.control & 8 != 0 {
            self.channels.clock_lengths_and_sweep();
        }
    }

    pub(super) fn mix(&self, dmc: i32, enable_dmc: bool, volume: i32) -> f64 {
        if self.control & 8 == 0 || (self.enabled_channels == 0 && !self.raw_pcm()) {
            return 0.0;
        }
        let apu = &self.channels;
        let pulse = f64::from(apu.pulse_output(&apu.p0) + apu.pulse_output(&apu.p1));
        let tnd = f64::from(apu.tri_output) / 8227.0 + f64::from(apu.noise_output()) / 12241.0;
        let mut output =
            95.88 * pulse / (8128.0 + 100.0 * pulse) + 159.79 * tnd / (1.0 + 100.0 * tnd);
        if self.raw_pcm() && enable_dmc {
            output += f64::from(dmc - 128) / 240.0 * f64::from(volume) / 100.0;
        }
        output * 2.0
    }

    pub(super) fn raw_pcm(&self) -> bool {
        self.control & 0x10 != 0
    }
}

impl Apu {
    pub(super) fn onebus(&self) -> Option<&VtApuExt> {
        self.extension.as_deref().and_then(ApuExtension::onebus)
    }

    pub(super) fn onebus_mut(&mut self) -> Option<&mut VtApuExt> {
        self.extension.as_deref_mut().and_then(ApuExtension::onebus_mut)
    }

    pub(super) fn vt32_mut(&mut self) -> Option<&mut Vt32Apu> {
        self.extension.as_deref_mut().and_then(ApuExtension::vt32_mut)
    }

    pub(crate) fn enable_vt32(&mut self) {
        self.extension = Some(Box::new(ApuExtension::Vt32(Box::default())));
    }

    /// Enables the VT32 sample mixer's programmable low-pass filter.
    pub fn set_vt32_pcm_low_pass(&mut self, enabled: bool) {
        if let Some(ext) = self.vt32_mut() {
            ext.low_pass = enabled;
        }
    }

    pub(crate) fn read_vt32_register(&self, addr: u16) -> Option<u8> {
        match self.extension.as_deref() {
            Some(ApuExtension::Vt32(ext)) => ext.read(addr),
            _ => None,
        }
    }

    pub(crate) fn write_vt32_register(&mut self, addr: u16, value: u8) -> bool {
        self.vt32_mut().is_some_and(|ext| ext.write(addr, value))
    }

    pub(crate) fn save_vt32_state(&self, w: &mut StateWriter) {
        if let Some(ApuExtension::Vt32(ext)) = self.extension.as_deref() {
            ext.save(w);
        }
    }

    pub(crate) fn load_vt32_state(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.vt32_mut().unwrap().load(r)
    }

    pub(crate) fn enable_onebus(&mut self) {
        self.extension = Some(Box::new(ApuExtension::OneBus(Box::new(VtApuExt::new(self.machine)))));
        self.dmc_start_addr = 0xC000;
        self.dmc_sample_len = 1;
        self.dmc_period = i32::from(dmc_periods(self.machine)[0]);
        self.dmc_period_cnt = 1;
    }

    pub(crate) fn set_onebus_region(&mut self, machine: Machine) {
        if let Some(ext) = self.onebus_mut() {
            ext.channels.machine = machine;
            ext.channels.noise_period =
                i32::from(noise_periods(machine)[ext.channels.noise_period_idx as usize]);
            self.dmc_period = i32::from(dmc_periods(machine)[usize::from(ext.dmc_rate)]);
        }
    }

    pub(crate) fn read_onebus_status(&self) -> Option<u8> {
        self.onebus()
            .map(|ext| ext.channels.status_bits(0) & 0x0F)
    }

    pub(crate) fn write_extended_register(&mut self, addr: u16, value: u8) -> bool {
        let ext = match self.extension.as_deref_mut() {
            None => return false,
            Some(ApuExtension::OneBus(ext)) => ext,
            Some(ApuExtension::Vt32(ext)) => return ext.write(addr, value),
            Some(ApuExtension::Vt369(_)) => return false,
        };
        match addr {
            0x4020..=0x402F => {
                ext.control |= 8;
                ext.channels.write_register(addr - 0x20, value);
                ext.channels.clock_len_reload_non_half();
                ext.channels.sample_halt_flags();
            }
            0x4030 => {
                ext.control = value;
                self.dmc_start_addr =
                    (self.dmc_start_addr & 0x3FFF) | (i32::from(!value & 3) << 14);
            }
            0x4031 => self.dmc_counter = i32::from(value),
            0x4035 => {
                ext.enabled_channels = value & 15;
                ext.channels.write_register(0x4015, ext.enabled_channels);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn clock_onebus_dmc(&mut self) {
        let ext = self.extension.as_deref_mut().and_then(ApuExtension::onebus_mut).unwrap();
        self.dmc_period_cnt -= 1;
        if self.dmc_period_cnt <= 0 {
            self.dmc_period_cnt = self.dmc_period;
            let raw = ext.raw_pcm();
            if self.dpcm_active {
                if raw {
                    self.dmc_counter = i32::from(self.dmc_shift_reg);
                } else {
                    let next = self.dmc_counter + (i32::from(self.dmc_shift_reg & 1) * 4 - 2);
                    if (0..=127).contains(&next) {
                        self.dmc_counter = next;
                    }
                    self.dmc_shift_reg >>= 1;
                }
            }
            self.dmc_bits_remaining -= if raw { 8 } else { 1 };
            if self.dmc_bits_remaining <= 0 {
                self.dmc_bits_remaining = 8;
                self.dpcm_active = ext.dmc_buffer_full;
                if ext.dmc_buffer_full {
                    self.dmc_shift_reg = self.dmc_sample_buffer;
                    ext.dmc_buffer_full = false;
                }
            }
        }
        if !self.put_cycle
            && !ext.dmc_buffer_full
            && self.dmc_bytes_remaining > 0
            && self.dmc_status_enabled
            && !self.dmc_dma_running
            && self.dmc_load_dma_countdown == 0
        {
            self.dmc_dma_running = true;
            self.dmc_dma_halt = true;
        }
    }

    pub(crate) fn dmc_dma_address(&self) -> u16 {
        if self.onebus().is_some() {
            self.dmc_cur_addr as u16
        } else {
            0x8000 | (self.dmc_cur_addr as u16 & 0x7FFF)
        }
    }

    pub(super) fn reset_onebus(&mut self) {
        if let Some(ext) = self.vt32_mut() {
            ext.reset_channels();
        }
        if self.onebus().is_some() {
            self.enable_onebus();
            self.dmc_dma_running = false;
            self.dmc_dma_halt = false;
            self.dmc_status_enabled = false;
            self.dmc_bytes_remaining = 0;
            self.dpcm_active = false;
            self.dmc_bits_remaining = 8;
            self.dmc_counter = 0;
        }
    }

    pub(crate) fn save_vt_state(&self, w: &mut StateWriter) {
        if let Some(ext) = self.onebus() {
            ext.channels.save_state(w);
            w.write_u8(ext.control);
            w.write_u8(ext.enabled_channels);
            w.write_bool(ext.dmc_buffer_full);
            w.write_u8(ext.dmc_rate);
            w.write_f64(ext.stereo_accum);
        }
        w.write_f64(self.accum);
        w.write_i32(self.accum_count);
        for acc in [self.acc_p0, self.acc_p1, self.acc_t, self.acc_n, self.acc_d] {
            w.write_f32(acc);
        }
        for ch in 0..2 {
            w.write_f64(self.high_pass_input[ch]);
            w.write_f64(self.high_pass_output[ch]);
            w.write_bool(self.high_pass_initialized[ch]);
        }
        w.write_u32(self.available as u32);
        let start = (self.write_pos + SAMPLE_BUFFER_LEN - self.available) % SAMPLE_BUFFER_LEN;
        for index in 0..self.available {
            w.write_i16(self.samples[(start + index) % SAMPLE_BUFFER_LEN]);
        }
        // Keep the exported size independent of how often the host drains audio.
        let unused = (SAMPLE_BUFFER_LEN - self.available) * size_of::<i16>();
        let end = w.len() + unused;
        w.as_mut_vec().resize(end, 0);
        w.write_u32(self.delay_line.len() as u32);
        w.write_u32(self.delay_pos as u32);
        for &sample in &self.delay_line {
            w.write_i16(sample);
        }
    }

    pub(crate) fn load_vt_state(
        &mut self,
        r: &mut StateReader<'_>,
        has_onebus_apu: bool,
    ) -> EmuResult<()> {
        let machine = self.machine;
        if let Some(ext) = self.onebus_mut() {
            if has_onebus_apu {
                ext.channels.load_state(r, CURRENT_STATE_VERSION)?;
                ext.control = r.read_u8()?;
                ext.enabled_channels = r.read_u8()? & 15;
                ext.dmc_buffer_full = r.read_bool()?;
                ext.dmc_rate = r.read_u8()? & 15;
                ext.stereo_accum = r.read_f64()?;
            } else {
                *ext = VtApuExt::new(machine);
            }
        }
        self.accum = r.read_f64()?;
        self.accum_count = r.read_i32()?;
        self.acc_p0 = r.read_f32()?;
        self.acc_p1 = r.read_f32()?;
        self.acc_t = r.read_f32()?;
        self.acc_n = r.read_f32()?;
        self.acc_d = r.read_f32()?;
        for ch in 0..2 {
            self.high_pass_input[ch] = r.read_f64()?;
            self.high_pass_output[ch] = r.read_f64()?;
            self.high_pass_initialized[ch] = r.read_bool()?;
        }
        let available = r.read_u32()? as usize;
        if available > SAMPLE_BUFFER_LEN {
            return Err(EmuError::corrupt_state("Invalid VT audio queue length."));
        }
        for sample in &mut self.samples[..available] {
            *sample = r.read_i16()?;
        }
        r.read_bytes((SAMPLE_BUFFER_LEN - available) * size_of::<i16>())?;
        self.available = available;
        self.write_pos = available % SAMPLE_BUFFER_LEN;
        let delay_len = r.read_u32()? as usize;
        let delay_pos = r.read_u32()? as usize;
        if delay_len > r.remaining() / 2 || delay_pos >= delay_len.max(1) {
            return Err(EmuError::corrupt_state("Invalid VT audio delay line."));
        }
        self.delay_line.clear();
        for _ in 0..delay_len {
            self.delay_line.push(r.read_i16()?);
        }
        self.delay_pos = delay_pos;
        Ok(())
    }

    pub(crate) fn reset_vt_runtime(&mut self) {
        let machine = self.machine;
        if let Some(ext) = self.onebus_mut() {
            *ext = VtApuExt::new(machine);
        }
        if let Some(ext) = self.vt32_mut() {
            *ext = Vt32Apu::default();
        }
        self.accum = 0.0;
        self.accum_count = 0;
        self.acc_p0 = 0.0;
        self.acc_p1 = 0.0;
        self.acc_t = 0.0;
        self.acc_n = 0.0;
        self.acc_d = 0.0;
        self.available = 0;
        self.write_pos = 0;
        self.high_pass_initialized = [false; 2];
        self.high_pass_input = [0.0; 2];
        self.high_pass_output = [0.0; 2];
        self.delay_line.clear();
        self.delay_pos = 0;
    }
}

#[derive(Default)]
pub(super) struct Vt369Audio {
    pub(super) dac: f64,
    pub(super) mute_base: bool,
    pub(super) stereo_accum: f64,
}

impl Apu {
    pub(crate) fn enable_vt369(&mut self) {
        self.extension = Some(Box::new(ApuExtension::Vt369(Vt369Audio::default())));
    }

    pub(super) fn vt369_audio(&mut self) -> &mut Vt369Audio {
        match self.extension.as_deref_mut() {
            Some(ApuExtension::Vt369(audio)) => audio,
            _ => unreachable!(),
        }
    }

    pub(crate) fn save_vt369_audio(&self, w: &mut StateWriter) {
        if let Some(ApuExtension::Vt369(audio)) = self.extension.as_deref() {
            w.write_f64(audio.stereo_accum);
        }
    }

    pub(crate) fn load_vt369_audio(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.enable_vt369();
        self.vt369_audio().stereo_accum = r.read_f64()?;
        Ok(())
    }

    pub(crate) fn tick_vt369(
        &mut self,
        input: &mut crate::input::InputPorts,
        cart: &mut crate::rom::Cartridge,
        machine: Machine,
        dac: f64,
        mute_base: bool,
    ) {
        let audio = self.vt369_audio();
        audio.dac = dac;
        audio.mute_base = mute_base;
        self.tick_inner::<false, false, true>(input, cart, machine);
    }

    pub(crate) fn stop_vt369_dmc(&mut self) {
        self.dmc_irq = false;
        self.dmc_bytes_remaining = 0;
        self.dmc_dma_running = false;
        self.dmc_dma_halt = false;
        self.dmc_status_enabled = false;
        self.dmc_delayed_enable = false;
        self.dmc_status_delay = 0;
        self.dmc_load_dma_countdown = 0;
        self.dpcm_active = false;
        self.implicit_abort_active = false;
        self.implicit_abort_pending = false;
    }
}
