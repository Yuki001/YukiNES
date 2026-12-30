//! Computer boards which share iNES numbers with unrelated cartridges.
use yukines_core::{
    input::{ExpansionDevice, Key, KeyboardState, MouseKind},
    mappers::{registry::create_mapper, CpuBusCtx, PpuBusCtx},
    ppu::Mirroring,
    rom::{header_db::lookup_nes2_correction, CartData, Cartridge, RomQuirk},
    savestate::CURRENT_STATE_VERSION,
    Emulator, StateReader, StateWriter,
};

#[path = "learning_computers/firmware.rs"]
mod firmware;

const BT: u32 = 0xb430_0b49;
const BBK: u32 = 0xf370_4fc0;
const ZOSON: u32 = 0xbce1_b56c;
const PB: u32 = 0xe44a_c322;
const EDITOR: u32 = 0xd805_50ae;

// Mark each 4 KiB bank with its number. Only the opt-in tests use firmware.
fn image(mapper: u16, crc: u32, kib: usize) -> CartData {
    let pec = matches!(mapper, 164 | 257);
    let mut data = CartData {
        mapper_number: mapper,
        rom_crc32: crc,
        prg: vec![0; kib * 1024],
        chr: vec![0; 8192],
        chr_is_ram: true,
        chr_ram_size: 8192,
        prg_ram_size: 8192,
        nes2: pec,
        mirroring: if pec || matches!(mapper, 171 | 178) {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        },
        input_device: if pec { 0x24 } else { 0 },
        tv_system: if pec { 3 } else { 0 },
        ..Default::default()
    };
    for (i, bank) in data.prg.chunks_mut(4096).enumerate() {
        bank.fill(i as u8);
    }
    data
}

fn board(mut data: CartData) -> Cartridge {
    let mapper = create_mapper(&mut data).unwrap();
    let mut cart = Cartridge::new(data, mapper);
    cart.power_on();
    cart
}

fn snapshot(cart: &Cartridge) -> Vec<u8> {
    let mut w = StateWriter::new();
    cart.save_state(&mut w);
    w.into_bytes()
}

fn restore(mut fresh: Cartridge, source: &Cartridge) -> Cartridge {
    let bytes = snapshot(source);
    let mut r = StateReader::new(&bytes);
    fresh.load_state(&mut r, CURRENT_STATE_VERSION).unwrap();
    assert_eq!(r.remaining(), 0);
    assert!(snapshot(&fresh) == bytes);
    fresh
}

#[test]
fn pec9588_correction_requires_the_distributed_header_and_payload() {
    let mut h = [
        0x4e, 0x45, 0x53, 0x1a, 32, 0, 0x11, 8, 1, 0, 7, 7, 3, 0, 0, 0x24,
    ];
    for (banks, crc) in [(32, 0xfe31_765b), (32, 0x8e6b_53da), (16, PB)] {
        h[4] = banks;
        let fixed = lookup_nes2_correction(&h, || crc).unwrap();
        assert_eq!(fixed[4], banks);
        assert_eq!(&fixed[6..9], &[0x41, 0xa8, 0]);
        assert_eq!(&fixed[10..], &h[10..]);
        assert_eq!(lookup_nes2_correction(&h, || crc ^ 1), None);
        h[4] = 48 - banks;
        assert_eq!(lookup_nes2_correction(&h, || crc), None);
        h[4] = banks;
        for i in [5, 6, 7, 8, 10, 12, 15] {
            let mut changed = h;
            changed[i] ^= 0x10;
            assert_eq!(lookup_nes2_correction(&changed, || crc), None);
        }
    }
    assert_eq!(lookup_nes2_correction(&h, || 0xa385_b194), None);
}

#[test]
fn computer_profiles_leave_unrelated_boards_and_explicit_devices_alone() {
    for (mapper, crc, kib, device) in [
        (169, BT, 512, 0x26),
        (171, BBK, 1536, 0x26),
        (174, ZOSON, 128, 0x24),
        (178, 0x2d91_ec4a, 1024, 0x40),
    ] {
        let data = image(mapper, crc, kib);
        let cart = board(data.clone());
        assert_eq!(cart.data.tv_system, 3);
        assert_eq!(cart.data.input_device, device);
        let mut explicit = data;
        explicit.nes2 = true;
        explicit.input_device = 1;
        assert_eq!(board(explicit).data.input_device, 1);
        for other in [image(mapper, crc ^ 1, kib), image(mapper, crc, kib / 2)] {
            let cart = board(other);
            assert_eq!(cart.data.quirk, RomQuirk::None);
            assert_eq!(cart.data.input_device, 0);
        }
    }
    for (mapper, crc, kib) in [(257, EDITOR, 96), (257, 0xa385_b194, 256), (164, PB, 256)] {
        let mut data = image(mapper, crc, kib);
        data.submapper = 1;
        assert_eq!(board(data).data.quirk, RomQuirk::None);
        assert_eq!(board(image(mapper, crc, 128)).data.quirk, RomQuirk::None);
    }
}

#[test]
fn computer_snapshots_require_the_original_program() {
    for (mapper, first, second, kib) in [
        (169, 0x0a30_4c7a, 0xe797_6c10, 512),
        (257, 0x2bcd_4e88, 0xb16e_4f14, 128),
    ] {
        let source = snapshot(&board(image(mapper, first, kib)));
        let mut other = board(image(mapper, second, kib));
        other.data.wram[0] = 0xa5;
        for data in [&source[..], &source[8..]] {
            let mut r = StateReader::new(data);
            assert!(other.load_state(&mut r, CURRENT_STATE_VERSION).is_err());
            assert_eq!(other.data.wram[0], 0xa5);
        }
    }
}

#[test]
fn bbk_voice_banks_select_the_system_and_lesson_chips_independently() {
    let cpu = &CpuBusCtx::default();
    let make = || {
        let mut data = image(171, BBK, 1536);
        // Distinguish page $85 on the lesson chip from $05 on the base ROM.
        data.prg[0x85 * 8192] = 0xa5;
        board(data)
    };
    let mut c = make();
    assert_eq!(c.data.quirk, RomQuirk::BbkVoice);
    assert_eq!(c.cpu_read(0xfffc, cpu), 255);
    for (i, bank) in [0x85, 0xc5, 0x02, 0xbf].into_iter().enumerate() {
        c.cpu_write_exp(0x5000 + i as u16, bank, cpu);
        assert_eq!(c.cpu_read_exp(0x5000 + i as u16, cpu), bank);
    }
    let mut c = restore(make(), &c);
    for (i, page) in [10, 10, 4, 126].into_iter().enumerate() {
        let addr = 0x8000 + i as u16 * 8192;
        assert_eq!(c.cpu_read(addr, cpu), if i < 2 { 0xa5 } else { page });
        assert_eq!(c.peek_cpu(addr + 4096, cpu), page + 1);
    }
    c.reset();
    assert_eq!(c.cpu_read(0xfffc, cpu), 255);
}

#[test]
fn computer_speech_resumes_mid_frame_on_all_four_interfaces() {
    let cpu = &CpuBusCtx::default();
    // A repeated unvoiced frame, a silent frame, and end-of-speech.
    // The two codecs use different pitch widths.
    for (mapper, crc, kib, port, reset, mask, bytes) in [
        (
            171,
            BBK,
            1536,
            0x5007,
            0x5027,
            0x80,
            &[0xd6, 0x1b, 0, 0x0f][..],
        ),
        (
            169,
            BT,
            512,
            0x4600,
            0x410e,
            0x80,
            &[0xff, 0x32, 0xfc, 0x1b, 0x80, 7],
        ),
        (169, BT, 512, 0x4600, 0x410e, 0x80, &[0x1b, 0x80, 7]),
        (
            178,
            0x2d91_ec4a,
            1024,
            0x5800,
            0x5800,
            0x40,
            &[0x1b, 0x80, 7],
        ),
    ] {
        let make = || board(image(mapper, crc, kib));
        let mut c = make();
        c.cpu_write_exp(reset, 0, cpu);
        assert_eq!(c.cpu_read_exp(port, cpu) & mask, 0);
        for _ in 0..45000 {
            c.mapper.cpu_tick(&mut c.data, cpu);
        }
        assert_eq!(c.cpu_read_exp(port, cpu) & mask, mask);
        for &b in bytes {
            if bytes.len() == 3 {
                let prefix = if mapper == 169 { 0xc0 } else { 0x50 };
                c.cpu_write_exp(port, prefix | (b & 15), cpu);
                c.cpu_write_exp(port, prefix | (b >> 4), cpu);
            } else {
                c.cpu_write_exp(port, b, cpu);
            }
        }
        for _ in 0..5000 {
            c.mapper.cpu_tick(&mut c.data, cpu);
        }
        let mut copy = restore(make(), &c);
        let mut audible = false;
        for _ in 0..60000 {
            c.mapper.cpu_tick(&mut c.data, cpu);
            copy.mapper.cpu_tick(&mut copy.data, cpu);
            let sample = c.mapper.expansion_audio_level(&c.data);
            assert_eq!(sample, copy.mapper.expansion_audio_level(&copy.data));
            audible |= sample != 0.0;
        }
        assert!(audible, "mapper {mapper} bytes {bytes:02x?}");
        assert_eq!(c.mapper.expansion_audio_level(&c.data), 0.0);
        assert!(snapshot(&c) == snapshot(&copy));
    }
}

#[test]
fn batong_read_strobes_disk_ram_and_font_bands_round_trip() {
    let cpu = &CpuBusCtx::default();
    let ppu = &PpuBusCtx::default();
    let make = || {
        let mut c = board(image(169, BT, 512));
        c.data.misc_rom = vec![0x95; 32768];
        c
    };
    let mut c = make();
    assert_eq!(c.data.quirk, RomQuirk::Batong);
    assert_eq!(c.cpu_read(0xfffc, cpu), 7);
    c.cpu_write_exp(0x4500, 2, cpu);
    c.mapper.peek_cpu_exp(&c.data, 0x4103, cpu);
    assert_eq!(c.cpu_read(0x8000, cpu), 16);
    c.cpu_read_exp(0x4103, cpu);
    assert_eq!(c.cpu_read(0x8000, cpu), 0x95);
    c.cpu_write_exp(0x4102, 0xff, cpu);
    c.cpu_write_exp(0x4101, 0, cpu);
    c.cpu_write(0xfffe, 0xc6, cpu);
    c.cpu_write_exp(0x4500, 1, cpu);
    assert_eq!(c.cpu_read(0xfffe, cpu), 0);
    c.cpu_write_exp(0x4500, 2, cpu);
    assert_eq!(c.mapper.ciram_index(&c.data, 0x2400), Some(1024));
    c.cpu_read_exp(0x4105, cpu);
    assert_eq!(c.mapper.ciram_index(&c.data, 0x2400), Some(0));
    for band in 0..4 {
        c.mapper.begin_nt_read(&c.data, 0x2000 + band * 256);
        c.ppu_write(0x1123, 10 + band as u8, ppu);
    }
    c.mapper.begin_nt_read(&c.data, 0x2100);
    c.mapper.begin_nt_read(&c.data, 0x23c0);
    let mut c = restore(make(), &c);
    assert_eq!(c.cpu_read(0xfffe, cpu), 0xc6);
    assert_eq!(c.ppu_read(0x1123, ppu), 11);
    c.mapper.begin_nt_read(&c.data, 0x2300);
    assert_eq!(c.ppu_read(0x1123, ppu), 13);
    c.cpu_read_exp(0x4104, cpu);
    assert_eq!(c.ppu_read(0x1123, ppu), 0);
    assert_eq!(c.cpu_read_exp(0x4304, cpu) & 0x80, 0x80);
    c.reset();
    assert_eq!(c.cpu_read(0xfffc, cpu), 7);
}

#[test]
fn zoson_separates_boot_rom_scratch_dram_and_text_pages() {
    let cpu = &CpuBusCtx::default();
    let ppu = &PpuBusCtx::default();
    let make = || board(image(174, ZOSON, 128));
    let mut c = make();
    assert_eq!(c.data.quirk, RomQuirk::Zoson);
    assert_eq!(c.cpu_read(0xfffc, cpu), 31);
    c.cpu_write_exp(0x5000, 0x2d, cpu);
    assert_eq!(c.cpu_read(0x8000, cpu), 20);
    assert_eq!(c.cpu_read(0xc000, cpu), 28);
    c.cpu_write_exp(0x4805, 3, cpu);
    c.cpu_write_exp(0x5805, 4, cpu);
    c.cpu_write_exp(0x5000, 0x54, cpu);
    c.cpu_write_exp(0x5100, 30, cpu);
    for i in 0..16 {
        c.cpu_write_exp(0x5400, i, cpu);
        c.cpu_write(0x8012, i + 5, cpu);
    }
    c.cpu_write_exp(0x5180, 1, cpu);
    c.cpu_write_exp(0x5388, 2, cpu);
    c.ppu_write(0x456, 0xab, ppu);
    c.cpu_write_exp(0x5388, 0, cpu);
    c.mapper.begin_nt_read(&c.data, 0x2222);
    let mut c = restore(make(), &c);
    assert_eq!(c.cpu_read(0xfffc, cpu), 30);
    assert_eq!(c.cpu_read(0x8012, cpu), 20);
    assert_eq!(c.cpu_read_exp(0x4805, cpu), 3);
    assert_eq!(c.cpu_read_exp(0x5805, cpu), 4);
    assert_eq!(c.ppu_read(0x456, ppu), 0);
    let bg = PpuBusCtx {
        bg_fetch: true,
        ..Default::default()
    };
    assert_eq!(c.ppu_read(0x456, &bg), 0xab);
    for i in 0..16 {
        c.cpu_write_exp(0x5400, i, cpu);
        assert_eq!(c.cpu_read(0x8012, cpu), i + 5);
    }
    c.reset();
    assert_eq!(c.cpu_read(0xfffc, cpu), 31);
}

#[test]
fn pec_menu_and_removable_32k_banks_survive_restore() {
    let cpu = &CpuBusCtx::default();
    for (mapper, crc, kib) in [(257, EDITOR, 96), (164, PB, 256)] {
        let make = || {
            let mut c = board(image(mapper, crc, kib));
            let host = image(mapper, 0, if mapper == 164 { 512 } else { 256 });
            c.data.misc_rom = std::mem::replace(&mut c.data.prg, host.prg);
            c.data.misc_rom[0x8123] = 0x3c;
            c
        };
        let mut c = make();
        if mapper == 257 {
            assert_eq!(c.cpu_read(0x8000, cpu), 1);
            assert_eq!(c.cpu_read(0x8400, cpu), 3);
            c.cpu_write_exp(0x5000, 0x42, cpu);
            assert_eq!(c.cpu_read(0x8000, cpu), 4);
            assert_eq!(c.cpu_read(0xfffc, cpu), 63);
            c.cpu_write_exp(0x5000, 0x33, cpu);
            assert_eq!(c.cpu_read(0x8000, cpu), 0xff);
            c.cpu_write_exp(0x5000, 0x50, cpu);
            assert_eq!(c.cpu_read(0x8000, cpu), 0xff);
        } else {
            assert_eq!(c.cpu_read(0xfffc, cpu), 127);
        }
        c.cpu_write_exp(0x5000, 0x31, cpu);
        assert_eq!(c.peek_cpu(0x8123, cpu), 0x3c);
        let mut c = restore(make(), &c);
        assert_eq!(c.cpu_read(0x8123, cpu), 0x3c);
        c.cpu_write_exp(0x5000, 0, cpu);
        assert_ne!(c.cpu_read(0x8123, cpu), 0x3c);
    }
}

fn emulator() -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.rewind_capacity = 0;
    e
}

#[test]
fn zoson_scans_serial_keyboard_and_mouse_on_independent_bits() {
    let mut e = emulator();
    let mut rom = vec![0; 16 + 16384];
    rom[..5].copy_from_slice(b"NES\x1a\x01");
    e.load_rom_from_bytes(&rom, "input.nes").unwrap();
    *e.cart_mut() = board(image(174, ZOSON, 128));
    e.reconnect_devices();
    assert_eq!(
        e.bus().input.keyboard_device(),
        Some(ExpansionDevice::Pec586Keyboard)
    );
    assert_eq!(e.bus().input.mouse_ports(), [None, Some(MouseKind::Subor)]);
    let mut keys = KeyboardState::default();
    keys.set(Key::Space, true);
    keys.set(Key::D, true);
    e.bus_mut().input.set_keyboard(keys);
    e.bus_mut().input.set_mouse(1, 0, true, false);
    for row in 0..5 {
        e.bus_mut().input.write_strobe(if row == 0 { 5 } else { 7 });
        e.bus_mut().input.write_strobe(2);
        let mut keyboard = 0;
        let mut mouse = 0;
        for _ in 0..8 {
            let v = e.bus_mut().cpu_read(0x4017, 0);
            keyboard = keyboard << 1 | (v >> 1 & 1);
            mouse = mouse << 1 | (v >> 2 & 1);
        }
        assert_eq!(keyboard, [2, 0, 0, 0, 8][row]);
        assert_eq!(mouse, if row == 0 { 0x83 } else { 0x80 });
    }
    e.config.port2_device = "NesController".into();
    e.reconnect_devices();
    assert_eq!(e.bus().input.mouse_ports(), [None, None]);
}
