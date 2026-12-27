//! Parallel RAM on the Yancheng cy2000-3 and YC-03-09 boards.

use crate::rom::CartData;

fn ram_index(cart: &CartData, addr: u16) -> Option<usize> {
    // The 512-byte NVRAM declaration belongs to the serial chip. The
    // parallel socket can be empty or expose a 2 KiB chip four times.
    let size = if !cart.nes2 {
        8192
    } else if cart.prg_ram_save_size == 512 {
        cart.prg_ram_size
    } else {
        cart.prg_ram_size + cart.prg_ram_save_size
    };
    let size = if size == 0 && cart.trainer {
        8192
    } else {
        size
    };
    let size = size.min(8192).min(cart.wram.len());
    (size != 0).then(|| usize::from(addr & 0x1fff) % size)
}

pub(crate) fn read_ram(cart: &CartData, addr: u16, open_bus: u8) -> u8 {
    ram_index(cart, addr).map_or(open_bus, |i| cart.wram[i])
}

pub(crate) fn write_ram(cart: &mut CartData, addr: u16, value: u8) {
    if let Some(i) = ram_index(cart, addr) {
        cart.wram[i] = value;
    }
}

pub(crate) fn load_trainer(cart: &mut CartData, trainer: &[u8]) {
    for (i, &value) in trainer.iter().take(512).enumerate() {
        write_ram(cart, 0x7000 + i as u16, value);
    }
}
