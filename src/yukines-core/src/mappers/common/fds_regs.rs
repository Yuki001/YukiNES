//! FDS sound on cartridge conversions.
use crate::audio::fds::FdsAudio;
use crate::error::EmuResult;
use crate::savestate::{StateReader, StateWriter};

#[derive(Clone, Debug, Default)]
pub(crate) struct FdsRegs(FdsAudio);

impl FdsRegs {
    pub(crate) fn power_on() -> FdsRegs {
        let mut regs = FdsRegs::default();
        regs.write(0x4080, 0x80);
        regs.write(0x408A, 0xE8);
        regs.write(0x4082, 0x00);
        regs.write(0x4083, 0x80);
        regs.write(0x4084, 0x80);
        regs.write(0x4085, 0x00);
        regs.write(0x4086, 0x00);
        regs.write(0x4087, 0x80);
        regs.write(0x4089, 0x00);
        regs
    }

    pub(crate) fn read(&self, addr: u16, open: u8) -> u8 {
        self.0.read(addr, open)
    }
    pub(crate) fn write(&mut self, addr: u16, value: u8) {
        self.0.write(addr, value);
    }
    pub(crate) fn clock(&mut self) {
        self.0.clock();
    }
    pub(crate) fn output(&self) -> f32 {
        self.0.output()
    }

    pub(crate) fn save(&self, w: &mut StateWriter) {
        // Legacy states start with a six-bit wave sample.
        w.write_u8(0xff);
        self.0.save_state(w);
    }

    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let first = r.read_u8()?;
        if first == 0xff {
            return self.0.load_state(r);
        }
        self.restore_wave(first, r)?;
        let mut speed = [0; 2];
        let mut control = [0; 2];
        r.read_into(&mut speed)?;
        r.read_into(&mut control)?;
        let mut volume = [0; 2];
        r.read_into(&mut volume)?;
        for i in 0..2 {
            r.read_i32()?;
            let addr = 0x4080 + 4 * i as u16;
            self.write(addr, 0x80 | volume[i]);
            self.write(addr, control[i] | speed[i]);
        }
        self.write(0x4089, r.read_u8()?);
        self.write(0x408a, r.read_u8()?);
        let freq = r.read_u16()?;
        self.write(0x4082, freq as u8);
        self.write(0x4083, (freq >> 8) as u8 | r.read_u8()?);
        let modulation = r.read_u16()?;
        self.write(0x4086, modulation as u8);
        self.write(
            0x4087,
            (modulation >> 8) as u8 | (u8::from(r.read_bool()?) << 7),
        );
        self.write(0x4085, (r.read_u32()? >> 4) as u8);
        r.read_u32()?; // Old modulation position
        r.read_i32()?; // Old modulation output
        Ok(())
    }

    fn restore_wave(&mut self, first: u8, r: &mut StateReader<'_>) -> EmuResult<()> {
        *self = Self::power_on();
        self.write(0x4089, 0x80);
        self.write(0x4040, first);
        for addr in 0x4041..=0x407f {
            self.write(addr, r.read_u8()?);
        }
        Ok(())
    }

    pub(crate) fn load_wave_only(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let first = r.read_u8()?;
        if first == 0xff {
            return self.0.load_state(r);
        }
        self.restore_wave(first, r)?;
        self.write(0x4089, r.read_u8()?);
        Ok(())
    }
}

macro_rules! fds_audio {
    () => {
        fn wants_audio_clock(&self) -> bool {
            true
        }
        fn audio_clock(&mut self, _machine: $crate::machine::Machine) {
            self.fds.clock();
        }
        fn expansion_audio_level(&self, _cart: &$crate::rom::CartData) -> f32 {
            self.fds.output()
        }
        fn expansion_audio_channel(&self) -> $crate::audio::AudioChannel {
            $crate::audio::AudioChannel::Fds
        }
    };
}
pub(crate) use fds_audio;
