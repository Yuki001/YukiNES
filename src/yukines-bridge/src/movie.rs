//! YMV v1 input records and checkpoint container.
use crate::{FrameInput, HostSession, KeyboardState, Machine, PointerInput};
use yukines_core::rom::sha256::digest;

pub const MAGIC: &[u8] = b"YUKIMOV\x01";
pub const MAX_FILE: usize = 128 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum MovieError {
    Invalid,
    Unsupported,
    Mismatch,
    Empty,
    StateIncompatible(String),
    Runtime(String),
}

fn take<const N: usize>(src: &mut &[u8]) -> Result<[u8; N], MovieError> {
    let (value, rest) = src.split_first_chunk::<N>().ok_or(MovieError::Invalid)?;
    *src = rest;
    Ok(*value)
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Sample {
    pub input: FrameInput,
    pub command: u8,
}

impl Sample {
    pub fn prepare(self, host: &mut HostSession) -> Result<(), MovieError> {
        match self.command {
            1 => host.soft_reset(),
            2 => host.reset(),
            0 => Ok(()),
            _ => return Err(MovieError::Invalid),
        }
        .map_err(|e| MovieError::Runtime(e.to_string()))
    }

    pub fn step(self, host: &mut HostSession) -> Result<(), MovieError> {
        self.prepare(host)?;
        host.apply_input(&self.input)
            .and_then(|()| host.step_frame())
            .map_err(|e| MovieError::Runtime(e.to_string()))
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

    fn decode(src: &mut &[u8]) -> Result<Self, MovieError> {
        let [tag] = take(src)?;
        let command = tag & 127;
        if command > 2 {
            return Err(MovieError::Invalid);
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
                return Err(MovieError::Invalid);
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
    pub fn bytes(&self) -> usize {
        self.data.capacity() + 4 * self.offsets.capacity()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub crc: u32,
    pub region: u8,
    pub mode: u8,
    pub devices: [u8; 4],
}

impl Header {
    pub fn from_host(host: &HostSession) -> Result<Self, MovieError> {
        let cart = host.cart_info().ok_or(MovieError::Invalid)?;
        let cfg = host.boot_config();
        Ok(Self {
            crc: cart.rom_crc32,
            region: match cart.machine_kind {
                Machine::Pal => 1,
                Machine::Dendy => 2,
                _ => 0,
            },
            mode: host.controller_mode() as u8,
            devices: [
                cfg.port1_device as u8,
                cfg.port2_device as u8,
                cfg.expansion_device as u8,
                cart.input_device,
            ],
        })
    }
}

pub struct Ymv {
    pub header: Header,
    pub initial: Vec<u8>,
    pub frames: Inputs,
}

impl Ymv {
    pub fn load_initial(&self, host: &mut HostSession) -> Result<(), MovieError> {
        if Header::from_host(host)? != self.header {
            return Err(MovieError::Mismatch);
        }
        host.load_replay(&self.initial)
            .map_err(|e| MovieError::StateIncompatible(e.to_string()))
    }

    pub fn encode(&self) -> Vec<u8> {
        Self::encode_parts(self.header, &self.initial, &self.frames)
    }

    pub fn encode_parts(header: Header, initial: &[u8], frames: &Inputs) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(header.crc.to_le_bytes());
        bytes.extend([header.region, header.mode]);
        bytes.extend(header.devices);
        bytes.extend((initial.len() as u32).to_le_bytes());
        bytes.extend_from_slice(initial);
        bytes.extend_from_slice(&frames.data);
        bytes.extend(digest(&bytes));
        bytes
    }

    pub fn decode(data: &[u8]) -> Result<Self, MovieError> {
        if data.len() > MAX_FILE {
            return Err(MovieError::Invalid);
        }
        let (body, hash) = data.split_last_chunk::<32>().ok_or(MovieError::Invalid)?;
        if &digest(body) != hash {
            return Err(MovieError::Invalid);
        }
        let mut src = body.strip_prefix(MAGIC).ok_or(MovieError::Invalid)?;
        let crc = u32::from_le_bytes(take(&mut src)?);
        let [region, mode] = take(&mut src)?;
        let devices = take(&mut src)?;
        let len = u32::from_le_bytes(take(&mut src)?) as usize;
        if len == 0 {
            return Err(MovieError::Invalid);
        }
        let initial = src.split_off(..len).ok_or(MovieError::Invalid)?.to_vec();
        if src.is_empty() {
            return Err(MovieError::Empty);
        }
        let mut frames = Inputs {
            data: src.to_vec(),
            offsets: Vec::new(),
        };
        while !src.is_empty() {
            frames.offsets.push((frames.data.len() - src.len()) as u32);
            Sample::decode(&mut src)?;
        }
        Ok(Self {
            header: Header {
                crc,
                region,
                mode,
                devices,
            },
            initial,
            frames,
        })
    }
}
