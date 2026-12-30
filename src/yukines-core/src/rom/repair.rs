//! In-memory cartridge repairs. The caller selects the recipe, supplies the
//! expected result and keeps the original image identity for saves and movies.

use super::patcher::crc32;
use super::CartData;
use crc32fast::Hasher;
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub(super) enum Repair {
    Nanjing,
    Waixing,
    Prg(&'static [u8]),
    Chr(u16, &'static [u8]),
    Jy016,
    // Byte offsets in the PRG + CHR payload, excluding header and trainer.
    Bytes(&'static [(usize, u8)]),
}

impl Repair {
    pub(super) fn apply(self, cart: &mut CartData, expected: u32) -> Option<u16> {
        use Repair::*;

        let board = match self {
            Nanjing => 163,
            Waixing => 162,
            Chr(board, _) => board,
            _ => cart.mapper_number,
        };
        let chr = &cart.chr[..cart.chr_rom_size];
        match crc32(&[&cart.prg, chr]) {
            crc if crc == expected => return Some(board),
            crc if crc != cart.rom_crc32 => return None,
            _ => {}
        }

        // Stage only the chips that change. A failed result check leaves
        // the original chips and board selection intact.
        let mut prg = Cow::Borrowed(cart.prg.as_slice());
        let mut graphics = Cow::Borrowed(chr);
        match self {
            Nanjing | Waixing => {
                let swap_high = prg.len() == 0x200000;
                for (i, page) in prg.to_mut().chunks_exact_mut(32768).enumerate() {
                    let mut source = (i & !3) | ((i & 1) << 1) | ((i & 2) >> 1);
                    if swap_high {
                        source = (source & !0x30) | ((i & 16) << 1) | ((i & 32) >> 1);
                    }
                    let start = source * 32768;
                    page.copy_from_slice(&cart.prg[start..start + 32768]);
                }
            }
            Prg(order) => reorder(prg.to_mut(), &cart.prg, order),
            Chr(_, order) => reorder(graphics.to_mut(), chr, order),
            Jy016 => {
                let first = &cart.prg[..256 * 1024];
                let second = cart.prg.get(512 * 1024..768 * 1024)?;
                prg = Cow::Owned([first, second].concat());
                graphics.to_mut().rotate_left(512 * 1024);
            }
            Bytes(edits) => {
                for &(offset, value) in edits {
                    if offset < prg.len() {
                        prg.to_mut()[offset] = value;
                    } else {
                        *graphics.to_mut().get_mut(offset - prg.len())? = value;
                    }
                }
            }
        }
        if crc32(&[&prg, &graphics]) != expected {
            return None;
        }
        if let Cow::Owned(bytes) = prg {
            cart.prg = bytes;
        }
        if let Cow::Owned(bytes) = graphics {
            cart.chr = bytes;
        }
        if matches!(self, Waixing) {
            cart.mirroring = crate::ppu::Mirroring::Vertical;
        }
        Some(board)
    }
}

fn reorder(out: &mut [u8], original: &[u8], order: &[u8]) {
    let size = original.len() / order.len();
    for (page, &source) in out.chunks_exact_mut(size).zip(order) {
        let start = usize::from(source) * size;
        page.copy_from_slice(&original[start..start + size]);
    }
}

/// Swap adjacent 256 KiB pages on each populated half of a 1 MiB CHR chip.
pub(crate) fn invert_chr_a18(chr: &mut [u8]) {
    for half in chr.chunks_exact_mut(0x80000).take(2) {
        half.rotate_left(0x40000);
    }
}

const GAME_PAGE: usize = 32 * 1024;
pub(crate) const SEVEN_GAME_CHIP_SIZE: usize = 16 * GAME_PAGE;

/// Recover a chip in reset order when a rearrangement of its seven intact
/// games has the supplied CRC32. Each game occupies the same space on both chips.
pub fn ordered_chip(data: &[u8], expected: u32) -> Option<Vec<u8>> {
    if data.len() != SEVEN_GAME_CHIP_SIZE {
        return None;
    }
    // Reuse checksums of the sixteen physical pages. Only copy data once.
    let pages: [Hasher; 16] = std::array::from_fn(|i| {
        let mut hash = Hasher::new();
        hash.update(&data[i * GAME_PAGE..(i + 1) * GAME_PAGE]);
        hash
    });
    let order = find_order(&mut [0, 1, 2, 3, 4, 5, 6], 0, &pages, expected)?;
    let mut chip = Vec::with_capacity(SEVEN_GAME_CHIP_SIZE);
    for i in order {
        chip.extend_from_slice(&data[i * GAME_PAGE..(i + 1) * GAME_PAGE]);
    }
    (crc32fast::hash(&chip) == expected).then_some(chip)
}

fn find_order(
    games: &mut [usize; 7],
    pos: usize,
    pages: &[Hasher; 16],
    expected: u32,
) -> Option<[usize; 16]> {
    if pos < games.len() {
        for i in pos..games.len() {
            games.swap(pos, i);
            let found = find_order(games, pos + 1, pages, expected);
            games.swap(pos, i);
            if found.is_some() {
                return found;
            }
        }
        return None;
    }
    // For each logical page, record its offset in the physical dump.
    const START: [usize; 8] = [0, 4, 8, 12, 13, 14, 15, 16];
    let mut order = [0; 16];
    let mut physical = 0;
    for &game in games.iter() {
        for index in &mut order[START[game]..START[game + 1]] {
            *index = physical;
            physical += 1;
        }
    }
    let mut hash = Hasher::new();
    for index in order {
        hash.combine(&pages[index]);
    }
    (hash.finalize() == expected).then_some(order)
}
