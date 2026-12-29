//! Optional peripheral state following the legacy machine and mapper payload.

use super::{
    BandaiHyperShot, BarcodeBattler, CityPatrolmanLightgun, ClassicController, ControllerMode,
    ExpansionPort, InputPorts, Keyboard, KeyboardState, Mouse, OekaKidsTablet, SnesController,
    StoragePort, TapeDeck, TapeStatus,
};
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const MAGIC: &[u8; 4] = b"INP1";
const STAGE2_MAGIC: &[u8; 4] = b"INP2";
const STAGE3_MAGIC: &[u8; 4] = b"INP3";

impl InputPorts {
    pub(crate) fn has_stage3_state(&self, header: u8) -> bool {
        let expansion = &self.expansion;
        !self.expansion_auto || header == 0x2b || expansion.storage.has_memory()
            || expansion.pinball.is_some()
            || expansion.classic.is_some() || expansion.barcode.is_some()
            || expansion.city_patrolman.is_some() || self.snes_pads.iter().any(Option::is_some)
    }

    pub(crate) fn save_stage3(&self, w: &mut StateWriter) {
        let expansion = &self.expansion;
        w.write_bytes(STAGE3_MAGIC);
        save(w, &expansion.classic, ClassicController::save);
        save(w, &expansion.barcode, BarcodeBattler::save);
        save(w, &expansion.city_patrolman, CityPatrolmanLightgun::save);
        expansion.storage.save(w);
        for pad in &self.snes_pads {
            save(w, pad, SnesController::save);
        }
        if let Some(device) = &expansion.pinball {
            w.write_bytes(b"PLNG");
            w.write_u8(device.phase);
            w.write_u16(device.queued_cycles);
        }
    }

    pub(crate) fn load_stage3(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        let expansion = &mut self.expansion;
        if let Some(device) = &mut expansion.pinball {
            *device = Default::default();
        }
        if !r.consume_prefix(STAGE3_MAGIC) {
            if let Some(controller) = &expansion.classic {
                expansion.classic = ClassicController::from_id(controller.device() as u8);
            }
            for pad in self.snes_pads.iter_mut().flatten() {
                let kind = pad.kind;
                *pad = SnesController::default();
                pad.kind = kind;
            }
            if let Some(barcode) = &mut expansion.barcode {
                *barcode = BarcodeBattler::default();
            }
            if let Some(gun) = &mut expansion.city_patrolman {
                *gun = CityPatrolmanLightgun::default();
            }
            expansion.storage.reset_protocol();
            return Ok(());
        }
        let classic = load(r, ClassicController::load)?;
        let barcode = load(r, BarcodeBattler::load)?;
        let city_patrolman = load(r, CityPatrolmanLightgun::load)?;
        let mut storage = StoragePort::load(r)?;
        let snes_pads = [load(r, SnesController::load)?, load(r, SnesController::load)?];
        if r.consume_prefix(b"PLNG") {
            let Some(device) = &mut expansion.pinball else {
                return Err(EmuError::corrupt_state("Unexpected pinball controller."));
            };
            device.phase = r.read_u8()?;
            device.queued_cycles = r.read_u16()?;
            if device.phase > 132 || device.queued_cycles > super::AblPinball::CAPACITY {
                return Err(EmuError::corrupt_state("Invalid plunger phase."));
            }
        }
        let connected = [
            classic.is_some(),
            barcode.is_some(),
            city_patrolman.is_some(),
            storage.device().is_some(),
        ];
        if connected.into_iter().filter(|&present| present).count() > 1 {
            return Err(EmuError::corrupt_state("Invalid classic peripheral configuration."));
        }
        storage.retain_disconnected_memory(&mut expansion.storage);
        expansion.classic = classic;
        expansion.barcode = barcode;
        expansion.city_patrolman = city_patrolman;
        expansion.storage = storage;
        self.snes_pads = snes_pads;
        Ok(())
    }

    pub(crate) fn save_stage2(&self, w: &mut StateWriter, stage3: bool) {
        let expansion = &self.expansion;
        if !stage3 && self.expansion_auto && !expansion.tape_available && expansion.keyboard.is_none()
            && self.mice.iter().all(Option::is_none)
        {
            return;
        }
        w.write_bytes(STAGE2_MAGIC);
        w.write_bool(self.expansion_auto);
        w.write_bool(self.header_famicom_four_player);
        w.write_bool(expansion.tape_available);
        w.write_bool(expansion.sharp_c1);
        w.write_u8(expansion.lines);
        save(w, &expansion.keyboard, Keyboard::save);
        for mouse in &self.mice {
            save(w, mouse, Mouse::save);
        }
        expansion.tape.save(w);
    }

    pub(crate) fn load_stage2(&mut self, r: &mut StateReader<'_>, header: u8) -> EmuResult<()> {
        if !r.consume_prefix(STAGE2_MAGIC) {
            if let Some(keyboard) = &mut self.expansion.keyboard {
                *keyboard = Keyboard::new(keyboard.kind);
                keyboard.update(KeyboardState::default());
            }
            for mouse in self.mice.iter_mut().flatten() {
                *mouse = Mouse::new(mouse.kind);
            }
            self.expansion.tape = TapeDeck::default();
            self.expansion.lines = u8::from(self.controller_strobing);
            return Ok(());
        }
        let expansion_auto = r.read_bool()?;
        let header_famicom_four_player = r.read_bool()?;
        let tape_available = r.read_bool()?;
        let sharp_c1 = r.read_bool()?;
        let lines = r.read_u8()?;
        let keyboard = load(r, Keyboard::load)?;
        let mice = [load(r, Mouse::load)?, load(r, Mouse::load)?];
        if mice[0].as_ref().is_some_and(|mouse| {
            matches!(mouse.kind, super::MouseKind::SuborPs2 | super::MouseKind::BbkPs2)
        }) {
            return Err(EmuError::corrupt_state("PS/2 adapter requires port 2."));
        }
        let tape = TapeDeck::load(r)?;
        let yuxing = keyboard.as_ref().is_some_and(|k| k.kind == super::KeyboardKind::Yuxing);
        if lines > 7 || sharp_c1 && keyboard.is_some()
            || yuxing && self.board_keyboard != Some(super::KeyboardKind::Yuxing)
            || keyboard.as_ref().is_some_and(|k| k.kind.has_tape() != tape_available)
            || !tape_available && (sharp_c1 || tape.status != TapeStatus::Stopped)
        {
            return Err(EmuError::corrupt_state("Invalid expansion port state."));
        }
        if self.expansion_auto != expansion_auto {
            self.oeka_tablet = (expansion_auto && header == 0x17).then(OekaKidsTablet::new);
            self.bandai_hyper_shot =
                (expansion_auto && header == 0x0a).then(BandaiHyperShot::default);
            super::connect(&mut self.expansion.pinball, expansion_auto && header == 0x33);
            self.expansion_auto = expansion_auto;
        }
        self.header_famicom_four_player = header_famicom_four_player;
        self.expansion = ExpansionPort {
            keyboard, tape, tape_available, sharp_c1, lines,
            ..std::mem::take(&mut self.expansion)
        };
        self.mice = mice;
        Ok(())
    }

    pub(crate) fn save_peripherals(&self, w: &mut StateWriter, karaoke: bool, stage3: bool) {
        if !stage3 && !karaoke
            && self.expansion_auto
            && self.effective_controller_mode() != ControllerMode::FamicomFourPlayer
            && self.vs_zapper.is_none()
            && self.header_zappers.iter().all(Option::is_none)
            && self.power_pad.is_none()
            && self.family_trainer.is_none()
            && self.arkanoid.iter().all(Option::is_none)
            && self.famicom_arkanoid.iter().all(Option::is_none)
        {
            return;
        }
        w.write_bytes(MAGIC);
        w.write_u8(match self.controller_mode {
            ControllerMode::Nes => 0,
            ControllerMode::Famicom => 1,
            ControllerMode::FourScore => 2,
            ControllerMode::FamicomFourPlayer => 3,
        });
        self.controller3.save_state(w);
        self.controller4.save_state(w);
        w.write_bool(self.mic_active);
        save(w, &self.vs_zapper, super::VsZapper::save);
        for gun in &self.header_zappers {
            save(w, gun, super::Zapper::save);
        }
        save(w, &self.power_pad, super::PowerPad::save);
        save(w, &self.family_trainer, super::FamilyTrainerMat::save);
        for paddle in &self.arkanoid {
            save(w, paddle, super::Arkanoid::save);
        }
        for paddle in &self.famicom_arkanoid {
            save(w, paddle, super::FamicomArkanoid::save);
        }
    }

    pub(crate) fn load_peripherals(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        if !r.consume_prefix(MAGIC) {
            return Ok(());
        }
        let mut restored = self.clone();
        restored.controller_mode = match r.read_u8()? {
            0 => ControllerMode::Nes,
            1 => ControllerMode::Famicom,
            2 => ControllerMode::FourScore,
            3 => ControllerMode::FamicomFourPlayer,
            _ => return Err(EmuError::corrupt_state("Unknown controller mode.")),
        };
        restored.controller3.load_state(r)?;
        restored.controller4.load_state(r)?;
        restored.mic_active = r.read_bool()?;
        restored.vs_zapper = load(r, super::VsZapper::load)?;
        for gun in &mut restored.header_zappers {
            *gun = load(r, super::Zapper::load)?;
        }
        restored.power_pad = load(r, super::PowerPad::load)?;
        restored.family_trainer = load(r, super::FamilyTrainerMat::load)?;
        for paddle in &mut restored.arkanoid {
            *paddle = load(r, super::Arkanoid::load)?;
        }
        for paddle in &mut restored.famicom_arkanoid {
            *paddle = load(r, super::FamicomArkanoid::load)?;
        }
        *self = restored;
        Ok(())
    }
}

pub(super) fn save<T>(w: &mut StateWriter, value: &Option<T>, encode: fn(&T, &mut StateWriter)) {
    w.write_bool(value.is_some());
    if let Some(value) = value {
        encode(value, w);
    }
}

pub(super) fn load<T>(
    r: &mut StateReader<'_>,
    decode: fn(&mut StateReader<'_>) -> EmuResult<T>,
) -> EmuResult<Option<T>> {
    if r.read_bool()? {
        decode(r).map(Some)
    } else {
        Ok(None)
    }
}
