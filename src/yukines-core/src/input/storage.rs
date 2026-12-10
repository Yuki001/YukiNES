//! Battery-backed storage on the Famicom expansion connector.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::ExpansionDevice;
use crate::error::{EmuError, EmuResult};
use crate::savestate::{StateReader, StateWriter};

const TURBO_FILE_SIZE: usize = 0x2000;
const BATTLE_BOX_SIZE: usize = 0x200;

#[derive(Clone, Debug)]
struct Memory<const SIZE: usize> {
    bytes: Box<[u8; SIZE]>,
    dirty: bool,
}

impl<const SIZE: usize> Memory<SIZE> {
    fn open(rom: &str, extension: &str, load: bool) -> Self {
        let mut bytes = Box::new([0; SIZE]);
        if load && !rom.is_empty() {
            let path = Path::new(rom).with_extension(extension);
            if let Ok(data) = fs::read(path) {
                if data.len() == SIZE {
                    bytes.copy_from_slice(&data);
                }
            }
        }
        Self {
            bytes,
            dirty: false,
        }
    }

    fn program(&mut self, start: usize, data: &[u8]) {
        let target = &mut self.bytes[start..start + data.len()];
        if target != data {
            target.copy_from_slice(data);
            self.dirty = true;
        }
    }

    fn flush(&self, rom: &str, extension: &str) -> EmuResult<()> {
        if !self.dirty || rom.is_empty() {
            return Ok(());
        }
        let rom = Path::new(rom);
        let path = rom.with_extension(extension);
        if path == rom {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Storage sidecar would replace the ROM.",
            )
            .into());
        }
        if fs::read(&path)
            .as_deref()
            .is_ok_and(|bytes| bytes == self.bytes.as_slice())
        {
            return Ok(());
        }
        write_sidecar(&path, self.bytes.as_slice()).map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", path.display())).into()
        })
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_bytes(self.bytes.as_slice());
    }

    fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let mut bytes = Box::new([0; SIZE]);
        bytes.copy_from_slice(r.read_bytes(SIZE)?);
        Ok(Self { bytes, dirty: true })
    }
}

fn write_sidecar(path: &Path, data: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = path.with_file_name(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[derive(Clone, Debug, Default)]
struct AsciiTurboFile {
    position: u16,
}

impl AsciiTurboFile {
    fn write(&mut self, memory: &mut Memory<TURBO_FILE_SIZE>, value: u8, previous: u8) {
        if value & 2 == 0 {
            self.position = 0;
        } else if previous & 4 != 0 && value & 4 == 0 {
            let position = usize::from(self.position);
            let address = position / 8;
            let offset = position % 8;
            let byte = (memory.bytes[address] & !(1 << offset)) | ((value & 1) << offset);
            memory.program(address, &[byte]);
            self.position = self.position.wrapping_add(1);
        }
    }

    fn read(&self, memory: &Memory<TURBO_FILE_SIZE>) -> u8 {
        let position = usize::from(self.position);
        ((memory.bytes[position / 8] >> (position % 8)) & 1) << 2
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BattleBoxPhase {
    #[default]
    Command,
    Read,
    Program,
}

#[derive(Clone, Debug, Default)]
struct BattleBox {
    chip: bool,
    output: bool,
    write_enabled: [bool; 2],
    address: u8,
    bit: u8,
    input: u16,
    phase: BattleBoxPhase,
}

impl BattleBox {
    fn offset(&self) -> usize {
        usize::from(self.chip) * 256 + usize::from(self.address) * 2
    }

    fn read(&mut self, memory: &Memory<BATTLE_BOX_SIZE>, lines: u8) -> u8 {
        if lines & 1 != 0 {
            self.chip = !self.chip;
            self.phase = BattleBoxPhase::Command;
            self.bit = 0;
            self.input = 0;
        }
        self.output = !self.output;
        let mut value = u8::from(self.output) << 4;
        if self.phase == BattleBoxPhase::Read {
            let offset = self.offset();
            let word = u16::from_le_bytes([memory.bytes[offset], memory.bytes[offset + 1]]);
            value |= ((word >> self.bit) as u8 & 1) << 3;
        }
        value
    }

    fn clock(&mut self, memory: &mut Memory<BATTLE_BOX_SIZE>) {
        self.input |= u16::from(self.output) << self.bit;
        self.bit += 1;
        if self.bit != 16 {
            return;
        }
        self.bit = 0;
        let word = std::mem::take(&mut self.input);
        match std::mem::take(&mut self.phase) {
            BattleBoxPhase::Read => {}
            BattleBoxPhase::Program => memory.program(self.offset(), &word.to_le_bytes()),
            BattleBoxPhase::Command => {
                let selected = usize::from(self.chip);
                // The command reaches the EEPROM inverted. The sidecar holds
                // the words as seen by software on the Famicom data lines.
                match (!(word >> 8) & 0x7f, self.write_enabled[selected]) {
                    (0x01, _) => {
                        self.address = word as u8 & 0x7f;
                        self.phase = BattleBoxPhase::Read;
                    }
                    (0x06, true) => {
                        self.address = word as u8 & 0x7f;
                        self.phase = BattleBoxPhase::Program;
                    }
                    (0x0c, true) => memory.program(selected * 256, &[0; 256]),
                    (0x09, _) => self.write_enabled[selected] = true,
                    (0x0b, _) => self.write_enabled[selected] = false,
                    _ => {}
                }
            }
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.write_bool(self.chip);
        w.write_bool(self.output);
        for enabled in self.write_enabled {
            w.write_bool(enabled);
        }
        w.write_u8(self.address);
        w.write_u8(self.bit);
        w.write_u16(self.input);
        w.write_u8(match self.phase {
            BattleBoxPhase::Command => 0,
            BattleBoxPhase::Read => 1,
            BattleBoxPhase::Program => 2,
        });
    }

    fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let state = Self {
            chip: r.read_bool()?,
            output: r.read_bool()?,
            write_enabled: [r.read_bool()?, r.read_bool()?],
            address: r.read_u8()?,
            bit: r.read_u8()?,
            input: r.read_u16()?,
            phase: match r.read_u8()? {
                0 => BattleBoxPhase::Command,
                1 => BattleBoxPhase::Read,
                2 => BattleBoxPhase::Program,
                _ => return Err(EmuError::corrupt_state("Invalid Battle Box command phase.")),
            },
        };
        if state.address > 0x7f || state.bit >= 16 {
            return Err(EmuError::corrupt_state(
                "Invalid Battle Box serial position.",
            ));
        }
        Ok(state)
    }
}

#[derive(Clone, Debug, Default)]
enum ConnectedStorage {
    #[default]
    None,
    TurboFile(AsciiTurboFile),
    BattleBox(BattleBox),
}

#[derive(Clone, Debug, Default)]
pub(super) struct StoragePort {
    connected: ConnectedStorage,
    // Keep both images for this ROM when the user temporarily unplugs a device.
    turbo_file: Option<Memory<TURBO_FILE_SIZE>>,
    battle_box: Option<Memory<BATTLE_BOX_SIZE>>,
}

impl StoragePort {
    pub(super) fn connect(&mut self, id: u8, rom: &str, load: bool) {
        self.connected = match (id, &self.connected) {
            (0x21, ConnectedStorage::TurboFile(_)) | (0x22, ConnectedStorage::BattleBox(_)) => {
                return
            }
            (0x21, _) => {
                self.turbo_file
                    .get_or_insert_with(|| Memory::open(rom, "tf", load));
                ConnectedStorage::TurboFile(AsciiTurboFile::default())
            }
            (0x22, _) => {
                self.battle_box
                    .get_or_insert_with(|| Memory::open(rom, "battlebox.sav", load));
                ConnectedStorage::BattleBox(BattleBox::default())
            }
            _ => ConnectedStorage::None,
        };
    }

    pub(super) fn reset(&mut self) {
        self.connected = ConnectedStorage::None;
    }

    pub(super) fn reset_protocol(&mut self) {
        match &mut self.connected {
            ConnectedStorage::TurboFile(device) => *device = AsciiTurboFile::default(),
            ConnectedStorage::BattleBox(device) => *device = BattleBox::default(),
            ConnectedStorage::None => {}
        }
    }

    pub(super) fn has_memory(&self) -> bool {
        self.turbo_file.is_some() || self.battle_box.is_some()
    }

    pub(super) fn device(&self) -> Option<ExpansionDevice> {
        match self.connected {
            ConnectedStorage::None => None,
            ConnectedStorage::TurboFile(_) => Some(ExpansionDevice::AsciiTurboFile),
            ConnectedStorage::BattleBox(_) => Some(ExpansionDevice::BattleBox),
        }
    }

    pub(super) fn read(&mut self, lines: u8) -> u8 {
        match &mut self.connected {
            ConnectedStorage::None => 0,
            ConnectedStorage::TurboFile(device) => device.read(self.turbo_file.as_ref().unwrap()),
            ConnectedStorage::BattleBox(device) => {
                device.read(self.battle_box.as_ref().unwrap(), lines)
            }
        }
    }

    pub(super) fn write(&mut self, value: u8, previous: u8) {
        match &mut self.connected {
            ConnectedStorage::TurboFile(device) => {
                device.write(self.turbo_file.as_mut().unwrap(), value, previous)
            }
            ConnectedStorage::BattleBox(device) if value & 1 != 0 && previous & 1 == 0 => {
                device.clock(self.battle_box.as_mut().unwrap());
            }
            _ => {}
        }
    }

    pub(super) fn flush(&self, rom: &str) -> EmuResult<()> {
        let turbo_file = self
            .turbo_file
            .as_ref()
            .map_or(Ok(()), |memory| memory.flush(rom, "tf"));
        let battle_box = self
            .battle_box
            .as_ref()
            .map_or(Ok(()), |memory| memory.flush(rom, "battlebox.sav"));
        turbo_file.and(battle_box)
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        super::peripheral_state::save(w, &self.turbo_file, Memory::save);
        super::peripheral_state::save(w, &self.battle_box, Memory::save);
        w.write_u8(self.device().map_or(0, |device| device as u8));
        match &self.connected {
            ConnectedStorage::None => {}
            ConnectedStorage::TurboFile(device) => w.write_u16(device.position),
            ConnectedStorage::BattleBox(device) => device.save(w),
        }
    }

    pub(super) fn load(r: &mut StateReader<'_>) -> EmuResult<Self> {
        let turbo_file = super::peripheral_state::load(r, Memory::load)?;
        let battle_box = super::peripheral_state::load(r, Memory::load)?;
        let connected = match r.read_u8()? {
            0 => ConnectedStorage::None,
            0x21 if turbo_file.is_some() => ConnectedStorage::TurboFile(AsciiTurboFile {
                position: r.read_u16()?,
            }),
            0x22 if battle_box.is_some() => ConnectedStorage::BattleBox(BattleBox::load(r)?),
            _ => return Err(EmuError::corrupt_state("Invalid expansion storage device.")),
        };
        Ok(Self {
            connected,
            turbo_file,
            battle_box,
        })
    }

    pub(super) fn retain_disconnected_memory(&mut self, old: &mut Self) {
        if self.turbo_file.is_none() {
            self.turbo_file = old.turbo_file.take();
        }
        if self.battle_box.is_none() {
            self.battle_box = old.battle_box.take();
        }
    }
}
