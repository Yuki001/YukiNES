//! NSF2 timer and player-owned vector overlay.
pub(super) const IRQ: u8 = 0x10;
pub(super) const NON_RETURNING: u8 = 0x20;
pub(super) const NO_PLAY: u8 = 0x40;
pub(super) const NMI: u16 = 0x4100;
pub(super) const NMI_RETURN: u16 = NMI + 13;

pub(super) const INIT: u16 = 0x4110;
pub(super) const IDLE: u16 = INIT + 3;
pub(super) const PLAY: u16 = INIT + 6;

pub(super) fn entry(init: u16, play: u16, addr: u16) -> Option<u8> {
    let [il, ih] = init.to_le_bytes();
    let [pl, ph] = play.to_le_bytes();
    let [lo, hi] = IDLE.to_le_bytes();
    [0x20, il, ih, 0x4c, lo, hi, 0x20, pl, ph, 0x4c, lo, hi]
        .get(usize::from(addr.wrapping_sub(INIT)))
        .copied()
}

/// PHA, TXA, PHA, TYA, PHA, JSR PLAY, PLA, TAY, PLA, TAX, PLA, RTI.
/// The wrapper occupies the player's expansion range, leaving song RAM alone.
pub(super) fn wrapper(play: u16, addr: u16) -> Option<u8> {
    let [lo, hi] = play.to_le_bytes();
    [
        0x48, 0x8a, 0x48, 0x98, 0x48, 0x20, lo, hi, 0x68, 0xa8, 0x68, 0xaa, 0x68, 0x40,
    ]
    .get(usize::from(addr.wrapping_sub(NMI)))
    .copied()
}

#[derive(Default)]
pub(super) struct Timer {
    reload: u16,
    counter: u16,
    enabled: bool,
    pub pending: bool,
}

impl Timer {
    pub fn tick(&mut self) {
        if !self.enabled {
            self.counter = self.reload;
        } else if self.counter == 0 {
            self.pending = true;
            self.counter = self.reload;
        } else {
            self.counter -= 1;
        }
    }

    pub fn write(&mut self, addr: u16, byte: u8) -> Option<u8> {
        match addr {
            0x401b => self.reload = (self.reload & 0xff00) | u16::from(byte),
            0x401c => self.reload = (self.reload & 0xff) | (u16::from(byte) << 8),
            0x401d => self.enabled = byte & 1 != 0,
            _ => return Some(byte),
        }
        if !self.enabled {
            self.counter = self.reload;
        }
        None
    }

    pub fn read(&mut self, addr: u16, value: u8) -> u8 {
        match addr {
            0x401b => self.reload as u8,
            0x401c => (self.reload >> 8) as u8,
            0x401d => u8::from(self.enabled) | (u8::from(std::mem::take(&mut self.pending)) << 7),
            _ => value,
        }
    }
}
