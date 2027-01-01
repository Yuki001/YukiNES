use yukines_core::{
    machine::Machine,
    mappers::registry,
    rom::{CartData, Cartridge},
    savestate::{StateReader, StateWriter},
};

fn board(id: u16) -> Cartridge {
    let mut data = CartData {
        mapper_number: id,
        nes2: true,
        battery: id == 595,
        prg_ram_size: 8192,
        prg: (0..32u8).flat_map(|bank| [bank; 16384]).collect(),
        chr: vec![0; 65536],
        ..Default::default()
    };
    let mapper = registry::create_mapper(&mut data).unwrap();
    let mut cart = Cartridge::new(data, mapper);
    cart.power_on();
    cart
}

fn restore(c: &Cartridge) -> Cartridge {
    let mut w = StateWriter::new();
    c.save_state(&mut w);
    let mut fresh = board(c.data.mapper_number);
    fresh
        .load_state(&mut StateReader::new(&w.into_bytes()), 14)
        .unwrap();
    fresh
}

#[test]
fn pal_cpu_steps_match_individual_ppu_dots_across_irq_and_frame_edges() {
    use yukines_core::{cpu::Cpu6502, Bus};

    let setup = || {
        let mut bus = Bus::new(board(268), None, Machine::Pal);
        bus.cart.data.prg.fill(0xea); // NOP, two cycles for all five phases.
        bus.cpu_write(0x2001, 0x18, 0);
        bus.cpu_write(0xc000, 1, 0);
        bus.cpu_write(0xc001, 0, 0);
        bus.cpu_write(0xe001, 0, 0);
        bus
    };
    let (mut bus, mut reference) = (setup(), setup());
    let mut cpu = Cpu6502::new();
    cpu.pc = 0x8000;
    let mut dots = 0;
    let mut irqs = 0;
    for _ in 0..17_000 {
        cpu.step(&mut bus);
        while dots < cpu.cycle * 16 / 5 {
            reference.ppu.tick(&mut reference.cart, None);
            dots += 1;
        }
        assert_eq!(bus.ppu.scanline, reference.ppu.scanline);
        assert_eq!(bus.ppu.dot, reference.ppu.dot);
        assert_eq!(bus.cart.irq_line(), reference.cart.irq_line());
        if reference.cart.irq_line() {
            irqs += 1;
            for b in [&mut bus, &mut reference] {
                b.cpu_write(0xe000, 0, cpu.cycle);
                b.cpu_write(0xe001, 0, cpu.cycle);
            }
        }
    }
    assert!(irqs >= 120);
    assert_eq!(bus.ppu.frame_count, 1);
    assert!(bus.ppu.raw_pixels == reference.ppu.raw_pixels);
}

#[test]
fn multicart_clock_dispatch_matches_unconditional_ticks() {
    check_clock_dispatch(&[
        (268, 0),
        (342, 0x06),
        (342, 0x0f),
        (342, 0x11),
        (342, 0x14),
        (342, 0x34),
        (446, 0x81),
        (468, 0x00),
        (468, 0x70),
        (468, 0x80),
        (468, 0xa0),
        (468, 0xe0),
    ]);
}

#[test]
fn cpu_clocked_and_pattern_latched_boards_match_unconditional_ppu_clocks() {
    check_clock_dispatch(&[
        (9, 0),
        (10, 0),
        (19, 0),
        (21, 0),
        (22, 0),
        (23, 0),
        (24, 0),
        (25, 0),
        (26, 0),
        (69, 0),
        (85, 0),
        (210, 0),
    ]);
}

#[test]
fn discrete_latches_match_unconditional_ppu_clocks() {
    // Address and data latches, Sachen and TXC still perform their pattern
    // and nametable accesses. Only the empty address observer is optional.
    let ids = [
        13, 29, 36, 38, 39, 54, 58, 59, 61, 63, 70, 78, 86, 87, 89, 92, 93, 97, 101, 107, 113,
        132, 133, 135, 136, 137, 138, 139, 140, 141, 144, 145, 146, 147, 148, 149, 150, 152,
        160, 172, 173, 179, 180, 184, 200, 201, 202, 203, 204, 212, 214, 217, 227, 229, 231,
        240, 241, 243, 261, 271, 288, 290, 299, 300, 336, 338, 349, 381, 385, 402, 409, 415,
        429, 435, 459, 462, 464, 477, 481, 488, 517, 538, 541, 739, 763,
    ];
    for id in ids {
        let cart = board(id);
        assert!(!cart.mapper.observes_ppu_bus(), "mapper {id}");
        assert!(!restore(&cart).mapper.observes_ppu_bus(), "restored mapper {id}");
    }
    check_clock_dispatch(&ids.map(|id| (id, 0)));
}

#[test]
fn color_dreams_ss88006_and_action52_match_unconditional_clocks() {
    for id in [11, 18, 228] {
        let cart = board(id);
        assert!(!cart.mapper.observes_ppu_bus());
        assert!(!restore(&cart).mapper.observes_ppu_bus());
    }
    check_clock_dispatch(&[(11, 0), (18, 0), (228, 0)]);
}

#[test]
fn taito_clock_selection_keeps_tc0350_irq_and_extended_mirroring() {
    for id in [33, 48, 80, 95, 207] {
        let cart = board(id);
        let needed = matches!(id, 48 | 95 | 207);
        assert_eq!(cart.mapper.observes_ppu_bus(), needed);
        assert_eq!(restore(&cart).mapper.observes_ppu_bus(), needed);
    }
    check_clock_dispatch(&[(33, 0), (48, 0), (80, 0), (95, 0), (207, 0)]);
}

fn check_clock_dispatch(cases: &[(u16, u8)]) {
    use yukines_core::Bus;

    // Drive both buses through CPU register writes. The reference keeps
    // observing every PPU dot and running every CPU timer, even when idle.
    for &(id, mode) in cases {
        let setup = || {
            let cart = if id == 446 { smd172b(2) } else { board(id) };
            let mut bus = Bus::new(cart, None, Machine::Ntsc);
            for (i, page) in bus.cart.data.chr.chunks_exact_mut(1024).enumerate() {
                page.fill(i as u8);
            }
            match id {
                342 => bus.cpu_write(0x5006, mode, 0),
                446 => bus.cpu_write(0x5000, mode, 0),
                468 => bus.cpu_write(0x5700, mode, 0),
                _ => {}
            }
            for (i, (addr, value)) in [
                (0x8000, 0),
                (0x8001, 0x80),
                (0xa000, 0),
                (0xb000, 3),
                (0xc000, 1),
                (0xc001, 0),
                (0xe001, 0),
            ]
            .into_iter()
            .enumerate()
            {
                bus.cpu_write(addr, value, 2 + 2 * i as i64);
            }
            match id {
                // Clock the pattern latches during background fetches.
                9 | 10 => {
                    for addr in 0x2000..0x3000 {
                        let tile = if addr & 1 == 0 { 0xfd } else { 0xfe };
                        bus.ppu.poke_nametable(&mut bus.cart, None, addr, tile);
                    }
                }
                18 => {
                    bus.cpu_write(0xe000, 3, 20);
                    bus.cpu_write(0xf000, 0, 22);
                    bus.cpu_write(0xf001, 1, 24);
                }
                19 => {
                    bus.cpu_write(0x5000, 0x80, 20);
                    bus.cpu_write(0x5800, 0xff, 22);
                }
                48 => {
                    bus.cpu_write(0xc000, 0xfe, 20);
                    bus.cpu_write(0xc001, 0, 22);
                    bus.cpu_write(0xc002, 0, 24);
                }
                95 => {
                    bus.cpu_write(0x8000, 0, 20);
                    bus.cpu_write(0x8001, 0x20, 22);
                }
                207 => bus.cpu_write(0x7ef0, 0x80, 20),
                _ => {}
            }
            bus.ppu.scanline = 125;
            bus
        };
        let (mut fast, mut full) = (setup(), setup());
        let initial_mirroring = fast.cart.data.mirroring;
        let mut changed_mirroring = false;
        for cycle in 0..4500 {
            if cycle % 500 == 0 {
                for bus in [&mut fast, &mut full] {
                    bus.cpu_write(0x2001, 0, cycle);
                    bus.cpu_write(0x2006, 0x0f, cycle);
                    bus.cpu_write(0x2006, if cycle % 1000 == 0 { 0xe8 } else { 0xd8 }, cycle);
                }
            } else if cycle % 500 == 8 {
                fast.cpu_write(0x2001, 0x18, cycle);
                full.cpu_write(0x2001, 0x18, cycle);
            }
            fast.tick_cart();
            full.cart
                .mapper
                .cpu_tick(&mut full.cart.data, &Default::default());
            for _ in 0..3 {
                fast.tick_ppu();
                full.ppu.tick(&mut full.cart, None);
                assert_eq!(
                    fast.cart.irq_line(),
                    full.cart.irq_line(),
                    "{id} {mode:x} {cycle}"
                );
                assert_eq!(fast.cart.data.mirroring, full.cart.data.mirroring);
                changed_mirroring |= fast.cart.data.mirroring != initial_mirroring;
            }
        }
        if matches!(id, 18 | 48) {
            assert!(fast.cart.irq_line());
        }
        if matches!(id, 95 | 207) {
            assert!(changed_mirroring, "mapper {id}");
        }
        let snapshot = |bus: &Bus| {
            let mut w = StateWriter::new();
            bus.cart.save_state(&mut w);
            bus.ppu.save_state(&mut w);
            w.into_bytes()
        };
        assert!(snapshot(&fast) == snapshot(&full), "{id} {mode:x}");
        assert!(fast.ppu.raw_pixels == full.ppu.raw_pixels, "{id} {mode:x}");
    }
}

#[test]
fn blazepro_switches_between_latched_chr_scanline_split_and_cpu_timer() {
    let mut bus = yukines_core::Bus::new(board(468), None, Machine::Ntsc);
    for (i, page) in bus.cart.data.chr.chunks_exact_mut(4096).enumerate() {
        page.fill(i as u8);
    }
    let read = |bus: &mut yukines_core::Bus| bus.cart.ppu_read(0, &Default::default());
    bus.cpu_write(0x5700, 0, 0);
    assert!(!bus.cart.mapper.wants_cpu_tick());
    bus.cpu_write(0x8000, 1, 0);
    for _ in 0..2 {
        assert!(bus.cart.mapper.wants_cpu_tick());
        bus.tick_cart();
    }
    assert!(!bus.cart.mapper.wants_cpu_tick());
    bus.cpu_write(0x5700, 0x40, 0);
    assert!(!bus.cart.mapper.wants_cpu_tick());
    for mode in [0x80, 0xa0] {
        bus.cpu_write(0x5700, mode, 0);
        bus.cpu_write(0xb000, 3, 0);
        bus.cpu_write(0xc000, 4, 0);
        let mut state = StateWriter::new();
        bus.cart.save_state(&mut state);
        bus.cpu_write(0x5700, 0x40, 0);
        bus.cart
            .load_state(&mut StateReader::new(state.as_bytes()), 14)
            .unwrap();
        // During forced blank the two address writes drive the bus after
        // the delayed update, far away from the rendered HBlank edge.
        bus.ppu.scanline = 10;
        bus.ppu.dot = 40;
        for (low, bank) in [(0xe8, 4), (0xd8, 3)] {
            bus.cpu_write(0x2006, 0x0f, 0);
            bus.cpu_write(0x2006, low, 0);
            for _ in 0..4 {
                bus.tick_ppu();
            }
            assert_eq!(read(&mut bus), bank);
        }
    }

    bus.cpu_write(0x5700, 0xe0, 0);
    bus.cpu_write(0x5000, 0x80, 0);
    for (line, bank) in [(127, 0), (128, 1), (240, 0)] {
        bus.ppu.scanline = line;
        bus.ppu.dot = 0;
        bus.tick_ppu();
        assert_eq!(read(&mut bus), bank);
    }
    bus.cpu_write(0x5700, 0x70, 0);
    bus.cpu_write(0xa000, 0, 0);
    for _ in 0..4095 {
        bus.tick_cart();
    }
    assert!(!bus.cart.irq_line());
    bus.tick_cart();
    assert!(bus.cart.irq_line());
    bus.cpu_write(0x5700, 0x40, 0);
    assert!(!bus.cart.irq_line());
}

#[test]
fn blazepro_disconnects_lf36_irq_on_mode_change() {
    let mut c = board(468);
    c.cpu_write_exp(0x5700, 0x70, &Default::default());
    c.cpu_write(0xa000, 0, &Default::default());
    for _ in 0..4096 {
        c.mapper.cpu_tick(&mut c.data, &Default::default());
    }
    assert!(c.mapper.irq_line());
    let mut c = restore(&c);
    assert!(c.mapper.irq_line());
    c.cpu_write_exp(0x5700, 0, &Default::default());
    assert!(!c.mapper.irq_line());
    assert!(!restore(&c).mapper.irq_line());
}

#[test]
fn flash_survives_battery_reload_into_fresh_cart() {
    for id in [406, 451, 595] {
        let mut c = board(id);
        assert!(c.data.battery);
        if id == 595 {
            c.data.prg[23] = 0xad;
        } else {
            let mut blocks = c.mapper.get_battery_blocks();
            blocks[0][23] = 0xad;
            c.mapper.set_battery_blocks(&blocks);
        }
        assert_eq!(
            restore(&c).cpu_read(0x8017, &Default::default()),
            0xad,
            "{id}"
        );
        let bytes = c.battery_bytes();
        let mut fresh = board(id);
        fresh.load_battery_bytes(&bytes).unwrap();
        assert_eq!(fresh.battery_bytes(), bytes);
        assert_eq!(fresh.cpu_read(0x8017, &Default::default()), 0xad, "{id}");
    }
}

fn sample(c: &mut Cartridge) -> f32 {
    c.mapper.audio_clock(Machine::Ntsc);
    c.mapper.mix_expansion_audio(&c.data, &[1.0; 32])
}

#[test]
fn msm6585_consumes_high_then_low_and_restores_pending_nibble() {
    let mut c = board(594);
    c.cpu_write_exp(0x5001, 0xc0, &Default::default());
    for _ in 0..512 {
        c.cpu_write_exp(0x5000, 0x7f, &Default::default());
    }
    assert_eq!(c.cpu_read_exp(0x5000, &Default::default()), 0);
    for _ in 0..55 {
        sample(&mut c);
    }
    assert_eq!(c.cpu_read_exp(0x5000, &Default::default()), 0);
    assert!(sample(&mut c) > 0.0);
    assert_eq!(c.cpu_read_exp(0x5000, &Default::default()), 0x40);
    let mut other = restore(&c);
    for _ in 0..56 {
        assert_eq!(sample(&mut c), sample(&mut other));
    }
    assert!(sample(&mut other) < 0.0);
}

#[test]
fn fds_conversions_mix_wave_and_resume_at_same_phase() {
    for id in [108, 142, 303, 305, 306, 307, 309, 347, 353, 359, 535, 539, 540, 548] {
        let mut c = board(id);
        assert!(c.mapper.wants_audio_clock());
        c.cpu_write_exp(0x4089, 128, &Default::default());
        for i in 0..64 {
            c.cpu_write_exp(0x4040 + i, i as u8, &Default::default());
        }
        for (addr, v) in [(0x4089, 0), (0x4080, 0xa0), (0x4082, 0xff), (0x4083, 15)] {
            c.cpu_write_exp(addr, v, &Default::default());
        }
        assert!((0..300).any(|_| sample(&mut c) != 0.0), "{id}");
        let mut other = restore(&c);
        for _ in 0..256 {
            assert_eq!(sample(&mut c), sample(&mut other), "{id}");
        }
    }
}

#[test]
fn legacy_mapper_state_leaves_following_peripheral_data_intact() {
    for (id, tag) in [(594, b"MSM6"), (595, b"PRGD")] {
        let mut c = board(id);
        let mut w = StateWriter::new();
        c.save_state(&mut w);
        let mut data = w.into_bytes();
        let offset = data.windows(4).rposition(|bytes| bytes == tag).unwrap();
        data.truncate(offset);
        data.extend_from_slice(&[0x42; 16]);
        let mut r = StateReader::new(&data);
        c.load_state(&mut r, 14).unwrap();
        assert_eq!(r.remaining(), 16);
    }
}

fn smd172b(submapper: u8) -> Cartridge {
    let mut data = CartData {
        mapper_number: 446,
        submapper,
        nes2: true,
        battery: true,
        prg_ram_size: 16384,
        prg_ram_save_size: 16384,
        prg: (0..64u8).flat_map(|n| [n; 8192]).collect(),
        chr: (0..64u8).flat_map(|n| [n; 4096]).collect(),
        ..Default::default()
    };
    let mapper = registry::create_mapper(&mut data).unwrap();
    let mut cart = Cartridge::new(data, mapper);
    cart.power_on();
    cart
}

#[test]
fn smd172b_battery_only_preserves_nonvolatile_pages() {
    let mut cart = smd172b(0);
    for page in 0..4 {
        cart.reset();
        cart.cpu_write_exp(0x5005, page, &Default::default());
        cart.cpu_write_exp(0x5000, 0x81, &Default::default());
        cart.cpu_write_wram(0x6000, 0x5a + page, &Default::default());
        assert_eq!(cart.cpu_read_wram(0x6000, &Default::default()), 0x5a + page);
    }
    let mut fresh = smd172b(0);
    fresh.load_battery_bytes(&cart.battery_bytes()).unwrap();
    for page in 0..4 {
        fresh.reset();
        fresh.cpu_write_exp(0x5005, page, &Default::default());
        fresh.cpu_write_exp(0x5000, 0x81, &Default::default());
        assert_eq!(
            fresh.cpu_read_wram(0x6000, &Default::default()),
            if page < 2 { 0x5a + page } else { 0 }
        );
    }
}

#[test]
fn smd172b_mmc3_clocks_once_on_rendered_hblank_after_mode_switch_and_restore() {
    let mut bus = yukines_core::bus::Bus::new(smd172b(2), None, Machine::Ntsc);
    bus.cpu_write(0x5000, 0x81, 0);
    bus.cpu_write(0xc000, 1, 0);
    bus.cpu_write(0xc001, 0, 0);
    bus.cpu_write(0xe001, 0, 0);
    bus.ppu.scanline = 20;
    bus.ppu.dot = 259;
    bus.tick_ppu(); // Forced blank must not consume the reload.
    bus.cpu_write(0x2001, 0x18, 0);
    for _ in 0..341 {
        bus.tick_ppu();
    }
    assert!(!bus.cart.mapper.irq_line());
    let mut state = StateWriter::new();
    bus.cart.save_state(&mut state);
    for restore in [false, true] {
        if restore {
            bus.cart.reset();
            bus.cart.load_state(&mut StateReader::new(state.as_bytes()), 14).unwrap();
        }
        bus.ppu.scanline = 22;
        bus.ppu.dot = 256;
        for _ in 0..3 {
            bus.tick_ppu();
            assert!(!bus.cart.mapper.irq_line());
        }
        bus.tick_ppu();
        assert!(bus.cart.mapper.irq_line());
    }
}

#[test]
fn smd172b_uses_the_restored_pnrom_selector_for_forced_blank_addresses() {
    use yukines_core::Bus;

    let mut source = smd172b(1);
    source.cpu_write_exp(0x5000, 0x89, &Default::default());
    for (addr, bank) in [(0xb000, 3), (0xc000, 4), (0xd000, 6), (0xe000, 7)] {
        source.cpu_write(addr, bank, &Default::default());
    }
    let mut state = StateWriter::new();
    source.save_state(&mut state);

    // The saved circuit is authoritative even when the cartridge header was
    // corrected between saving and loading. No rendering or HBlank is needed.
    for submapper in [1, 2] {
        let mut bus = Bus::new(smd172b(submapper), None, Machine::Ntsc);
        bus.cart.load_state(&mut StateReader::new(state.as_bytes()), 14).unwrap();
        bus.ppu.scanline = 20;
        bus.ppu.dot = 30;
        for (address, lo, hi) in [(0x0fe8, 4, 6), (0x1fe8, 4, 7), (0x0fd8, 3, 7), (0x1fd8, 3, 6)] {
            bus.cpu_write(0x2006, (address >> 8) as u8, 0);
            bus.cpu_write(0x2006, address as u8, 0);
            for _ in 0..3 {
                bus.tick_ppu();
            }
            assert_eq!(bus.cart.ppu_read(0, &Default::default()), lo);
            assert_eq!(bus.cart.ppu_read(0x1000, &Default::default()), hi);
        }
    }
}

#[test]
fn smd172b_pnrom_latches_keep_switching_after_restore() {
    let mut c = smd172b(1);
    assert!(c.mapper.clocks_only_on_hblank());
    c.cpu_write_exp(0x5000, 0x89, &Default::default());
    assert!(!c.mapper.clocks_only_on_hblank());
    for (addr, bank) in [(0xb000, 3), (0xc000, 4), (0xd000, 6), (0xe000, 7)] {
        c.cpu_write(addr, bank, &Default::default());
    }
    c.ppu_clock(0xfe8, &Default::default());
    let mut w = StateWriter::new();
    c.save_state(&mut w);
    let mut fresh = smd172b(1);
    fresh
        .load_state(&mut StateReader::new(&w.into_bytes()), 14)
        .unwrap();
    for (addr, lo, hi) in [(0x1fe8, 4, 7), (0xfd8, 3, 7), (0x1fd8, 3, 6)] {
        fresh.ppu_clock(addr, &Default::default());
        assert_eq!(fresh.ppu_read(0, &Default::default()), lo);
        assert_eq!(fresh.ppu_read(0x1000, &Default::default()), hi);
    }
}

#[test]
fn board_window_regressions_round_trip() {
    use yukines_tests::nes2_spec;
    let batch = nes2_spec::load_batch("mapper_regressions.json").unwrap();
    assert_eq!(batch.cases.len(), 53);
    for case in &batch.cases {
        nes2_spec::run_case(case).unwrap_or_else(|e| panic!("{}: {e}", case.name));
    }
}

#[test]
fn board_wram_survives_battery_reload() {
    fn make(id: u16) -> Cartridge {
        let size = if id == 543 { 65536 } else { 8192 };
        let mut data = CartData {
            mapper_number: id,
            nes2: true,
            battery: true,
            prg_ram_save_size: size,
            wram: vec![0; size],
            prg: vec![0xff; 524288],
            chr: vec![0; 32768],
            ..Default::default()
        };
        let mapper = registry::create_mapper(&mut data).unwrap();
        let mut cart = Cartridge::new(data, mapper);
        cart.power_on();
        cart.cpu_write(0xa001, 0x80, &Default::default());
        if id == 373 {
            for value in [0, 0, 0, 64] {
                cart.cpu_write_wram(0x6000, value, &Default::default());
            }
        } else if id == 392 {
            cart.cpu_write_wram(0x6000, 16, &Default::default());
        }
        cart
    }
    for id in [373, 392, 523, 543] {
        let mut cart = make(id);
        cart.cpu_write_wram(0x6134, 0x5a, &Default::default());
        let mut fresh = make(id);
        fresh.load_battery_bytes(&cart.battery_bytes()).unwrap();
        assert_eq!(
            fresh.cpu_read_wram(0x6134, &Default::default()),
            0x5a,
            "mapper {id}"
        );
        let mut w = StateWriter::new();
        fresh.save_state(&mut w);
        let mut other = make(id);
        other
            .load_state(&mut StateReader::new(&w.into_bytes()), 14)
            .unwrap();
        assert_eq!(
            other.cpu_read_wram(0x6134, &Default::default()),
            0x5a,
            "mapper {id}"
        );
    }
}

#[test]
fn dsound_adpcm_delivers_each_dac_write_once() {
    let mut bus = yukines_core::Bus::new(board(551), None, Machine::Ntsc);
    bus.cpu_write(0x5800, 0x1f, 3);
    assert_eq!(bus.apu.dmc_counter, 127);
    assert_eq!(bus.cart.mapper.take_pcm_sample(), None);
    bus.cpu_write(0x5800, 0x17, 6);
    assert_eq!(bus.apu.dmc_counter, 0);

    let mut cart = board(551);
    cart.cpu_write_exp(0x5800, 0x1f, &Default::default());
    let mut fresh = restore(&cart);
    for c in [&mut cart, &mut fresh] {
        assert_eq!(c.mapper.take_pcm_sample(), Some(0xff));
        assert_eq!(c.mapper.take_pcm_sample(), None);
        c.cpu_write_exp(0x5800, 0x17, &Default::default());
        assert_eq!(c.mapper.take_pcm_sample(), Some(0));
        c.cpu_write_exp(0x5800, 0, &Default::default());
        assert_eq!(c.mapper.take_pcm_sample(), None);
    }
}
