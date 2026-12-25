//! 12 kHz IMA speech decoder. Directory addresses are relative to a
//! 14 MiB expansion window, with the voice pack at flash offset 16 MiB.
use crate::error::{EmuError, EmuResult};
use crate::rom::CartData;
use crate::savestate::{StateReader, StateWriter};
use crate::Machine;

const STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

fn pack(cart: &CartData) -> Option<&[u8]> {
    let base = 16 + cart.prg.len() + cart.chr_rom_size;
    let pad = 0x100_0000usize.checked_sub(base)?;
    let data = cart.misc_rom.get(pad..)?;
    (data.len() >= 2048 && data.starts_with(b"RC12IMA1"))
        .then(|| &data[..data.len().min(0xe0_0000)])
}

#[derive(Default)]
pub(super) struct Speech {
    nibble: u32,
    end: u32,
    phase: u32,
    index: u8,
    pub(super) level: i16,
}

impl Speech {
    pub(super) fn status(&self, cart: &CartData) -> u8 {
        if pack(cart).is_none() {
            0xff
        } else {
            0xd4 | u8::from(self.nibble < self.end)
        }
    }

    pub(super) fn play(&mut self, cart: &CartData, id: u8) {
        *self = Self::default();
        let Some(data) = pack(cart) else { return };
        let entry = &data[usize::from(id) * 8..];
        if id == 0 || entry[6..8] != [0x66, 0x12] {
            return;
        }
        let offset = u32::from_le_bytes([entry[0], entry[1], entry[2], 0]);
        let size = u32::from_le_bytes([entry[3], entry[4], entry[5], 0]);
        if offset < 0x20_0800 || size == 0 || offset - 0x20_0000 + size > data.len() as u32 {
            return;
        }
        self.nibble = (offset - 0x20_0000) * 2;
        self.end = self.nibble + size * 2;
    }

    pub(super) fn tick(&mut self, cart: &CartData, machine: Machine) {
        if self.end == 0 {
            return;
        }
        let hz = machine.cpu_rate().round() as u32;
        self.phase += 12_000;
        if self.phase < hz {
            return;
        }
        self.phase -= hz;
        if self.nibble == self.end {
            *self = Self::default();
            return;
        }
        let Some(&byte) = pack(cart).and_then(|p| p.get(self.nibble as usize / 2)) else {
            *self = Self::default();
            return;
        };
        let code = if self.nibble & 1 == 0 {
            byte >> 4
        } else {
            byte & 15
        };
        self.nibble += 1;
        let step = STEP[usize::from(self.index)];
        let mut delta = step >> 3;
        for i in 0..3 {
            if code & (1 << i) != 0 {
                delta += step >> (2 - i);
            }
        }
        let level = i32::from(self.level) + if code & 8 == 0 { delta } else { -delta };
        self.level = level.clamp(-32768, 32767) as i16;
        self.index = self
            .index
            .saturating_add_signed([-1, -1, -1, -1, 2, 4, 6, 8][usize::from(code & 7)])
            .min(88);
    }

    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u32(self.nibble);
        w.write_u32(self.end);
        w.write_u32(self.phase);
        w.write_u8(self.index);
        w.write_i16(self.level);
    }

    pub(super) fn load(&mut self, cart: &CartData, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.nibble = r.read_u32()?;
        self.end = r.read_u32()?;
        self.phase = r.read_u32()?;
        self.index = r.read_u8()?;
        self.level = r.read_i16()?;
        if self.nibble > self.end
            || self.end as usize > pack(cart).map_or(0, |p| p.len() * 2)
            || self.phase >= 1_789_773
            || self.index > 88
            || (self.end == 0 && self.level != 0)
            || (self.end != 0 && self.nibble < 4096)
        {
            return Err(EmuError::corrupt_state("Invalid speech decoder state"));
        }
        Ok(())
    }
}
