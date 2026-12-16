//! Yuxing computer and AX5202P mode, keyboard, mouse and drive A.
use yukines_core::{
    input::{ExpansionDevice, Key, KeyboardState},
    mappers::{common::floppy::DriveUnit, PpuBusCtx},
    ppu::Mirroring,
    rom::{header_db::lookup_header, loader::parse_ines},
    Emulator,
};
use yukines_tests::synthetic_rom::{build, Spec};

#[path = "yuxing/diagnostic.rs"]
mod diagnostic;
#[path = "yuxing/firmware.rs"]
mod firmware;

fn image(device: u8) -> Vec<u8> {
    let mut rom = build(Spec {
        mapper: 169,
        prg_banks16k: 4,
        chr_banks8k: 0,
        ..Spec::default()
    });
    rom[12] = 3;
    rom[15] = device;
    rom[16..19].copy_from_slice(&[0x4c, 0, 128]);
    rom[16 + 32762..16 + 32768].copy_from_slice(&[0, 128, 0, 128, 0, 128]);
    rom
}

fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.rewind_capacity = 0;
    e.load_rom_from_bytes(rom, "yuxing.nes").unwrap();
    e
}

fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 0);
}

fn tick(e: &mut Emulator, cycles: usize) {
    for _ in 0..cycles {
        e.bus_mut().tick_cart();
    }
}

fn pattern(e: &mut Emulator, addr: u16) -> u8 {
    e.cart_mut().ppu_read(addr, &PpuBusCtx::default())
}

fn nametable(e: &mut Emulator, addr: u16) {
    let cart = e.cart_mut();
    assert!(cart.mapper.begin_nt_read(&cart.data, addr).is_some());
}

fn restore(e: &mut Emulator, rom: &[u8]) -> Emulator {
    let before = e.save_state().unwrap();
    let mut next = load(rom);
    next.load_state(&before).unwrap();
    assert_eq!(before, next.save_state().unwrap());
    next
}

#[test]
fn computer_game_and_floppy_registers() {
    for name in ["m169_computer", "m169_game", "m169_drive_a"] {
        yukines_tests::nes2_spec::assert_case_passes("extended/yuxing.json", name);
    }
}

#[test]
fn ram_program_reads_ports_and_accepts_one_rendered_irq() {
    let rom = diagnostic::image();
    let mut e = load(&rom);
    e.step_frame();
    let mut e = restore(&mut e, &rom);
    for _ in 1..30 {
        e.step_frame();
    }
    let ram = &e.bus().ram;
    assert_eq!(
        &ram[0x20..=0x28],
        &[0x97, 2, 0x40, 0x41, 0x42, 0x43, 0x54, 0x53, 0x55]
    );
    assert_eq!(
        &ram[0x29..=0x33],
        &[0x80, 0x90, 0xd0, 0x40, 1, 0, 0, 0, 1, 2, 0x80]
    );
    assert_eq!(&ram[0x34..=0x38], &[0x67, 0x40, 0x40, 0x67, 0x76]);
    assert_eq!(ram[0x60], 1);
    assert!(!e.cart().mapper.irq_line());
}

#[test]
fn database_sizes_and_device_ids_are_preserved() {
    for (crc, prg, ram, chr, device) in [
        (0x3b02af09, 512, 32, 32, 0x4e),
        (0x3df65263, 1024, 1024, 256, 0x43),
        (0x6ba6bd80, 1024, 512, 32, 1),
        (0x2b1b969e, 1024, 512, 32, 1),
        (0xa70fd0f3, 1024, 512, 32, 1),
        (0x6085fee8, 1024, 1024, 256, 0x43),
        (0x2a1e4d89, 1024, 1024, 256, 0x43),
        (0x5c6ce13e, 1024, 1024, 256, 0x43),
        (0x61809fbb, 1024, 128, 32, 0x43),
        (0x1965be8a, 1024, 1024, 128, 0x43),
        (0x6f17123d, 1024, 1024, 128, 0x43),
    ] {
        let header = lookup_header(crc).unwrap();
        assert_eq!(header[12] & 3, 3);
        let cart = parse_ines(&header, "db.nes").unwrap();
        assert_eq!(cart.mapper_number, 169);
        assert_eq!(cart.input_device, device);
        assert_eq!(cart.prg.len(), prg * 1024);
        assert_eq!(cart.wram.len(), ram * 1024);
        assert_eq!(cart.chr.len(), chr * 1024);
        assert!(cart.chr_is_ram);
    }
    let mut rom = image(0);
    for nes2 in [true, false] {
        if !nes2 {
            rom[7] &= !8;
        }
        let e = load(&rom);
        assert_eq!(e.cart().data.wram.len(), 1024 * 1024);
        assert_eq!(e.cart().data.chr.len(), 256 * 1024);
        assert!(e.bus().input.has_keyboard() && e.bus().input.has_mouse());
    }
}

#[test]
fn d_series_work_page_aliases_share_the_disk_parameter_block() {
    let mut rom = image(1);
    rom[10] = 13; // 512 KiB
    rom[11] = 9; // 32 KiB
    let mut e = load(&rom);
    for (page, addr) in [(0, 0x5555), (2, 0x5508), (3, 0x550a)] {
        write(&mut e, addr, page);
        write(&mut e, 0x6409, 0xf0 + page);
    }
    let mut e = restore(&mut e, &rom);
    assert_eq!(read(&mut e, 0x6409), 0xf3);
    for page in [0, 2, 3] {
        write(&mut e, 0x5500, page);
        assert_eq!(read(&mut e, 0x6409), 0xf0 + page);
    }
    let mut late = load(&image(0x43));
    write(&mut late, 0x6000, 0xbb);
    write(&mut late, 0x550a, 3);
    assert_eq!(read(&mut late, 0x6000), 0xbb);
}

#[test]
fn dram_aliases_prg_rom_protection_and_reset() {
    let rom = image(1);
    let mut e = load(&rom);
    write(&mut e, 0x4800, 0x21);
    write(&mut e, 0x8000, 0x99);
    assert_eq!(read(&mut e, 0x8000), 4);
    write(&mut e, 0x5500, 0x0c);
    write(&mut e, 0xbeef, 31);
    write(&mut e, 0x4800, 0);
    write(&mut e, 0x8111, 0x7a); // 16 KiB bank 31 -> 8 KiB bank 62.
    write(&mut e, 0xa111, 0x7b);
    write(&mut e, 0xc111, 0xcc);
    write(&mut e, 0x6111, 0x5a);
    e.soft_reset();
    assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    assert_eq!(read(&mut e, 0x8111), 0x7a);
    write(&mut e, 0x5501, 0x80);
    assert_eq!(read(&mut e, 0xc111), 0x7a);
    assert_eq!(read(&mut e, 0xe111), 0x7b);
    write(&mut e, 0x8000, 6);
    write(&mut e, 0x8001, 60);
    assert_eq!(read(&mut e, 0x8111), 0x5a);
    write(&mut e, 0x8110, 6);
    write(&mut e, 0x8111, 60);
    assert_eq!(read(&mut e, 0x6111), 0x5a); // register writes do not hit DRAM
    let mut e = restore(&mut e, &rom);
    write(&mut e, 0x5501, 0);
    assert_eq!(read(&mut e, 0xc111), 0xcc);
    assert_eq!(e.cart().data.mirroring, Mirroring::Horizontal);
    e.reset();
    assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    assert_eq!(read(&mut e, 0x8000), 0x4c);
    assert_eq!(read(&mut e, 0x6111), 0);
    write(&mut e, 0x5500, 4);
    assert_eq!(read(&mut e, 0xc111), 0);
}

#[test]
fn bitmap_samples_a9_and_a0_only_on_the_nametable_edge() {
    let rom = image(0x43);
    let mut e = load(&rom);
    write(&mut e, 0x4800, 0x80);
    for (addr, value) in [(0, 1), (8, 2), (0x1000, 3), (0x1008, 4)] {
        e.cart_mut().ppu_write(addr, value, &PpuBusCtx::default());
    }
    for (addr, value) in [(0x2000, 1), (0x2001, 2), (0x2200, 3), (0x2201, 4)] {
        nametable(&mut e, addr);
        nametable(&mut e, 0x23c0);
        e = restore(&mut e, &rom);
        nametable(&mut e, 0x2000);
        assert_eq!(pattern(&mut e, 0), value);
        assert_eq!(pattern(&mut e, 0x1008), value);
    }
    write(&mut e, 0x4800, 0);
    assert_eq!(pattern(&mut e, 8), 2);
    write(&mut e, 0x4800, 0x80);
    let b = e.bus_mut();
    b.ppu.poke_nametable(&mut b.cart, None, 0x2200, 9);
    assert_eq!(e.bus().peek_nametable(0x2200), 9);
    assert_eq!(pattern(&mut e, 8), 3);
}

#[test]
fn split_screen_bands_register_permutation_and_mmc3_chr_inversion() {
    let rom = image(0x43);
    let mut e = load(&rom);
    for (slot, bank) in e.cart_mut().data.chr.chunks_mut(1024).enumerate() {
        bank.fill(slot as u8);
    }
    write(&mut e, 0x5501, 0x19); // ROM wiring selects CHR page $16.
    assert_eq!(pattern(&mut e, 0x1000), 0xb4);
    write(&mut e, 0x4800, 0x80);
    write(&mut e, 0x5500, 0x80);
    for band in 0..4 {
        nametable(&mut e, 0x2400 | (band << 8));
        nametable(&mut e, 0x23c1);
        e.bus().peek_nametable(0x2200);
        e = restore(&mut e, &rom);
        assert_eq!(pattern(&mut e, 0), 0x30);
        assert_eq!(pattern(&mut e, 0x1000), 0x24 + band as u8 * 8);
    }
    let b = e.bus_mut();
    b.ppu.poke_nametable(&mut b.cart, None, 0x2180, 0);
    assert_eq!(pattern(&mut e, 0x1000), 0xb4);
    nametable(&mut e, 0x2000);
    e.cart_mut().ppu_write(0x1000, 0xfe, &PpuBusCtx::default());
    assert_eq!(pattern(&mut e, 0x1000), 0xfe);
    write(&mut e, 0x5501, 0x80);
    write(&mut e, 0x8000, 0x80);
    write(&mut e, 0x8001, 0xfb);
    assert_eq!(pattern(&mut e, 0x1000), 0xfa);
    assert_eq!(pattern(&mut e, 0x1400), 0xfb);
    write(&mut e, 0x8000, 0x82);
    write(&mut e, 0x8001, 0xb4);
    assert_eq!(pattern(&mut e, 0), 0xfe);
}

#[test]
fn game_irq_filters_a12_and_restores_the_pending_edge() {
    let rom = image(0x43);
    let mut e = load(&rom);
    let high = |e: &mut Emulator| e.cart_mut().ppu_clock(0x1000, &PpuBusCtx::default());
    write(&mut e, 0x5501, 0x80);
    write(&mut e, 0xc000, 1);
    write(&mut e, 0xc001, 0);
    write(&mut e, 0xe001, 0);
    high(&mut e);
    tick(&mut e, 2);
    let mut e = restore(&mut e, &rom);
    high(&mut e);
    assert!(!e.cart().mapper.irq_line());
    tick(&mut e, 3);
    high(&mut e);
    assert!(e.cart().mapper.irq_line());
    let mut e = restore(&mut e, &rom);
    assert!(e.cart().mapper.irq_line());
    write(&mut e, 0xe000, 0);
    assert!(!e.cart().mapper.irq_line());
    write(&mut e, 0xc000, 0);
    write(&mut e, 0xc001, 0);
    write(&mut e, 0xe001, 0);
    tick(&mut e, 3);
    high(&mut e);
    assert!(!e.cart().mapper.irq_line());
    write(&mut e, 0x5501, 0);
    tick(&mut e, 4);
    high(&mut e);
    assert!(!e.cart().mapper.irq_line());
}

#[test]
fn all_fourteen_keyboard_rows_aliases_and_chords_survive_save() {
    use Key::*;
    let rom = image(0x43);
    let mut e = load(&rom);
    assert_eq!(
        e.bus().input.keyboard_device(),
        Some(ExpansionDevice::YuxingKeyboard)
    );
    assert!(!e.bus().input.has_tape());
    let keys = [
        A, Backspace, Right, End, Space, W, P, C, Num2, CapsLock, RightCtrl, Enter, Insert, Tab,
    ];
    let mut state = KeyboardState::default();
    for key in keys {
        state.set(key, true);
    }
    e.bus_mut().input.set_keyboard(state);
    assert_eq!(read(&mut e, 0x4207), 0);
    for (row, bit) in [4, 6, 7, 6, 7, 2, 3, 6, 1, 5, 5, 1, 5, 6]
        .into_iter()
        .enumerate()
    {
        let addr = [0x4202, 0x4302, 0x5004][row % 3];
        let [low, high] = (1u16 << row).to_le_bytes();
        write(&mut e, addr + 1, high | 0xc0);
        write(&mut e, addr, low);
        assert_eq!(e.bus().peek(0x4207), 1 << bit, "row {row}");
        assert_eq!(read(&mut e, 0x4207), 1 << bit);
    }
    state.set(RightShift, true);
    e.bus_mut().input.set_keyboard(state);
    write(&mut e, 0x4302, 1);
    let mut e = restore(&mut e, &rom);
    assert_eq!(read(&mut e, 0x4207), 0xd0);
    e.bus_mut().input.set_keyboard(KeyboardState::default());
    assert_eq!(read(&mut e, 0x4207), 0);
    e.bus_mut().open_bus = 0x72;
    assert_eq!(read(&mut e, 0x4307), 0x72);
}

#[test]
fn keyboard_and_port_one_are_selected_independently() {
    let mut e = load(&image(1));
    assert!(e.bus().input.has_keyboard() && !e.bus().input.has_mouse());
    e.config.port1_device = "YuxingMouse".into();
    e.config.expansion_device = ExpansionDevice::None;
    e.reset();
    assert!(!e.bus().input.has_keyboard() && e.bus().input.has_mouse());
    let mut e = load(&image(0x43));
    e.config.port1_device = "NesController".into();
    e.config.expansion_device = ExpansionDevice::YuxingKeyboard;
    e.reset();
    assert!(e.bus().input.has_keyboard() && !e.bus().input.has_mouse());
    e.bus_mut().input.set_buttons(0, 1);
    write(&mut e, 0x4016, 1);
    e.step_cpu(); // The standard pad latches on an APU GET cycle.
    write(&mut e, 0x4016, 0);
    assert_eq!(read(&mut e, 0x4016) & 1, 1);
    let mut rom = image(0x44);
    rom[6] = 0x20;
    rom[7] = 0xb8; // Mapper 178, Subor matrix plus the same serial mouse.
    let mut e = load(&rom);
    assert_eq!(
        e.bus().input.keyboard_device(),
        Some(ExpansionDevice::SuborKeyboard)
    );
    assert!(e.bus().input.has_mouse());
    assert!(e.bus().input.has_tape());
    e = restore(&mut e, &rom);
    assert!(e.bus().input.has_keyboard() && e.bus().input.has_mouse());
}

fn clock_mouse(e: &mut Emulator) -> u8 {
    write(e, 0x4016, 0);
    assert_eq!(read(e, 0x4016) & 1, 0);
    write(e, 0x4016, 1);
    let bit = read(e, 0x4016) & 1;
    write(e, 0x4016, 1);
    assert_eq!(read(e, 0x4016) & 1, bit);
    bit
}

fn read_mouse(e: &mut Emulator) -> [u8; 3] {
    let mut bytes = [0; 3];
    for byte in &mut bytes {
        assert_eq!(clock_mouse(e), 1);
        for _ in 0..7 {
            *byte = (*byte << 1) | (clock_mouse(e) ^ 1);
        }
        assert_eq!(clock_mouse(e), 0);
    }
    assert_eq!(clock_mouse(e), 0);
    bytes
}

#[test]
fn rising_edge_mouse_sign_order_buttons_and_partial_packet() {
    let rom = image(0x43);
    let mut e = load(&rom);
    e.bus_mut().input.set_mouse(-137, 132, true, false);
    write(&mut e, 0x4016, 4);
    assert_eq!(read(&mut e, 0x4016) & 1, 1);
    let mut partial = restore(&mut e, &rom);
    assert_eq!(read_mouse(&mut e), [0x69, 63, 1]); // -127, +127
    for _ in 0..11 {
        clock_mouse(&mut partial);
    }
    let mut resumed = restore(&mut partial, &rom);
    for _ in 11..28 {
        assert_eq!(clock_mouse(&mut partial), clock_mouse(&mut resumed));
    }
    for e in [&mut e, &mut resumed] {
        e.bus_mut().input.set_mouse(0, 0, false, true);
        assert_eq!(read_mouse(e), [0x5c, 5, 54]); // -10, +5 remainder
        e.bus_mut().input.set_mouse(65, -64, true, true);
        assert_eq!(read_mouse(e), [0x77, 0, 1]);
        e.bus_mut().input.set_mouse(0, 0, false, false);
        write(e, 0x4016, 4);
        assert_eq!(read(e, 0x4016) & 1, 0);
        assert_eq!(read_mouse(e), [0x40, 0, 0]);
    }
}

fn send(e: &mut Emulator, bytes: &[u8]) {
    for &byte in bytes {
        assert_eq!(read(e, 0x4204) & 0xc0, 0x80);
        write(e, 0x4305, byte);
        tick(e, 1);
    }
}

fn receive(e: &mut Emulator) -> u8 {
    assert_eq!(read(e, 0x4304) & 0xc0, 0xc0);
    let byte = e.bus().peek(0x4205);
    assert_eq!(read(e, 0x4305), byte);
    tick(e, 1);
    byte
}

fn result(e: &mut Emulator) -> [u8; 7] {
    assert_eq!(read(e, 0x4304), 0xd0);
    let bytes = std::array::from_fn(|_| receive(e));
    assert_eq!(read(e, 0x4204), 0x80);
    bytes
}

#[test]
fn drive_a_seeks_and_reads_both_heads_through_a_resumed_fifo() {
    let rom = image(0x43);
    let mut e = load(&rom);
    let mut disk = vec![0; 1440 * 1024];
    for (i, block) in disk.chunks_mut(512).enumerate() {
        block.fill(i as u8);
    }
    let d = e.cart_mut().mapper.floppy_mut().unwrap();
    assert_eq!(d.unit(), DriveUnit::A);
    d.mount(&disk, true).unwrap();
    write(&mut e, 0x4301, 0);
    write(&mut e, 0x4201, 0x14);
    send(&mut e, &[0x13, 0, 16, 0, 3, 0xdf, 3, 0x0f, 0, 1, 8]);
    assert_eq!([receive(&mut e), receive(&mut e)], [0x20, 1]);
    send(&mut e, &[0x4a, 0]);
    assert_eq!(result(&mut e), [0, 0, 0, 1, 0, 1, 2]);
    send(&mut e, &[0xc6, 0, 1, 0]);
    let mut e = restore(&mut e, &rom);
    send(&mut e, &[1, 2, 2, 27, 0xff]);
    for (n, expected) in [36, 37, 54, 55].into_iter().enumerate() {
        for i in 0..512 {
            if (n, i) == (2, 161) {
                e = restore(&mut e, &rom);
            }
            assert_eq!(receive(&mut e), expected);
        }
    }
    assert_eq!(result(&mut e), [0x44, 0x80, 0, 1, 1, 2, 2]);
    assert!(!e.bus().irq_line());
    send(&mut e, &[7, 0, 8]);
    assert_eq!([receive(&mut e), receive(&mut e)], [0x20, 0]);
    send(&mut e, &[4, 0]);
    assert_eq!(receive(&mut e), 0x78);
}

#[test]
fn disk_write_format_protection_export_and_change() {
    let rom = image(0x43);
    let mut e = load(&rom);
    let disk = vec![0; 720 * 1024];
    let write_sector = [0x45, 0, 0, 0, 1, 2, 1, 0x1b, 0xff];
    let format = [0x4d, 0, 2, 2, 27, 0xe5];
    let d = e.cart_mut().mapper.floppy_mut().unwrap();
    d.mount(&disk, true).unwrap();
    assert!(d.mount(&[0; 33], false).is_err());
    assert!(d.write_protected());
    for command in [&write_sector[..], &format] {
        send(&mut e, command);
        assert_eq!(result(&mut e)[1], 2);
    }
    let d = e.cart_mut().mapper.floppy_mut().unwrap();
    assert!(!d.dirty());
    d.set_write_protected(false);
    send(&mut e, &write_sector);
    send(&mut e, &[0x97; 100]);
    write(&mut e, 0x4205, 0x99);
    assert_eq!(read(&mut e, 0x4304), 0x30);
    let mut e = restore(&mut e, &rom);
    tick(&mut e, 1);
    send(&mut e, &[0x7f; 411]);
    assert_eq!(receive(&mut e), 0x40);
    let mut e = restore(&mut e, &rom);
    for byte in [0x80, 0, 0, 0, 1, 2] {
        assert_eq!(receive(&mut e), byte);
    }
    send(&mut e, &format);
    send(&mut e, &[0, 0, 2, 2, 0, 0]);
    let mut e = restore(&mut e, &rom);
    send(&mut e, &[3, 2]);
    assert_eq!(result(&mut e), [0, 0, 0, 0, 0, 3, 2]);
    send(&mut e, &write_sector);
    e.cart_mut()
        .mapper
        .floppy_mut()
        .unwrap()
        .set_write_protected(true);
    assert_eq!(result(&mut e)[1], 2);
    e.reset();
    let d = e.cart_mut().mapper.floppy_mut().unwrap();
    assert!(d.dirty() && d.inserted() && d.write_protected());
    assert_eq!(&d.image()[..100], &[0x97; 100]);
    assert_eq!(d.image()[100], 0x99);
    assert_eq!(&d.image()[101..512], &[0x7f; 411]);
    assert_eq!(&d.image()[512..1536], &[0xe5; 1024]);
    assert_eq!(d.image()[1536], 0);
    d.mark_exported(&disk);
    assert!(d.dirty());
    let exported = d.image().to_vec();
    d.mark_exported(&exported);
    assert!(!d.dirty());
    d.insert(false);
    write(&mut e, 0x4301, 0x14);
    send(&mut e, &[0x4a, 0]);
    assert_eq!(result(&mut e)[1], 1);
    let mut e = restore(&mut e, &rom);
    let d = e.cart_mut().mapper.floppy_mut().unwrap();
    assert!(!d.inserted());
    d.insert(true);
    assert_eq!(d.image(), exported);
    send(&mut e, &[0x46, 0, 0, 0, 1, 2, 1, 27, 0xff]);
    assert_eq!(receive(&mut e), 0x97);
    e.cart_mut()
        .mapper
        .floppy_mut()
        .unwrap()
        .mount(&disk, false)
        .unwrap();
    assert_eq!(read(&mut e, 0x4204), 0x80);
    send(&mut e, &[0x46, 0, 0, 0, 1, 2, 1, 27, 0xff]);
    assert_eq!(receive(&mut e), 0);
}

#[test]
fn invalid_drive_motor_rate_chs_and_reset_are_non_destructive() {
    let mut e = load(&image(1));
    e.cart_mut()
        .mapper
        .floppy_mut()
        .unwrap()
        .mount(&vec![0; 360 * 1024], false)
        .unwrap();
    for (dor, rate, unit) in [(0x25, 2, 1), (0x04, 2, 0), (0x14, 0, 0), (0x14, 2, 1)] {
        write(&mut e, 0x4300, rate);
        write(&mut e, 0x4201, dor);
        send(&mut e, &[0x4a, unit]);
        assert_eq!(result(&mut e)[1], 1);
    }
    for (c, h, r, n, error) in [
        (1, 0, 1, 2, 16),
        (0, 2, 1, 2, 0),
        (0, 0, 10, 2, 0),
        (0, 0, 0, 2, 0),
        (0, 0, 1, 3, 0),
    ] {
        send(&mut e, &[5, 0, c, h, r, n, 9, 27, 0xff]);
        let response = result(&mut e);
        assert_eq!(&response[1..3], &[4, error]);
    }
    send(&mut e, &[5, 0, 0, 0, 1, 2, 9, 27, 0xff]);
    write(&mut e, 0x4201, 0);
    write(&mut e, 0x4205, 0xaa);
    assert_eq!(read(&mut e, 0x4304), 0x80);
    e.soft_reset();
    assert!(e.cart().mapper.floppy().unwrap().inserted());
    assert!(!e.cart().mapper.floppy().unwrap().dirty());
}

#[test]
fn desktop_passthrough_model_keys_mouse_and_drive_actions() {
    let _locale = super::LocaleGuard::acquire();
    use yukines_bridge::PortDevice;
    use yukines_desktop::{
        app_session::{AppSession, MEDIA_FILTER},
        config::Config,
        input::InputRouter,
        native_ui::sdl_input::winforms_key,
        ui::menus::{build_menu, collect_items, ids, MenuSnapshot},
    };
    let dir = yukines_tests::TempDirGuard::new("yuxing");
    let mut config = Config::default();
    config.set("ExpansionDevice", "YuxingKeyboard");
    config.set("Port1Device", "YuxingMouse");
    let boot = config.boot(dir.path());
    assert_eq!(boot.expansion_device, ExpansionDevice::YuxingKeyboard);
    assert_eq!(boot.port1_device, PortDevice::YuxingMouse);
    assert!(MEDIA_FILTER.split(';').any(|s| s == "*.bin"));
    for (device, expected) in [(1, 0), (0x43, 0xc0)] {
        let rom = image(device);
        let path = dir.join("yx.nes");
        std::fs::write(&path, &rom).unwrap();
        let mut app = AppSession::with_save_dir(dir.path().to_owned());
        app.open_configured(path, &boot, &config, false).unwrap();
        assert_eq!(
            app.media.keyboard_device,
            Some(ExpansionDevice::YuxingKeyboard)
        );
        assert!(app.host.expansion_matches_config());
        assert!(app.media.has_mouse && !app.media.has_data_recorder);
        let empty = app.media.floppy.unwrap();
        assert_eq!(empty.unit, DriveUnit::A);
        assert!(!empty.inserted && !empty.has_disk);
        assert!(app.host.set_floppy_write_protected(true).is_err());
        let mut router = InputRouter::default();
        router.set_keyboard_connected(app.host.has_keyboard());
        router.set_peripherals(app.media.expansion_device, app.media.snes_ports);
        assert!(router.keyboard_passthrough());
        for key in ["P", "Back", "Apps", "LWin", "RWin", "Snapshot", "F13"] {
            router.key(winforms_key(key).unwrap(), 0, true);
        }
        router.move_mouse(1, -2);
        router.mouse_buttons = (true, false);
        let (input, shortcuts) = router.update(&config, [None; 4], true);
        assert!(shortcuts.is_empty() && !input.rewind);
        assert!(input.keyboard.contains(Key::Graph));
        app.host.apply_input(&input.frame(0)).unwrap();
        let mut e = load(&rom);
        e.load_state(&app.host.save_state().unwrap()).unwrap();
        write(&mut e, 0x5004, 0x42);
        assert_eq!(read(&mut e, 0x4207), 0x48);
        write(&mut e, 0x5004, 0);
        write(&mut e, 0x5005, 0x0a);
        assert_eq!(read(&mut e, 0x4207), expected);
        write(&mut e, 0x4203, 0x24);
        assert_eq!(read(&mut e, 0x4207), 0xa0);
        assert_eq!(read_mouse(&mut e), [0x63, 62, 1]);
        let (unfocused, _) = router.update(&config, [None; 4], false);
        assert_eq!(unfocused.keyboard.bits(), 0);
        assert!(!unfocused.mouse_left);

        app.host.mount_floppy(&vec![0; 1440 * 1024], false).unwrap();
        app.host.set_floppy_write_protected(true).unwrap();
        app.refresh();
        let mounted = app.media.floppy.unwrap();
        assert_eq!(mounted.unit, DriveUnit::A);
        assert!(mounted.inserted && mounted.write_protected && mounted.has_disk);
        let menu = build_menu(
            &MenuSnapshot {
                floppy: app.media.floppy,
                ..MenuSnapshot::default()
            },
            false,
        );
        let items = collect_items(&menu);
        assert!(items
            .iter()
            .any(|it| it.0 == ids::YUXING_PROTECT && it.2 && it.3));
        assert!(items.iter().any(|it| it.0 == ids::YUXING_SAVE && it.3));
        assert!(items.iter().any(|it| it.0 == ids::SB_OPEN && !it.3));
        assert!(items.iter().any(|it| it.0 == ids::FDS_EJECT && !it.3));
        let saved = app.host.save_state().unwrap();
        app.host.insert_floppy(false).unwrap();
        app.host.set_floppy_write_protected(false).unwrap();
        app.host.load_state(&saved).unwrap();
        app.refresh();
        assert_eq!(app.media.floppy, Some(mounted));
    }
}
