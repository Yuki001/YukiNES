//! The shutter line selects the next visible field. Only consecutive fields
//! with different eyes form a pair, so ordinary 2D scenes remain in colour.
use super::{FB_HEIGHT, FB_WIDTH};
use crate::savestate::{StateReader, StateWriter};

pub(crate) struct Shutter {
    pub(crate) next_right: bool,
    pub(super) right: bool,
    previous_right: Option<bool>,
    luma: Box<[u8]>,
}

impl Default for Shutter {
    fn default() -> Self {
        Self {
            next_right: false,
            right: false,
            previous_right: None,
            luma: vec![0; FB_WIDTH * FB_HEIGHT].into_boxed_slice(),
        }
    }
}

impl Shutter {
    pub(super) fn finish(&mut self, frame: &mut [u32]) {
        let pair = self.previous_right == Some(!self.right);
        for (pixel, previous) in frame.iter_mut().zip(self.luma.iter_mut()) {
            let rgb = *pixel;
            let y = (((rgb >> 16 & 255) * 77 + (rgb >> 8 & 255) * 150 + (rgb & 255) * 29 + 128)
                >> 8) as u8;
            if pair {
                let (left, right) = if self.right {
                    (*previous, y)
                } else {
                    (y, *previous)
                };
                *pixel = u32::from_be_bytes([255, left, right, right]);
            }
            *previous = y;
        }
        self.previous_right = Some(self.right);
    }
    pub(crate) fn save(&self, w: &mut StateWriter) {
        w.write_bytes(b"3DFC");
        w.write_bool(self.next_right);
        w.write_bool(self.right);
        w.write_bool(self.previous_right.is_some());
        w.write_bool(self.previous_right.unwrap_or(false));
        w.write_bytes(&self.luma);
    }
    pub(crate) fn load(&mut self, r: &mut StateReader<'_>) -> crate::error::EmuResult<()> {
        if !r.consume_prefix(b"3DFC") {
            *self = Self::default();
            return Ok(());
        }
        self.next_right = r.read_bool()?;
        self.right = r.read_bool()?;
        self.previous_right = r.read_bool()?.then_some(r.read_bool()?);
        r.read_into(&mut self.luma)
    }
}
