//! The 3927 seven-game board contains three 128 KiB games and four 32 KiB
//! games on each chip. The private dump may store them in a different order.

use crate::mappers::m400_499::mapper483::Mapper483;
use crate::rom::repair::SEVEN_GAME_CHIP_SIZE;
use crate::rom::CartData;

pub use crate::rom::repair::ordered_chip;

pub(crate) fn matches(cart: &CartData) -> bool {
    cart.nes2
        && cart.submapper == 0
        && cart.prg.len() == SEVEN_GAME_CHIP_SIZE
        && cart.chr_rom_size == SEVEN_GAME_CHIP_SIZE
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
