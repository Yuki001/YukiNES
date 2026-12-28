//! The 3927 seven-game board contains three 128 KiB games and four 32 KiB
//! games on each chip. The private dump may store them in a different order.

use crate::mappers::m400_499::mapper483::Mapper483;
use crate::rom::CartData;
use crc32fast::Hasher;

const PAGE: usize = 32 * 1024;
const CHIP: usize = 16 * PAGE;

pub(crate) fn matches(cart: &CartData) -> bool {
    cart.nes2 && cart.submapper == 0 && cart.prg.len() == CHIP && cart.chr_rom_size == CHIP
}

pub(crate) fn new(cart: &mut CartData) -> Mapper483 {
    // Keep the original payload identity for battery files and save states.
    // Never shuffle an unknown cartridge, or install just half of a match.
    if let Some((prg_crc, chr_crc)) = cart.quirk.ordered_chip_crcs() {
        if let (Some(prg), Some(chr)) = (
            ordered_chip(&cart.prg, prg_crc),
            ordered_chip(&cart.chr, chr_crc),
        ) {
            cart.prg = prg;
            cart.chr = chr;
        }
    }
    Mapper483::new(cart)
}

/// Recover a chip in reset order when a rearrangement of its seven intact
/// games has the supplied CRC32. Each game occupies the same space on both chips.
pub fn ordered_chip(data: &[u8], expected: u32) -> Option<Vec<u8>> {
    if data.len() != CHIP {
        return None;
    }
    // Reuse checksums of the sixteen physical pages. Only copy data once.
    let pages: [Hasher; 16] = std::array::from_fn(|i| {
        let mut hash = Hasher::new();
        hash.update(&data[i * PAGE..(i + 1) * PAGE]);
        hash
    });
    let order = find_order(&mut [0, 1, 2, 3, 4, 5, 6], 0, &pages, expected)?;
    let mut chip = Vec::with_capacity(CHIP);
    for i in order {
        chip.extend_from_slice(&data[i * PAGE..(i + 1) * PAGE]);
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
