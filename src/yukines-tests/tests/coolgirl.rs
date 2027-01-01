//! Inner registers, IRQ timing, and persistent storage on CoolGirl.
use yukines_core::{
    mappers::{registry, CpuBusCtx, PpuBusCtx},
    rom::{CartData, Cartridge},
    savestate::{StateReader, StateWriter},
};

struct Board {
    cart: Cartridge,
    cycle: i64,
}
impl Board {
    fn new() -> Self {
        let mut data = CartData {
            mapper_number: 342,
            nes2: true,
            battery: true,
            prg_ram_save_size: 32768,
            prg: (0..128u8).flat_map(|n| [n; 8192]).collect(),
            chr: (0..512).flat_map(|n| [n as u8; 1024]).collect(),
            chr_is_ram: true,
            chr_ram_size: 512 * 1024,
            ..Default::default()
        };
        let mapper = registry::create_mapper(&mut data).unwrap();
        Self {
            cart: Cartridge::new(data, mapper),
            cycle: 0,
        }
    }
    fn write(&mut self, a: u16, v: u8) {
        self.cycle += 2;
        self.cart.cpu_write(
            a,
            v,
            &CpuBusCtx {
                cpu_cycle: self.cycle,
                ..Default::default()
            },
        );
    }
    fn select(&mut self, m: u8, flags: u8, prg: u8, chr: u8) {
        for (i, v) in [
            0,
            0,
            0,
            prg << 5,
            chr << 5,
            0,
            (m & 31) | (flags << 5),
            0x83 | ((m & 32) << 1),
        ]
        .into_iter()
        .enumerate()
        {
            self.write(0x5000 + i as u16, v);
        }
    }
    fn read(&mut self, a: u16) -> u8 {
        self.cart.cpu_read(a, &Default::default())
    }
    fn chr(&mut self, a: u16) -> u8 {
        self.cart.ppu_read(a, &Default::default())
    }
    fn tick(&mut self, n: usize) {
        for _ in 0..n {
            if !self.cart.mapper.wants_cpu_tick() {
                break;
            }
            self.cart
                .mapper
                .cpu_tick(&mut self.cart.data, &Default::default());
        }
    }
    fn line(&mut self, n: i32) {
        self.cart.ppu_clock(
            0,
            &PpuBusCtx {
                dot: 260,
                scanline: n,
                render_enabled: true,
                ..Default::default()
            },
        );
    }
    fn state(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        self.cart.save_state(&mut w);
        w.into_bytes()
    }
    fn round_trip(&mut self) {
        let state = self.state();
        self.cart = Self::new().cart;
        self.cart
            .load_state(&mut StateReader::new(&state), 14)
            .unwrap();
        assert_eq!(state, self.state());
    }
    fn unlock(&mut self, cmd: u8) {
        self.write(0x8aaa, 0xaa);
        self.write(0x8555, 0x55);
        self.write(0x8aaa, cmd);
    }
}

#[test]
fn flash_checkpoint_matches_the_sized_battery_payload() {
    let mut b = Board::new();
    b.write(0x5007, 5);
    let block = |id: u8| std::iter::once(id).chain(std::iter::repeat_n(!id, 128 * 1024));
    for ids in [&[][..], &[63, 0, 17], &[17, 63], &[17], &[]] {
        let data = ids.iter().copied().flat_map(block).collect();
        b.cart.mapper.set_battery_blocks(&[Vec::new(), data]);

        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        let expected: Vec<_> = sorted.into_iter().flat_map(block).collect();
        let mut trailer = StateWriter::new();
        trailer.write_sized_bytes(&expected);
        assert!(b.state().ends_with(trailer.as_bytes()));
        let blocks = b.cart.mapper.get_battery_blocks();
        assert_eq!(b.cart.mapper.write_battery_blocks(None), blocks.len());
        let mut ns = StateWriter::new();
        ns.write_u32(yukines_core::rom::SAV_MAGIC);
        ns.write_i32(1 + blocks.len() as i32);
        let wram = &b.cart.data.wram;
        ns.write_sized_bytes(&wram[..b.cart.data.saved_work_ram_len(wram.len())]);
        for block in &blocks {
            ns.write_sized_bytes(block);
        }
        assert!(b.cart.battery_bytes() == ns.as_bytes());
        b.round_trip();
        assert!(b.cart.mapper.get_battery_blocks()[1] == expected);
    }
}

#[test]
fn streaming_flash_keeps_room_for_a_short_checkpoint_trailer() {
    let mut b = Board::new();
    let payload: Vec<_> = (0..16u8)
        .flat_map(|id| std::iter::once(id).chain(std::iter::repeat_n(id, 128 * 1024)))
        .collect();
    b.cart.mapper.set_battery_blocks(&[Vec::new(), payload]);

    let mut state = b.state();
    let capacity = state.capacity();
    state.extend_from_slice(&[0; 64]);
    assert_eq!(state.capacity(), capacity);

    // A reusable buffer that already fits the complete state must not
    // grow just to accommodate speculative spare capacity.
    let mut w = StateWriter::with_capacity(state.len());
    b.cart.save_state(&mut w);
    w.write_bytes(&[0; 64]);
    let reused = w.into_bytes();
    assert!(state == reused);
    assert_eq!(reused.capacity(), state.len());
}

#[test]
fn nsv1_load_checks_the_flash_block_before_replacing_sram() {
    let mut b = Board::new();
    let start = b.cart.battery_bytes();
    b.cart.mapper.set_battery_blocks(&[
        vec![0x89; 32 * 1024],
        vec![0x1b; 1 + 128 * 1024],
    ]);
    let changed = b.cart.battery_bytes();
    b.cart.load_battery_bytes(&start).unwrap();

    for cut in [1, 128 * 1024, 128 * 1024 + 3] {
        assert!(b.cart.load_battery_bytes(&changed[..changed.len() - cut]).is_err());
        assert!(b.cart.battery_bytes() == start);
    }
    b.cart.load_battery_bytes(&changed).unwrap();
    assert!(b.cart.battery_bytes() == changed);
    b.cart.load_battery_bytes(&start).unwrap();
    assert!(b.cart.battery_bytes() == start);
}

#[test]
fn flash_restore_replaces_old_pages_and_takes_the_last_complete_block() {
    let mut b = Board::new();
    let block = |id, value| std::iter::once(id).chain(std::iter::repeat_n(value, 128 * 1024));
    let first = block(17, 1).chain(block(63, 2)).collect();
    b.cart.mapper.set_battery_blocks(&[Vec::new(), first]);
    let original = b.state();

    let data = block(17, 3)
        .chain(block(64, 4))
        .chain(block(17, 5))
        .chain(block(0, 6))
        .chain([17, 7])
        .collect();
    b.cart.mapper.set_battery_blocks(&[Vec::new(), data]);
    let expected: Vec<_> = block(0, 6).chain(block(17, 5)).collect();
    assert!(b.cart.mapper.get_battery_blocks()[1] == expected);

    b.cart.load_state(&mut StateReader::new(&original), 14).unwrap();
    assert!(b.state() == original);
}

#[test]
fn flash_program_erase_cfi_and_battery_pages() {
    let mut b = Board::new();
    b.write(0x5007, 5);
    for p in 0..4 {
        b.write(0x5005, p);
        b.write(0x6000, 0x5a + p);
    }
    b.write(0x8aaa, 0x98);
    assert_eq!([b.read(0x8020), b.read(0x8022), b.read(0x8024)], *b"QRY");
    assert_eq!(b.read(0x804e), 30);
    b.write(0x8000, 0xf0);
    b.write(0x5000, 255);
    b.write(0x5001, 0xfe);
    b.unlock(0xa0);
    b.round_trip();
    b.write(0x8020, 0xf0);
    assert_eq!(b.read(0x8020), 0xf0);
    b.unlock(0xa0);
    b.write(0x8020, 0x5a);
    assert_eq!(b.read(0x8020), 0x50);
    b.write(0x5001, 0xf0);
    b.unlock(0xa0);
    b.write(0x8020, 23);
    let save = b.cart.battery_bytes();
    let mut b = Board::new();
    b.cart.load_battery_bytes(&save).unwrap();
    b.write(0x5007, 1);
    for p in 0..4 {
        b.write(0x5005, p);
        assert_eq!(b.read(0x6000), 0x5a + p);
    }
    b.write(0x5000, 255);
    b.write(0x5001, 0xfe);
    b.unlock(0xa0);
    b.write(0x8020, 0);
    assert_eq!(b.read(0x8020), 0x50);
    b.write(0x5007, 5);
    b.unlock(0x80);
    b.write(0x8aaa, 0xaa);
    b.write(0x8555, 0x55);
    b.write(0x8000, 0x30);
    assert_eq!(b.read(0x8020), 255);
    b.write(0x5001, 0xf0);
    assert_eq!(b.read(0x8020), 23);
    b.cart.reset();
    assert_eq!(b.read(0x8020), 0);
}

#[test]
fn unrom512_legacy_and_explicit_chr_pages() {
    for flags in [0, 2] {
        let mut b = Board::new();
        b.write(0x5002, 0xe0);
        b.write(0x5004, 28);
        b.write(0x5006, 1 | (flags << 5));
        b.write(0x5007, 0x82);
        for page in 0..4 {
            b.write(0x8000, 0x82 | (page << 5));
            assert_eq!(b.read(0x8000), 4);
            assert_eq!(b.chr(0), 8 * page);
        }
        b.round_trip();
        assert_eq!(b.chr(0), 24);
    }
}

#[test]
fn mmc2_and_mmc4_latch_after_pattern_fetch() {
    for flags in 0..=1 {
        let mut b = Board::new();
        b.select(0x11, flags, 4, 5);
        for i in 0..4 {
            b.write(0xb000 + i * 4096, i as u8 + 1);
        }
        assert_eq!(b.chr(0x0fe8), 7);
        assert_eq!(b.chr(0x1fef), 15);
        b.round_trip();
        assert_eq!((b.chr(0), b.chr(0x1000)), (8, 16));
        b.chr(0x0fdf);
        assert_eq!(b.chr(0), if flags == 0 { 8 } else { 4 });
        b.chr(0x0fd8);
        b.chr(0x1fd8);
        assert_eq!((b.chr(0), b.chr(0x1000)), (4, 12));
    }
}

#[test]
fn mmc1_serial_and_sram_page_survive_restore() {
    let mut b = Board::new();
    b.select(0x10, 1, 0, 0);
    b.write(0xe000, 1);
    b.write(0xe000, 1);
    b.round_trip();
    for _ in 0..3 {
        b.write(0xe000, 0);
    }
    assert_eq!(b.read(0x8000), 6);
    for (val, expected) in [(8, 0), (0, 0), (8, 9), (0, 1)] {
        for i in 0..5 {
            b.write(0xa000, (val >> i) & 1);
        }
        assert_eq!(b.read(0x6000), expected);
        b.write(0x6000, val + 1);
    }
}

#[test]
fn expansion_ports_and_scanline_irqs() {
    let mut b = Board::new();
    b.select(0x0d, 0, 4, 7);
    b.write(0x5800, 17);
    b.write(0x5801, 31);
    assert_eq!((b.read(0x5800), b.read(0x5801)), (15, 2));
    b.write(0xc006, 0x55);
    b.write(0xc005, 0x54);
    b.write(0xc003, 0);
    b.line(0);
    assert!(!b.cart.irq_line());
    b.line(1);
    assert!(b.cart.irq_line());
    b.cart.reset();
    b.select(0x0f, 0, 4, 7);
    b.write(0x5203, 4);
    b.write(0x5204, 128);
    b.line(3);
    b.round_trip();
    assert!(b.cart.irq_line());
    assert_eq!(b.read(0x5204), 0xc0);
    assert!(!b.cart.irq_line());
    b.cart.reset();
    b.select(6, 0, 7, 0);
    b.write(0x5000, 0x80);
    b.write(0x5300, 17);
    assert_eq!(b.read(0x5500), 0x80);
    b.write(0x5101, 1);
    b.write(0x5101, 0);
    assert_eq!(b.read(0x5500), 17);
    b.line(127);
    assert_eq!(b.chr(0), 4);
    b.line(239);
    assert_eq!(b.chr(0x1000), 0);
}

#[test]
fn ppu_clock_tracks_render_status_ciram_and_irq_after_mode_changes() {
    use yukines_core::{machine::Machine, ppu::Mirroring, Bus};

    let mut bus = Bus::new(Board::new().cart, None, Machine::Ntsc);
    assert!(!bus.cart.mapper.wants_cpu_tick());
    bus.cpu_write(0x5006, 0x0f, 0);
    bus.ppu.scanline = 16;
    bus.ppu.dot = 20;
    for (mask, flag) in [(0x18, 0x40), (0, 0)] {
        bus.cpu_write(0x2001, mask, 0);
        for _ in 0..8 {
            bus.tick_ppu();
        }
        assert_eq!(bus.cpu_read(0x5204, 0) & 0x40, flag);
    }

    bus.cpu_write(0x5006, 0x34, 2);
    bus.cpu_write(0x8000, 0, 4);
    bus.cpu_write(0x8001, 0x80, 6);
    let mut state = StateWriter::new();
    bus.cart.save_state(&mut state);
    bus.cart.reset();
    bus.cart
        .load_state(&mut StateReader::new(state.as_bytes()), 14)
        .unwrap();
    for (page, mirroring) in [(0, Mirroring::SingleHigh), (8, Mirroring::SingleLow)] {
        bus.cpu_write(0x2006, page, 0);
        bus.cpu_write(0x2006, 0, 0);
        for _ in 0..4 {
            bus.tick_ppu();
        }
        assert_eq!(bus.cart.data.mirroring, mirroring);
    }

    bus.cpu_write(0x5006, 0x14, 8);
    bus.cpu_write(0xc000, 0, 10);
    bus.cpu_write(0xc001, 0, 12);
    bus.cpu_write(0xe001, 0, 14);
    bus.cpu_write(0x2001, 0x18, 0);
    while bus.ppu.dot < 259 {
        bus.tick_ppu();
    }
    assert!(!bus.cart.irq_line());
    bus.tick_ppu();
    assert!(bus.cart.irq_line());
}

#[test]
fn cpu_irq_edges_and_acknowledgements() {
    fn check(m: u8, init: &[(u16, u8)], cycles: usize, ack: (u16, u8)) {
        let mut b = Board::new();
        b.select(m, 0, 4, 7);
        for &(a, v) in init {
            b.write(a, v);
        }
        b.tick(cycles - 1);
        assert!(!b.cart.irq_line(), "early {m:x}");
        b.round_trip();
        b.tick(1);
        assert!(b.cart.irq_line(), "missing {m:x}");
        b.write(ack.0, ack.1);
        assert!(!b.cart.irq_line(), "ack {m:x}");
    }
    check(7, &[(0xe000, 1), (0xf000, 0), (0xf001, 9)], 2, (0xf001, 0));
    check(
        0x0e,
        &[(0x9006, 2), (0x9004, 0), (0x9003, 128)],
        2,
        (0x9003, 0),
    );
    check(
        0x13,
        &[(0x8000, 14), (0x9000, 15), (0xc000, 6)],
        2,
        (0xd000, 0),
    );
    check(0x17, &[(0xe002, 2)], 0x6000, (0xe002, 0));
    check(
        0x18,
        &[(0xf000, 14), (0xf001, 15), (0xf002, 2)],
        228,
        (0xf003, 0),
    );
    check(
        0x19,
        &[(0x8000, 14), (0xa000, 1), (0x8000, 13), (0xa000, 129)],
        2,
        (0xa000, 0),
    );
    check(
        0x23,
        &[(0x8100, 128), (0x8200, 1), (0x8201, 0)],
        2,
        (0x8200, 0),
    );
    check(
        0x24,
        &[(0xc800, 0), (0xc800, 1), (0xd800, 16)],
        2,
        (0x8000, 0),
    );
}

#[test]
fn vrc_address_lines_and_chr_divider() {
    for (flags, high, expected) in [
        (0, 0xb001, 0x36),
        (3, 0xb002, 0x1b),
        (4, 0xb004, 0x36),
        (5, 0xb008, 0x36),
    ] {
        let mut b = Board::new();
        b.select(0x18, flags, 4, 7);
        b.write(0xb000, 6);
        b.write(high, 3);
        b.round_trip();
        assert_eq!(b.chr(0), expected);
    }
}

#[test]
fn fme7_rom_and_ram_are_independent_at_6000() {
    let mut b = Board::new();
    b.select(0x19, 0, 4, 7);
    b.write(0x8000, 8);
    b.write(0xa000, 0xc0);
    b.write(0x6000, 0x5a);
    b.write(0xa000, 6);
    b.write(0x6000, 0);
    b.round_trip();
    assert_eq!(b.read(0x6000), 6);
    b.write(0xa000, 0xc0);
    assert_eq!(b.read(0x6000), 0x5a);
}

#[test]
fn cony_512k_chr_pairs_and_txc_readback() {
    let mut b = Board::new();
    b.select(0x23, 4, 4, 6);
    for i in [0, 1, 6, 7] {
        b.write(0x8310 + i, 0x80 + i as u8);
    }
    b.cart.ppu_write(0x1000, 0x5a, &Default::default());
    assert_eq!(b.cart.data.chr[268 * 1024], 0x5a);
    b.round_trip();
    assert_eq!(b.chr(0x1000), 0x5a);
    assert_eq!(b.chr(0x1c00), 15);
    b.cart.reset();
    b.select(0x1d, 0, 7, 0);
    b.write(0x8000, 0x23);
    b.write(0xffff, 0);
    assert_eq!(b.read(0x4100), 0x20);
    assert_eq!(b.chr(0), 24);
}

#[test]
fn taito_scanline_irq_and_soft_reset() {
    let mut b = Board::new();
    b.select(0x16, 1, 4, 2);
    b.write(0xc000, 254);
    b.write(0xc001, 0);
    b.write(0xc002, 0);
    b.line(3);
    assert!(!b.cart.irq_line());
    b.round_trip();
    b.line(4);
    assert!(b.cart.irq_line());
    b.write(0xc003, 0);
    assert!(!b.cart.irq_line());
    b.cart.reset();
    b.line(5);
    b.line(6);
    assert!(!b.cart.irq_line());
}

#[test]
fn legacy_state_ends_after_mmc3_selector() {
    let mut b = Board::new();
    b.select(0x14, 0, 4, 2);
    b.write(0x8000, 6);
    b.write(0x8001, 9);
    let mut old = b.state();
    // Original layout ends before the extra timer, serial and Flash state.
    old.truncate(old.len() - 28);
    assert_eq!(old.pop(), Some(0x86));
    old.push(6);
    old.push(0xa5);
    let mut reader = StateReader::new(&old);
    b.cart.reset();
    b.cart.load_state(&mut reader, 13).unwrap();
    assert_eq!(reader.read_u8().unwrap(), 0xa5);
    assert_eq!(b.read(0x8000), 9);
    b.write(0x8001, 11);
    assert_eq!(b.read(0x8000), 11);
}
