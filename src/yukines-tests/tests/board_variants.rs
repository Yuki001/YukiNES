//! Board-specific bus behavior and save state continuity.
use yukines_core::{mappers::PpuBusCtx, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

#[test]
fn board_variants() {
    for name in [
        "m016_lz93d50_high_writes",
        "m330_sango_nvram",
        "m559_subor_nvram",
        "m099_chr_ram_follows_out2",
        "m280_pattern_rom_stays_read_only",
        "m289_pattern_rom_stays_read_only",
        "m310_pattern_rom_stays_read_only",
        "m375_pattern_rom_stays_read_only",
        "m005_mmc5_write_only_bus",
        "m005_mmc5_ppuctrl_mirrors",
        "m005_mmc5_single_socket",
        "m005_mmc5_two_sockets",
        "m030_unrom512_flash",
        "m682_rainbow_flash",
        "m024_vrc6_chr_pairing_and_cycle_irq",
        "m026_vrc6_chr_pairing_and_cycle_irq",
        "m004_wram_protect",
        "m004_mmc6_disabled_half",
        "m004_tfrom_mirror",
        "m004_mc_acc_edges",
        "m004_nec_zero_latch",
        "m004_sub6_wram",
        "m223_fs309",
        "m442_golden_key_512k",
        "m469_blazepro",
        "m479_coolx",
        "m496_onebus",
        "m497_logo",
        "m532_china_er_san2",
        "m593_pmmc3",
        "m604_dance",
    ] {
        yukines_tests::nes2_spec::assert_case_passes("extended/board_variants.json", name);
    }
}

fn image(mapper: u16) -> Vec<u8> {
    let mut rom = build(Spec {
        mapper,
        prg_banks16k: if mapper == 469 { 64 } else { 32 },
        chr_banks8k: if matches!(mapper, 532 | 593) { 32 } else { 0 },
        prg_ram_byte10: if mapper == 496 { 0x20 } else { 9 },
        battery: mapper == 496,
        vertical: true,
        ..Spec::default()
    });
    if mapper == 496 {
        rom[7] |= 3;
        rom[13] = 10;
    }
    rom
}

fn load(rom: &[u8]) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(rom, "board.nes").unwrap();
    e
}

fn resume(e: &mut Emulator, rom: &[u8]) -> Emulator {
    let mut fresh = load(rom);
    fresh.load_state(&e.save_state().unwrap()).unwrap();
    fresh
}

fn write(e: &mut Emulator, addr: u16, v: u8) {
    e.bus_mut().cpu_write(addr, v, 0);
}
fn read(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}
fn tick(e: &mut Emulator, n: usize) {
    for _ in 0..n {
        e.bus_mut().tick_cart();
    }
}

#[test]
fn blazepro_pointer_wrap_side_flip_and_repeat_timer() {
    let mut rom = image(469);
    rom[16 + 0x7fffb] = 0xab;
    rom[16 + 0x38000] = 0xcd;
    rom[16 + 0xb8000] = 0xef;
    let mut e = load(&rom);
    write(&mut e, 0x5110, 2);
    write(&mut e, 0x5100, 0);
    assert_eq!(read(&mut e, 0x5103), 0xab);
    for _ in 0..5 {
        write(&mut e, 0x5102, 0);
    }
    assert_eq!(read(&mut e, 0x5103), 0xcd);
    tick(&mut e, 1_789_772 * 3);
    assert_eq!(read(&mut e, 0x5032), 0);
    tick(&mut e, 50_000);
    assert_eq!(read(&mut e, 0x5032), 5);
    tick(&mut e, 49_999);
    let mut e = resume(&mut e, &rom);
    assert_eq!(read(&mut e, 0x5032), 5);
    tick(&mut e, 1);
    assert_eq!(read(&mut e, 0x5032), 0);
    assert_eq!(read(&mut e, 0x5103), 0xef);
    write(&mut e, 0x5020, 1);
    write(&mut e, 0x5022, 3);
    tick(&mut e, 1);
    let mut e = resume(&mut e, &rom);
    for _ in 0..2 {
        assert!(!e.cart().irq_line());
        tick(&mut e, 1);
        assert!(e.cart().irq_line());
        assert_eq!(read(&mut e, 0x5030), 1);
        tick(&mut e, 1);
    }
    write(&mut e, 0x5022, 0);
    tick(&mut e, 2);
    assert!(!e.cart().irq_line());
}

#[test]
fn coolx_ram_banks_protection_and_extract_mirroring() {
    use yukines_core::ppu::Mirroring;
    let mut rom = image(479);
    rom[8] |= 0x10;
    let mut e = load(&rom);
    let ctx = PpuBusCtx::default();
    write(&mut e, 0xa000, 1);
    assert_eq!(e.cart().data.mirroring, Mirroring::SingleHigh);
    write(&mut e, 0xa000, 2);
    assert_eq!(e.cart().data.mirroring, Mirroring::Vertical);
    write(&mut e, 0x6000, 32);
    e.cart_mut().ppu_write(0, 0x34, &ctx);
    write(&mut e, 0x4ff3, 0xc1);
    write(&mut e, 0x6000, 33);
    e.cart_mut().ppu_write(0, 0x56, &ctx);
    let mut e = resume(&mut e, &rom);
    assert_eq!(e.cart_mut().ppu_read(0, &ctx), 0x34);
    assert_eq!(read(&mut e, 0x6000), 33);
    write(&mut e, 0x4ff3, 0);
    assert_eq!(read(&mut e, 0x6000), 32);
    rom[8] |= 0x20;
    let mut e = load(&rom);
    write(&mut e, 0x8000, 6);
    write(&mut e, 0x8001, 9);
    assert_eq!(read(&mut e, 0x8000), 36);
    assert_eq!(read(&mut e, 0xe000), 39);
}

#[test]
fn logo_nametable_latch_ignores_writes_peeks_and_unaligned_reads() {
    let rom = image(497);
    let mut e = load(&rom);
    let ctx = PpuBusCtx::default();
    write(&mut e, 0x8000, 2);
    for page in 0..4 {
        e.cart_mut().read_nt(page << 8, &ctx);
        e.cart_mut().ppu_write(0x1000, page as u8 + 10, &ctx);
    }
    e.cart_mut().write_nt(0x100, 73);
    assert_eq!(e.cart_mut().peek_nt(0x900, &ctx), 73);
    e.cart_mut().read_nt(0x201, &ctx);
    let mut e = resume(&mut e, &rom);
    assert_eq!(e.cart_mut().ppu_read(0x1000, &ctx), 13);
    write(&mut e, 0xffff, 3);
    assert_eq!(e.cart_mut().ppu_read(0x1000, &ctx), 0);
    assert_eq!(e.cart_mut().read_nt(0x900, &ctx), 73);
    assert_eq!(e.cart_mut().ppu_read(0x1000, &ctx), 11);
}

#[test]
fn pmmc3_irq_counts_filtered_edges_and_zero_cancels() {
    let rom = image(593);
    let mut e = load(&rom);
    let ctx = PpuBusCtx::default();
    let edge = |e: &mut Emulator| {
        for _ in 0..16 {
            e.cart_mut().ppu_clock(0, &ctx);
        }
        e.cart_mut().ppu_clock(0x1000, &ctx);
    };
    write(&mut e, 0xe888, 2);
    edge(&mut e);
    let mut e = resume(&mut e, &rom);
    e.cart_mut().ppu_clock(0x1000, &ctx);
    assert!(!e.cart().irq_line());
    edge(&mut e);
    assert!(e.cart().irq_line());
    write(&mut e, 0xefff, 0);
    edge(&mut e);
    assert!(!e.cart().irq_line());
    write(&mut e, 0xe000, 1);
    edge(&mut e);
    assert!(e.cart().irq_line());
}

#[test]
fn vt369_outer_bank_controls_prg_and_pattern_tables() {
    use yukines_core::{
        bus::Bus,
        machine::Machine,
        mappers::registry,
        rom::{CartData, ConsoleKind},
        Cartridge,
    };
    let mut data = CartData {
        prg: vec![0; 32 << 20],
        mapper_number: 496,
        console_kind: ConsoleKind::Vt369,
        ..CartData::default()
    };
    data.prg[16 << 20] = 0x63;
    let mapper = registry::create_mapper(&mut data).unwrap();
    let mut bus = Bus::new(Cartridge::new(data, mapper), None, Machine::Ntsc);
    for (outer, tag) in [(1, 0x63), (2, 0), (3, 0x63)] {
        bus.cpu_write(0x4142, outer, 0);
        assert_eq!(bus.cpu_read(0x8000, 0), tag);
        assert_eq!(bus.cart.ppu_read(0, &PpuBusCtx::default()), tag);
    }
}

fn command(e: &mut Emulator, bytes: &[u8]) {
    for &b in bytes {
        write(e, 0x414a, (b & 0xf0) | 4);
        assert_eq!(read(e, 0x414b) & 2, 2);
        write(e, 0x414a, b << 4);
        assert_eq!(read(e, 0x414b) & 2, 0);
    }
}

fn response(e: &mut Emulator, delay: usize) -> u8 {
    tick(e, delay);
    let mut byte = 0;
    for bit in 0..8 {
        let pins = read(e, 0x414b);
        assert_eq!((pins >> 1) & 1, 1 - (bit & 1));
        byte = byte << 1 | ((pins >> 3) & 1);
        write(e, 0x414a, if bit & 1 == 0 { 4 } else { 0 });
    }
    byte
}

#[test]
fn vt369_rejected_gpio_state_cannot_replace_live_eeprom() {
    let mut e = load(&image(496));
    e.cart_mut().data.wram[..256].fill(0x24);
    let mut truncated = e.save_state().unwrap();
    // Remove the final GPIO byte, leaving the fixed VT register suffix valid.
    let suffix = 1 + 0x800 + 1 + 2 * 256 + 2 + b"VT14".len();
    truncated.remove(truncated.len() - suffix - 1);
    e.step_frame();
    e.cart_mut().data.wram[..256].fill(0x81);
    let before = e.save_state_with_lag().unwrap();
    let battery = e.cart().battery_bytes();
    let mut damaged = before.clone();
    let flags = damaged.len() - suffix - 1;
    assert_eq!(&damaged[flags - 12..flags - 8], b"LAGC");
    damaged[flags] = 0x40;
    for state in [truncated, damaged] {
        assert!(e.load_state(&state).is_err());
        assert_eq!(e.cart().battery_bytes(), battery);
        assert_eq!(e.save_state_with_lag().unwrap(), before);
    }
}

#[test]
fn vt369_parallel_poll_requires_ready_input_on_d3() {
    let rom = image(496);
    let mut e = load(&rom);
    write(&mut e, 0x4148, 0xf4);
    command(&mut e, &[0]);
    tick(&mut e, 49);
    assert_eq!(read(&mut e, 0x414b) & 2, 0);
    let finish = |e: &mut Emulator| {
        e.bus_mut().ppu.scanline = 239;
        e.bus_mut().ppu.dot = 340;
        e.bus_mut().tick_ppu();
    };
    finish(&mut e);
    assert_eq!(e.lag_count(), 1);
    tick(&mut e, 1);
    write(&mut e, 0x4148, 0xfc);
    assert_eq!(read(&mut e, 0x414b) & 2, 2);
    finish(&mut e);
    assert_eq!(e.lag_count(), 2);
    let mut e = resume(&mut e, &rom);
    write(&mut e, 0x4148, 0xf4);
    assert_eq!(read(&mut e, 0x414b) & 2, 2);
    finish(&mut e);
    assert!(!e.last_frame_lagged());
}

#[test]
fn vt369_inverter_eeprom_mouse_and_partial_command_resume() {
    let rom = image(496);
    let mut e = load(&rom);
    assert!(e.bus().input.has_mouse());
    write(&mut e, 0x4148, 0xf4);
    command(&mut e, &[0x55, 0xaa, 2, 0x61]);
    tick(&mut e, 49);
    assert_eq!(read(&mut e, 0x414b) & 2, 0);
    let mut e = resume(&mut e, &rom);
    assert_eq!(response(&mut e, 1), 0x4e);
    command(&mut e, &[0xa, 0xd3]);
    let mut e = resume(&mut e, &rom);
    command(&mut e, &[0x87, 0xb, 0xd3]);
    assert_eq!(response(&mut e, 50), 0x87);
    let mut restored = load(&rom);
    restored
        .cart_mut()
        .load_battery_bytes(&e.cart().battery_bytes())
        .unwrap();
    write(&mut restored, 0x4148, 0xf4);
    command(&mut restored, &[0xb, 0xd3]);
    assert_eq!(response(&mut restored, 50), 0x87);
    // EEPROM response reads on $414B must not cancel lag frames.
    restored.step_frame();
    assert_eq!(restored.lag_count(), 1);
    e.bus_mut().input.set_mouse(15, -10, true, false);
    let mut e = resume(&mut e, &rom);
    e.set_buttons1(0x41);
    command(&mut e, &[0]);
    assert_eq!(response(&mut e, 50), 0x82);
    assert_eq!(response(&mut e, 10), 0x80);
    assert_eq!(response(&mut e, 10), !54u8);
    assert_eq!(response(&mut e, 10), 79);
    // Command 0 pad+mouse response reads on $414B must count as an input poll.
    let lag_before = e.lag_count();
    e.step_frame();
    assert_eq!(e.lag_count(), lag_before);
    assert!(!e.last_frame_lagged());
}

#[test]
fn pc95_printer_retains_separate_streams_and_releases_busy_after_drain() {
    let rom = image(365);
    let mut e = load(&rom);
    let legacy = e.save_state().unwrap();
    for &b in b"ABC" {
        write(&mut e, 0x4900, b);
        write(&mut e, 0x4901, b);
    }
    write(&mut e, 0x4900, 0xff);
    assert_eq!(read(&mut e, 0x4902) & 0x80, 0);
    let mut e = resume(&mut e, &rom);
    let [a, b] = e.cart_mut().mapper.take_printer_output().unwrap();
    assert_eq!(a, [65, 66, 67, 255]);
    assert_eq!(b, b"ABC");
    for _ in 0..65536 {
        write(&mut e, 0x4901, 0);
    }
    assert_eq!(e.bus().peek(0x4902) & 0x80, 0x80);
    assert_eq!(read(&mut e, 0x4902) & 0x80, 0x80);
    assert_eq!(
        e.cart_mut().mapper.take_printer_output().unwrap()[1].len(),
        65536
    );
    assert_eq!(read(&mut e, 0x4902) & 0x80, 0);
    write(&mut e, 0x4901, 0x31);
    e.load_state(&legacy).unwrap();
    assert!(e.cart_mut().mapper.take_printer_output().unwrap()[1].is_empty());
}

#[test]
fn china_er_san2_chr_ram_nametable_alias_and_irq_saturation() {
    let mut rom = image(532);
    rom[11] = 7;
    let mut e = load(&rom);
    let ctx = PpuBusCtx::default();
    write(&mut e, 0x8000, 0xe4);
    e.cart_mut().ppu_write(0, 0x35, &ctx);
    assert_eq!(e.cart_mut().read_nt(0, &ctx), 0);
    write(&mut e, 0xc000, 0xe4);
    assert_eq!(e.cart_mut().read_nt(0, &ctx), 0x35);
    write(&mut e, 0xe800, 0x40);
    assert_eq!(e.cart_mut().ppu_read(0, &ctx), 0xe4);
    write(&mut e, 0x5000, 0xfe);
    write(&mut e, 0x5800, 0xff);
    let mut e = resume(&mut e, &rom);
    assert_eq!(read(&mut e, 0x5800), 0xff);
    tick(&mut e, 1);
    assert!(e.cart().irq_line());
    write(&mut e, 0x5000, 0xff);
    tick(&mut e, 2);
    assert!(!e.cart().irq_line());
    write(&mut e, 0x5000, 0xfe);
    tick(&mut e, 1);
    assert!(e.cart().irq_line());
    assert_eq!(e.cart_mut().read_nt(0, &ctx), 0x35);
}
