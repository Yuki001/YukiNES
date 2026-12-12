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
    for id in [303, 305, 306, 307, 309, 347, 353, 359, 535, 539, 540, 548] {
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
    for (id, tag) in [(594, b"MSM6"), (595, b"PRGF")] {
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
