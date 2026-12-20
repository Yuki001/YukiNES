//! SMB2J conversions and alternate 810706 PRG chip order.
use yukines_core::{rom::unif, Emulator};
use yukines_tests::nes2_spec::{assert_case_passes, parse_json, synthesize_unif};
use yukines_tests::synthetic_rom::{build, Spec};

fn machine(mapper: u16, prg_banks16k: usize) -> Emulator {
    let mut rom = build(Spec {
        mapper,
        prg_banks16k,
        chr_banks8k: 0,
        ..Spec::default()
    });
    rom[11] = 7;
    for (i, page) in rom[16..].chunks_exact_mut(4096).enumerate() {
        page.fill(i as u8);
    }
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_save_battery = false;
    e.load_rom_from_bytes(&rom, "conversion.nes").unwrap();
    e
}

#[test]
fn conversion_registers() {
    for name in ["m311_fixed_windows_and_timer", "m762_mirrored_group_first"] {
        assert_case_passes("extended/smb2jx_810706.json", name);
    }
}

#[test]
fn smb2j_uses_combined_prg_size_for_unif_routing() {
    for (chunks, mapper) in [("64", 304), ("64,15", 304), ("64,16", 311), ("96", 311)] {
        let spec = parse_json(&format!(
            r#"{{"board":"UNL-SMB2J","prg_chunks_kb":[{chunks}]}}"#
        ))
        .unwrap();
        let data = synthesize_unif(&spec).unwrap();
        let image = unif::parse(&data, "smb2j.unf").unwrap();
        assert_eq!(image.board.mapper_number(), mapper);
    }
}

#[test]
fn smb2jx_restores_timer_one_cycle_before_irq() {
    let mut e = machine(311, 5);
    let b = e.bus_mut();
    b.cpu_write(0x4022, 1, 0);
    assert_eq!(
        [0x5000, 0x5fff, 0x6000, 0x7fff, 0x8000, 0xffff].map(|a| b.peek(a)),
        [17, 17, 18, 19, 8, 15]
    );
    b.cpu_write(0x4122, 1, 0);
    for _ in 0..4096 {
        b.tick_cart();
    }
    let mut restored = machine(311, 5);
    restored.load_state(&e.save_state().unwrap()).unwrap();
    assert!(!restored.cart().irq_line());
    restored.bus_mut().tick_cart();
    assert!(restored.cart().irq_line());
    restored.bus_mut().cpu_write(0x4122, 1, 0);
    assert!(!restored.cart().irq_line());
    restored.reset();
    assert_eq!(restored.bus().peek(0x8000), 0);
    for _ in 0..4097 {
        restored.bus_mut().tick_cart();
    }
    assert!(!restored.cart().irq_line());
}

#[test]
fn chip_order_keeps_all_twenty_four_banks_reachable_after_load() {
    for (mapper, switched, mirrored) in [(589, 0, 16), (762, 8, 0)] {
        let mut e = machine(mapper, 24);
        e.bus_mut().cpu_write(0x8000, 8, 0);
        let mut other = machine(mapper, 24);
        other.load_state(&e.save_state().unwrap()).unwrap();
        let b = other.bus_mut();
        for page in 0..8u8 {
            b.cpu_write(0x8000 | (u16::from(page) * 2), 0, 0);
            assert_eq!(
                [0x8000, 0xc000].map(|a| b.peek(a)),
                [(mirrored + page) * 4; 2]
            );
            for group in [0, 8u8] {
                b.cpu_write(0x8000, 8, 0);
                b.cpu_write(0x8020 | (u16::from(group) * 2), page, 0);
                assert_eq!(b.peek(0x8000), (switched + group + page) * 4);
                assert_eq!(b.peek(0xc000), (switched + group + 7) * 4);
            }
            b.cpu_write(0x8000, 8, 0);
        }
    }
}

#[test]
#[ignore = "set SMB2J_UNIF and SMB2J_REFERENCE to the TONY-I UNIF and mapper 43 images"]
fn external_smb2j_conversions() {
    fn boot(data: &[u8], id: u16, crc: u32) -> Emulator {
        let mut e = Emulator::new();
        e.config.auto_patch = false;
        e.config.auto_save_battery = false;
        e.config.load_battery_from_disk = false;
        e.load_rom_from_bytes(data, "tony.nes").unwrap();
        assert_eq!(e.cart().data.mapper_number, id);
        assert_eq!(e.cart().data.rom_crc32, crc);
        e
    }

    const CRC: u32 = 0xEA76_82A9;
    let raw = std::fs::read(std::env::var_os("SMB2J_UNIF").unwrap()).unwrap();
    let reference = std::fs::read(std::env::var_os("SMB2J_REFERENCE").unwrap()).unwrap();
    let image = unif::parse(&raw, "tony.unif").unwrap();
    // Removing the container exercises the database's headerless lookup.
    let payload = [image.prg, image.chr].concat();
    let mut board = boot(&raw, 311, CRC);
    let mut db = boot(&payload, 311, CRC);
    let mut other = boot(&reference, 43, 0x8887_060A);
    let mut title = Vec::new();
    for frame in 1..=900 {
        let keys = match frame {
            121..=123 | 241..=243 => 8,
            301..=303 => 1,
            431..=462 | 520..=539 | 593..=624 | 790..=810 => 129,
            361..=900 => 128,
            _ => 0,
        };
        for emu in [&mut board, &mut db, &mut other] {
            emu.set_buttons1(keys);
            emu.step_frame();
        }
        if frame == 120 {
            title = board.framebuffer().to_vec();
        }
        assert!(
            board.framebuffer() == db.framebuffer(),
            "database, frame {frame}"
        );
        assert!(
            board.framebuffer() == other.framebuffer(),
            "mapper 43, frame {frame}"
        );
    }
    assert!(board.framebuffer() != title);
    let mut restored = boot(&raw, 311, CRC);
    restored.load_state(&board.save_state().unwrap()).unwrap();
    for _ in 0..60 {
        board.step_frame();
        restored.step_frame();
        assert!(board.framebuffer() == restored.framebuffer());
    }
    assert!(board.save_state().unwrap() == restored.save_state().unwrap());
}
