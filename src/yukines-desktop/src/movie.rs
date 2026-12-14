//! Movies record resolved input at the real frame boundary. YMV starts at
//! an embedded machine state. Text FM2 starts at power-on.
use crate::{config::atomic_write, i18n::t};
use sha2::{Digest, Sha256};
use std::{fmt::Write, path::Path};
use yukines_bridge::{FrameInput, HostSession, KeyboardState, MediaKind, PointerInput, PortDevice};

const MAGIC: &[u8] = b"YUKIMOV\x01";
const MAX_FILE: usize = 128 << 20;
const BUTTONS: &[u8] = b"RLDUTSBA";

fn invalid() -> String {
    t("movie.invalid")
}
fn take<const N: usize>(src: &mut &[u8]) -> Result<[u8; N], String> {
    let (value, rest) = src.split_first_chunk::<N>().ok_or_else(invalid)?;
    *src = rest;
    Ok(*value)
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Sample {
    pub input: FrameInput,
    pub command: u8,
}

impl Sample {
    pub fn prepare(self, host: &mut HostSession) -> Result<(), String> {
        match self.command {
            1 => host.soft_reset(),
            2 => host.reset(),
            0 => Ok(()),
            _ => return Err(invalid()),
        }
        .map_err(|e| e.to_string())
    }

    fn encode(self, out: &mut Vec<u8>) {
        let f = self.input;
        let extra = FrameInput { pad: [0; 4], ..f } != FrameInput::default();
        out.push(self.command | (u8::from(extra) << 7));
        out.extend(f.pad);
        if !extra {
            return;
        }
        out.extend(f.snes_extra);
        out.extend(f.keyboard.bits().to_le_bytes());
        out.extend(f.family_trainer_bits.to_le_bytes());
        out.push(
            u8::from(f.mic_active)
                | (u8::from(f.mouse_left) << 1)
                | (u8::from(f.mouse_right) << 2)
                | (u8::from(f.pointer_trigger) << 3)
                | (u8::from(f.pointer2.trigger) << 4),
        );
        for n in [
            f.mouse_dx,
            f.mouse_dy,
            f.pointer_x,
            f.pointer_y,
            f.pointer2.x,
            f.pointer2.y,
        ] {
            out.extend(n.to_le_bytes());
        }
    }

    fn decode(src: &mut &[u8]) -> Result<Self, String> {
        let [tag] = take(src)?;
        let command = tag & 127;
        if command > 2 {
            return Err(invalid());
        }
        let mut f = FrameInput {
            pad: take(src)?,
            ..Default::default()
        };
        if tag & 128 != 0 {
            f.snes_extra = take(src)?;
            f.keyboard = KeyboardState::from_bits(u128::from_le_bytes(take(src)?));
            f.family_trainer_bits = u16::from_le_bytes(take(src)?);
            let [flags] = take(src)?;
            if flags > 31 {
                return Err(invalid());
            }
            f.mic_active = flags & 1 != 0;
            f.mouse_left = flags & 2 != 0;
            f.mouse_right = flags & 4 != 0;
            f.pointer_trigger = flags & 8 != 0;
            let mut number = || take(src).map(i32::from_le_bytes);
            f.mouse_dx = number()?;
            f.mouse_dy = number()?;
            f.pointer_x = number()?;
            f.pointer_y = number()?;
            f.pointer2 = PointerInput {
                x: number()?,
                y: number()?,
                trigger: flags & 16 != 0,
            };
        }
        Ok(Self { input: f, command })
    }
}

/// Variable-size records, indexed for frame-accurate seeking and rerecording.
#[derive(Default)]
pub struct Inputs {
    offsets: Vec<u32>,
    data: Vec<u8>,
}

impl Inputs {
    pub fn len(&self) -> usize {
        self.offsets.len()
    }
    pub fn is_empty(&self) -> bool {
        self.offsets.is_empty()
    }
    pub fn push(&mut self, sample: Sample) {
        self.offsets.push(self.data.len() as u32);
        sample.encode(&mut self.data);
    }
    pub fn at(&self, index: usize) -> Option<Sample> {
        let offset = *self.offsets.get(index)? as usize;
        Sample::decode(&mut &self.data[offset..]).ok()
    }
    pub fn truncate(&mut self, count: usize) {
        if let Some(&offset) = self.offsets.get(count) {
            self.data.truncate(offset as usize);
            self.offsets.truncate(count);
        }
    }
    pub(crate) fn bytes(&self) -> usize {
        self.data.capacity() + 4 * self.offsets.capacity()
    }
}

pub struct Movie {
    initial: Vec<u8>,
    crc: u32,
    region: u8,
    mode: u8,
    devices: [u8; 4],
    name: String,
    pub frames: Inputs,
}

impl Movie {
    pub fn new(host: &HostSession, fm2: bool) -> Result<Self, String> {
        let cart = host.cart_info().ok_or_else(invalid)?;
        if fm2
            && (host.media_kind() != MediaKind::Cartridge
                || host.controller_mode().has_four_players()
                || [
                    host.boot_config().port1_device,
                    host.boot_config().port2_device,
                ]
                .iter()
                .any(|p| !matches!(p, PortDevice::StandardPad | PortDevice::NesController))
                || host.expansion_device().is_some()
                || host.has_mouse()
                || host.has_keyboard()
                || host.is_vs_system()
                || host.has_dual_pointers()
                || host.snes_ports() != [false; 2]
                || cart.machine_kind == yukines_bridge::Machine::Dendy)
        {
            return Err(t("movie.unsupported"));
        }
        // Text FM2 has no field for a randomized power-on state.
        if fm2
            && (host.boot_config().initial_ram_mode == 2
                || host.boot_config().power_up_alignment != 0)
        {
            return Err(t("movie.power"));
        }
        let region = match cart.machine_kind {
            yukines_bridge::Machine::Pal => 1,
            yukines_bridge::Machine::Dendy => 2,
            _ => 0,
        };
        let name = Path::new(&cart.rom_path)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .replace(['\n', '\r'], " ");
        Ok(Self {
            initial: if fm2 {
                Vec::new()
            } else {
                host.save_replay().map_err(|e| e.to_string())?
            },
            crc: cart.rom_crc32,
            region,
            mode: host.controller_mode() as u8,
            devices: [
                host.boot_config().port1_device as u8,
                host.boot_config().port2_device as u8,
                host.boot_config().expansion_device as u8,
                cart.input_device,
            ],
            name,
            frames: Inputs::default(),
        })
    }

    pub fn is_fm2(&self) -> bool {
        self.initial.is_empty()
    }

    pub fn start(&self, host: &mut HostSession) -> Result<(), String> {
        if self.is_fm2() {
            return host.reset().map_err(|e| e.to_string());
        }
        let backup = host.save_replay().map_err(|e| e.to_string())?;
        if let Err(err) = host.load_replay(&self.initial) {
            host.load_replay(&backup).map_err(|e| e.to_string())?;
            return Err(err.to_string());
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if self.frames.is_empty() {
            return Err(t("movie.empty"));
        }
        let bytes = self.encode()?;
        atomic_write(path, &bytes).map_err(|e| e.to_string())
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.is_fm2() {
            let mut out = format!(
                "version 3\nemuVersion 0\nrerecordCount 0\npalFlag {}\nromFilename {}\n\
                 comment YukiNES CRC32 {:08X}\nfourscore 0\nport0 1\nport1 1\nport2 0\nbinary 0\n",
                self.region, self.name, self.crc
            );
            for i in 0..self.frames.len() {
                let sample = self.frames.at(i).ok_or_else(invalid)?;
                write!(out, "|{}|", sample.command).unwrap();
                for buttons in &sample.input.pad[..2] {
                    for (bit, &letter) in BUTTONS.iter().enumerate() {
                        out.push(if buttons & (128 >> bit) != 0 {
                            letter as char
                        } else {
                            '.'
                        });
                    }
                    out.push('|');
                }
                out.push_str("|\n");
            }
            return Ok(out.into_bytes());
        }
        let mut bytes = MAGIC.to_vec();
        bytes.extend(self.crc.to_le_bytes());
        bytes.extend([self.region, self.mode]);
        bytes.extend(self.devices);
        bytes.extend((self.initial.len() as u32).to_le_bytes());
        bytes.extend(&self.initial);
        bytes.extend(&self.frames.data);
        bytes.extend(Sha256::digest(&bytes));
        Ok(bytes)
    }

    pub fn read(host: &HostSession, path: &Path) -> Result<Self, String> {
        use std::io::Read;
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        Self::decode(host, &data)
    }

    pub fn decode(host: &HostSession, data: &[u8]) -> Result<Self, String> {
        if data.len() > MAX_FILE {
            return Err(invalid());
        }
        let mut movie = Self::new(host, !data.starts_with(MAGIC))?;
        if movie.is_fm2() {
            movie.parse_fm2(std::str::from_utf8(data).map_err(|_| invalid())?)?;
        } else {
            let (body, hash) = data
                .split_at_checked(data.len().saturating_sub(32))
                .ok_or_else(invalid)?;
            if Sha256::digest(body)[..] != *hash {
                return Err(invalid());
            }
            let mut src = body.strip_prefix(MAGIC).ok_or_else(invalid)?;
            if u32::from_le_bytes(take(&mut src)?) != movie.crc
                || take::<2>(&mut src)? != [movie.region, movie.mode]
                || take::<4>(&mut src)? != movie.devices
            {
                return Err(t("movie.mismatch"));
            }
            let len = u32::from_le_bytes(take(&mut src)?) as usize;
            if len == 0 {
                return Err(invalid());
            }
            movie.initial = src.split_off(..len).ok_or_else(invalid)?.to_vec();
            movie.frames.data = src.to_vec();
            while !src.is_empty() {
                movie
                    .frames
                    .offsets
                    .push((movie.frames.data.len() - src.len()) as u32);
                Sample::decode(&mut src)?;
            }
        }
        if movie.frames.is_empty() {
            return Err(t("movie.empty"));
        }
        Ok(movie)
    }

    fn parse_fm2(&mut self, text: &str) -> Result<(), String> {
        let mut version = false;
        let mut pal = 0;
        let mut ports = [true, true];
        for line in text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            if let Some(row) = line.strip_prefix('|') {
                let mut fields = row.split('|');
                let command = fields
                    .next()
                    .and_then(|v| v.parse::<u8>().ok())
                    .ok_or_else(invalid)?;
                if command > 2 {
                    return Err(t("movie.unsupported"));
                }
                let mut input = FrameInput::default();
                for (i, &enabled) in ports.iter().enumerate() {
                    let pad = fields.next().ok_or_else(invalid)?;
                    if !enabled && pad.is_empty() {
                        continue;
                    }
                    if pad.len() != 8 {
                        return Err(invalid());
                    }
                    for (bit, ch) in pad.bytes().enumerate() {
                        if ch == b'.' || ch == b' ' {
                            continue;
                        }
                        if !ch.is_ascii_graphic() || !enabled {
                            return Err(invalid());
                        }
                        input.pad[i] |= 128 >> bit;
                    }
                }
                if !row.ends_with('|') || fields.any(|v| !v.is_empty()) {
                    return Err(invalid());
                }
                self.frames.push(Sample { command, input });
                continue;
            }
            if !self.frames.is_empty() {
                return Err(invalid());
            }
            let (key, value) = line.split_once(char::is_whitespace).ok_or_else(invalid)?;
            let value = value.trim();
            match key {
                "version" => version = value == "3",
                "palFlag" => pal = value.parse().map_err(|_| invalid())?,
                "port0" | "port1" if matches!(value, "0" | "1") => {
                    ports[usize::from(key == "port1")] = value == "1"
                }
                "binary" | "fourscore" | "port2" | "FDS" | "NewPPU" if value == "0" => {}
                "binary" | "fourscore" | "port0" | "port1" | "port2" | "savestate" | "FDS"
                | "saveram" => return Err(t("movie.unsupported")),
                "comment"
                    if value.starts_with("YukiNES CRC32 ")
                        && value != format!("YukiNES CRC32 {:08X}", self.crc) =>
                {
                    return Err(t("movie.mismatch"))
                }
                _ => {}
            }
        }
        if !version {
            return Err(invalid());
        }
        if pal != self.region {
            return Err(t("movie.mismatch"));
        }
        Ok(())
    }
}
