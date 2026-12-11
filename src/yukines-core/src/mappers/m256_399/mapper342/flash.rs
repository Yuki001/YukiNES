//! The last 8 MiB of the 30-bit PRG space hold save sectors.
//! Allocate only programmed sectors. The source ROM is immutable.
use super::{CartData, EmuResult, LowMap, Mapper342, StateReader, StateWriter};
use std::collections::BTreeMap;

const SECTOR: usize = 128 * 1024;
pub const MAX_FLASH_PAYLOAD: usize = 64 * (SECTOR + 1);
const BASE: usize = (1 << 30) - 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Flash {
    pub(super) enabled: bool,
    phase: u8,
    query: bool,
    sectors: BTreeMap<u8, Vec<u8>>,
}

impl Mapper342 {
    pub(super) fn read_bank(&self, cart: &CartData, addr: u16) -> u8 {
        let bank = if addr < 0x8000 {
            let LowMap::Prg(bank) = self.core.low else {
                return 0;
            };
            bank
        } else {
            if self.flash.query {
                return match (addr & 0xff) >> 1 {
                    0x10 => b'Q',
                    0x11 => b'R',
                    0x12 => b'Y',
                    0x13 | 0x28 | 0x30 => 2,
                    0x15 => 0x40,
                    0x27 => 30,
                    0x2a => 6,
                    0x2c => 1,
                    0x2d => 0xff,
                    0x2e => 3,
                    _ => 0,
                };
            }
            self.core.prg8[usize::from(addr >> 13) & 3]
        };
        let offset = usize::from(addr & 0x1fff);
        if let Some((sector, pos)) = location(bank, addr) {
            return self
                .flash
                .sectors
                .get(&sector)
                .map_or(0xff, |data| data[pos]);
        }
        cart.read_prg_bank(bank, 8192, offset)
    }
}

fn location(bank: i32, addr: u16) -> Option<(u8, usize)> {
    if !(0x1fc00..0x20000).contains(&bank) {
        return None;
    }
    let index = bank as usize * 8192 + usize::from(addr & 8191) - BASE;
    Some(((index / SECTOR) as u8, index % SECTOR))
}

impl Flash {
    pub(super) fn reset(&mut self) {
        self.set_enabled(false);
    }
    pub(super) fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.phase = 0;
            self.query = false;
        }
    }
    pub(super) fn write(&mut self, bank: i32, addr: u16, value: u8) {
        self.phase = match (self.phase, addr & 0xfff, value) {
            (3, _, data) => {
                if let Some((id, pos)) = location(bank, addr) {
                    self.sectors.entry(id).or_insert_with(|| vec![0xff; SECTOR])[pos] &= data;
                }
                0
            }
            (_, _, 0xf0) => {
                self.query = false;
                0
            }
            (0, 0xaaa | 0xaa, 0x98) => {
                self.query = true;
                0
            }
            (0, 0xaaa, 0xaa) => 1,
            (1, 0x555, 0x55) => 2,
            (2, 0xaaa, 0xa0) => 3,
            (2, 0xaaa, 0x80) => 4,
            (4, 0xaaa, 0xaa) => 5,
            (5, 0x555, 0x55) => 6,
            (6, _, 0x30) => {
                if let Some((id, _)) = location(bank, addr) {
                    self.sectors.remove(&id);
                }
                0
            }
            _ => 0,
        };
    }
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(self.sectors.len() * (SECTOR + 1));
        for (&id, sector) in &self.sectors {
            data.push(id);
            data.extend_from_slice(sector);
        }
        data
    }
    pub(super) fn restore(&mut self, data: &[u8]) {
        self.sectors.clear();
        for block in data.chunks_exact(SECTOR + 1).take(64) {
            if block[0] < 64 {
                self.sectors.insert(block[0], block[1..].to_vec());
            }
        }
    }
    pub(super) fn save(&self, w: &mut StateWriter) {
        w.write_u8(u8::from(self.enabled));
        w.write_u8(self.phase);
        w.write_u8(u8::from(self.query));
        w.write_sized_bytes(&self.encode());
    }
    pub(super) fn load(&mut self, r: &mut StateReader<'_>) -> EmuResult<()> {
        self.enabled = r.read_u8()? != 0;
        self.phase = r.read_u8()?;
        self.query = r.read_u8()? != 0;
        self.restore(r.read_sized_bytes()?);
        Ok(())
    }
}
