//! MMC5 bus transactions, rendering and register retention.
use yukines_core::{mappers::PpuBusCtx, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn load(ram: u8) -> Emulator {
    let rom = build(Spec {
        mapper: 5,
        prg_banks16k: 16,
        chr_banks8k: 16,
        prg_ram_byte10: ram,
        battery: ram & 0xf0 != 0,
        ..Spec::default()
    });
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(&rom, "synthetic.nes").unwrap();
    e
}

fn resume(e: &Emulator, ram: u8) -> Emulator {
    let mut copy = load(ram);
    copy.load_state(&e.save_state().unwrap()).unwrap();
    copy
}
fn w(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 0);
}
fn r(e: &mut Emulator, addr: u16) -> u8 {
    e.bus_mut().cpu_read(addr, 0)
}
fn vram(e: &mut Emulator, addr: u16, value: u8) {
    w(e, 0x2006, (addr >> 8) as u8);
    w(e, 0x2006, addr as u8);
    e.bus_mut().ppu.commit_pending_v();
    w(e, 0x2007, value);
}
fn nt(e: &mut Emulator, addr: u16) -> u8 {
    e.cart_mut().read_nt(addr, &Default::default())
}
fn scan(e: &mut Emulator) {
    for addr in [0x2000, 0x2000, 0x2000, 0x23c0] {
        nt(e, addr);
    }
}

#[test]
fn scanline_detector_counts_reads_not_dots_and_preserves_inflight_matches() {
    let mut e = load(0);
    w(&mut e, 0x5203, 1);
    w(&mut e, 0x5204, 0x80);
    for _ in 0..6 {
        e.cart_mut().ppu_clock(
            0x2000,
            &PpuBusCtx {
                dot: 1,
                render_enabled: true,
                ..Default::default()
            },
        );
    }
    assert_eq!(r(&mut e, 0x5204), 0);
    for a in [
        0x3000, 0x3000, 0x3000, 0x23c0, 0x2000, 0x2000, 0x2001, 0x23c0,
    ] {
        nt(&mut e, a);
    }
    assert_eq!(r(&mut e, 0x5204), 0);
    scan(&mut e);
    assert_eq!(r(&mut e, 0x5204), 0x40);
    for _ in 0..3 {
        nt(&mut e, 0x2008);
    }
    assert!(!e.cart().irq_line());
    let mut e = resume(&e, 0);
    e.cart_mut().ppu_read(
        0x10,
        &PpuBusCtx {
            display_only: true,
            ..Default::default()
        },
    );
    assert!(!e.cart().irq_line());
    e.cart_mut().ppu_read(0x10, &Default::default());
    assert!(e.cart().irq_line());
    w(&mut e, 0x5203, 5);
    assert!(e.cart().irq_line());
    w(&mut e, 0x5204, 0);
    assert!(!e.cart().irq_line());
    assert_eq!(e.bus().peek(0x5204), 0xc0);
    w(&mut e, 0x5204, 0x80);
    assert!(e.cart().irq_line());
    for _ in 0..3 {
        e.bus_mut().tick_cart();
    }
    assert_eq!(e.bus().peek(0x5204), 0xc0);
    e.bus_mut().tick_cart();
    assert_eq!(e.bus().peek(0x5204), 0x80);
    assert!(e.cart().irq_line());
    scan(&mut e);
    assert_eq!(r(&mut e, 0x5204), 0x40);
}

#[test]
fn vector_and_mask_edges_reset_counter_without_touching_pcm() {
    for a in [0xfffa, 0xfffb, 0x2001, 0x4014] {
        let mut e = load(0);
        w(&mut e, 0x5203, 1);
        scan(&mut e);
        scan(&mut e);
        w(&mut e, 0x5204, 128);
        assert!(e.cart().irq_line());
        e.bus().peek(a);
        assert_eq!(e.bus().peek(0x5204), 0xc0);
        w(&mut e, 0x5010, 0x80);
        w(&mut e, 0x5011, 0);
        if a >= 0x8000 {
            r(&mut e, a);
        } else {
            w(&mut e, a, 0x18);
        }
        assert_eq!(r(&mut e, 0x5204), 0);
        assert!(e.cart().irq_line());
        assert_eq!(r(&mut e, 0x5010), 0x81);
        assert!(!e.cart().irq_line());
    }
}

#[test]
fn rendered_irq_at_fourth_dot_in_both_frame_parities() {
    let mut e = load(0);
    w(&mut e, 0x5203, 2);
    w(&mut e, 0x5204, 0x80);
    w(&mut e, 0x2001, 0x18);
    let mut hits = vec![];
    for n in 0..(341 * 262 * 3) {
        e.bus_mut().tick_ppu();
        if n % 3 == 2 {
            e.bus_mut().tick_cart();
        }
        if e.cart().irq_line() {
            hits.push((e.bus().ppu.scanline, e.bus().ppu.dot));
            assert_eq!(r(&mut e, 0x5204), 0xc0);
        }
    }
    // The first power-on line has no preceding dummy reads.
    assert_eq!(hits, [(3, 4), (2, 4), (2, 4)]);
}

#[test]
fn exram_access_matrix_and_fill_color_mask() {
    let mut e = load(0);
    w(&mut e, 0x5105, 0xaa);
    for mode in [0, 1] {
        w(&mut e, 0x5104, mode);
        w(&mut e, 0x5c04, 0x99);
        assert_eq!(nt(&mut e, 0x2004), 0);
        vram(&mut e, 0x2004, 0x56);
        assert_eq!(nt(&mut e, 0x2004), 0x56);
        e.bus_mut().open_bus = 0x9b;
        assert_eq!(r(&mut e, 0x5c04), 0x9b);
        scan(&mut e);
        w(&mut e, 0x5c04, 0x66);
        assert_eq!(nt(&mut e, 0x2004), 0x66);
        r(&mut e, 0xfffb);
    }
    for mode in [2, 3] {
        w(&mut e, 0x5104, mode);
        w(&mut e, 0x5c04, 0x10 + mode);
        vram(&mut e, 0x2004, 0x77);
        assert_eq!(r(&mut e, 0x5c04), 0x12);
        assert_eq!(nt(&mut e, 0x2004), 0);
    }
    w(&mut e, 0x5105, 0xff);
    for v in 0..=255 {
        w(&mut e, 0x5107, v);
        assert_eq!(nt(&mut e, 0x23c0), (v & 3) * 0x55);
        assert_eq!(e.bus().peek_nametable(0x23c0), (v & 3) * 0x55);
    }
    for a in [
        0x5002, 0x5105, 0x5117, 0x512b, 0x5203, 0x5207, 0x520a, 0x5800,
    ] {
        e.bus_mut().open_bus = 0x9b;
        assert_eq!(r(&mut e, a), 0x9b);
    }
}

fn video() -> Emulator {
    let mut e = load(0);
    let chr = &mut e.cart_mut().data.chr;
    chr.fill(0);
    for t in chr[4096..8192].chunks_mut(16) {
        t[..8].fill(255)
    }
    for i in 0..8 {
        w(&mut e, 0x5120 + i, 0);
    }
    w(&mut e, 0x5105, 0);
    vram(&mut e, 0x3f00, 0x0f);
    vram(&mut e, 0x3f01, 0x30);
    w(&mut e, 0x2005, 0);
    w(&mut e, 0x2005, 0);
    e
}

fn check_pixels(e: &mut Emulator, white: std::ops::Range<usize>) {
    e.step_frame();
    e.step_frame();
    for y in [1, 20, 120, 238] {
        for x in 0..256 {
            let lit = e.framebuffer()[y * 256 + x] & 0xffffff != 0;
            assert_eq!(
                lit,
                white.contains(&x),
                "({x},{y}) expected white {white:?}"
            );
        }
    }
}

#[test]
fn split_boundary_both_tables_and_ppumask_mirror() {
    for ctrl in [0, 16] {
        for (side, white) in [
            (0x90, 0..128),
            (0xd0, 128..256),
            (0xc0, 0..256),
            (0x80, 0..0),
        ] {
            let mut e = video();
            w(&mut e, 0x5104, 0);
            w(&mut e, 0x5200, side);
            w(&mut e, 0x5202, 1);
            w(&mut e, 0x2000, ctrl);
            w(&mut e, 0x2001, 0x0a);
            check_pixels(&mut e, white);
            w(&mut e, 0x2001, 0);
            w(&mut e, 0x2009, 0x0a);
            check_pixels(&mut e, 0..0);
        }
    }
}

#[test]
fn mirrored_mask_disables_background_substitution_but_allows_irq() {
    for mode in [0, 1] {
        let mut e = video();
        w(&mut e, 0x5104, 2);
        for i in 0..960 {
            w(&mut e, 0x5c00 + i, 1);
        }
        w(&mut e, 0x5104, mode);
        w(&mut e, 0x2000, if mode == 0 { 32 } else { 0 });
        for i in 0..4 {
            w(&mut e, 0x5128 + i, 4);
        }
        w(&mut e, 0x5120, 0);
        w(&mut e, 0x2001, 0);
        w(&mut e, 0x2009, 0x0a);
        check_pixels(&mut e, 0..0);
        for _ in 0..341 * 30 {
            e.bus_mut().tick_ppu();
        }
        assert_ne!(r(&mut e, 0x5204) & 0x40, 0);
        w(&mut e, 0x2001, 0x0a);
        check_pixels(&mut e, 0..256);
    }
}

#[test]
fn split_prefetch_scroll_attributes_and_pattern_source_survive_reload() {
    let bg = |scanline, dot| PpuBusCtx {
        scanline,
        dot,
        is_pre_render_line: scanline == -1,
        render_enabled: true,
        bg_fetch: true,
        ..Default::default()
    };
    let mut e = load(0);
    w(&mut e, 0x5104, 2);
    for (index, value) in [
        (0, 0x31),
        (29 * 32, 0x42),
        (29 * 32 + 2, 0x53),
        (0x3c0, 0x64),
        (0x3f8, 0x0d),
    ] {
        w(&mut e, 0x5c00 + index, value);
    }
    w(&mut e, 0x5104, 1);
    w(&mut e, 0x5200, 0xc0);
    w(&mut e, 0x5201, 232);
    w(&mut e, 0x5202, 2);
    w(&mut e, 0x5124, 11);
    w(&mut e, 0x2001, 0x18);
    // The first two tile fetches happen on the previous line, before dot 1.
    assert_eq!(e.cart_mut().read_nt(0x2880, &bg(-1, 322)), 0x42);
    assert_eq!(e.cart_mut().read_nt(0x2bc0, &bg(-1, 324)), 0x55);
    assert_eq!(e.cart_mut().read_nt(0x2882, &bg(0, 2)), 0x53);
    let mut e = resume(&e, 0);
    assert_eq!(e.cart_mut().read_nt(0x2bc0, &bg(0, 4)), 0xff);
    // CPU and sprite reads do not inherit the split or per-tile CHR bank.
    assert_eq!(e.cart_mut().ppu_read(0x1000, &Default::default()), 11);
    let sprite = PpuBusCtx {
        sprite_fetch: true,
        ..Default::default()
    };
    assert_eq!(e.cart_mut().ppu_read(0x1000, &sprite), 11);
    assert_eq!(e.cart_mut().ppu_read(0x1000, &bg(0, 6)), 8);
    // Normal scroll skips the attribute rows. A new origin is latched at
    // the next pre-render, even if it deliberately starts inside those rows.
    w(&mut e, 0x5201, 240);
    assert_eq!(e.cart_mut().read_nt(0x2880, &bg(7, 322)), 0x31);
    assert_eq!(e.cart_mut().read_nt(0x2880, &bg(-1, 322)), 0x64);
    assert_eq!(e.cart_mut().read_nt(0x2880, &bg(15, 322)), 0x31);
    w(&mut e, 0x5104, 2);
    assert_eq!(e.cart_mut().ppu_read(0x1000, &bg(16, 6)), 11);
}

#[test]
fn frame_end_and_vblank_status_reads_bound_the_irq_counter() {
    for addr in [0x2002, 0x200a] {
        let mut e = load(0);
        w(&mut e, 0x5203, 2);
        w(&mut e, 0x5204, 128);
        e.bus_mut().ppu.scanline = 241;
        e.bus_mut().ppu.dot = 0;
        for _ in 0..8 {
            e.bus_mut().tick_ppu();
        }
        scan(&mut e);
        scan(&mut e);
        assert_eq!(r(&mut e, addr) & 0x80, 0x80);
        scan(&mut e);
        assert_eq!(e.cart().irq_line(), addr == 0x200a);
    }
    let mut e = load(0);
    w(&mut e, 0x5203, 239);
    w(&mut e, 0x5204, 128);
    for _ in 0..240 {
        scan(&mut e);
    }
    assert_eq!(e.bus().peek(0x5204), 0xc0);
    scan(&mut e);
    assert_eq!(e.bus().peek(0x5204), 0);
    assert!(!e.cart().irq_line());
    w(&mut e, 0x5203, 0);
    for _ in 0..241 {
        scan(&mut e);
        assert!(!e.cart().irq_line());
    }
}

#[test]
fn single_chip_128k_battery_and_all_wram_windows() {
    for ram in [0x0b, 0xb0] {
        let mut e = load(ram);
        w(&mut e, 0x5102, 2);
        w(&mut e, 0x5103, 1);
        for p in 0..16 {
            w(&mut e, 0x5113, p);
            w(&mut e, 0x6000, 0x50 | p);
        }
        let mut e = resume(&e, ram);
        for p in 0..16 {
            for i in 0..4 {
                w(&mut e, 0x5113 + i, p);
                assert_eq!(r(&mut e, 0x6000 + i * 8192), 0x50 | p);
            }
        }
        for mode in [1, 2] {
            w(&mut e, 0x5100, mode);
            w(&mut e, 0x5115, 15);
            assert_eq!(r(&mut e, 0x8000), 0x5e);
            assert_eq!(r(&mut e, 0xa000), 0x5f);
        }
        if ram == 0xb0 {
            let bytes = e.cart().battery_bytes();
            let mut other = load(ram);
            other.cart_mut().load_battery_bytes(&bytes).unwrap();
            w(&mut other, 0x5113, 15);
            assert_eq!(r(&mut other, 0x6000), 0x5f);
        }
        e.reset();
        w(&mut e, 0x5113, 15);
        assert_eq!(r(&mut e, 0x6000), if ram == 0xb0 { 0x5f } else { 0 });
    }
}

#[test]
fn soft_reset_keeps_non_resettable_banks_and_locks_writes() {
    let mut e = load(10);
    for (a, v) in [
        (0x5102, 2),
        (0x5103, 1),
        (0x5113, 1),
        (0x6000, 0x46),
        (0x5114, 0x82),
        (0x5117, 0x80),
        (0x5104, 2),
        (0x5c04, 0x56),
        (0x5105, 0xff),
        (0x5106, 0x42),
        (0x5107, 1),
        (0x5101, 1),
        (0x5123, 5),
        (0x5209, 1),
    ] {
        w(&mut e, a, v);
    }
    e.soft_reset();
    w(&mut e, 0x5c04, 0x77);
    w(&mut e, 0x6000, 0xab);
    assert_eq!(r(&mut e, 0x5c04), 0x56);
    assert_eq!(r(&mut e, 0x6000), 0x46);
    assert_eq!(r(&mut e, 0x8000), 2);
    assert_eq!(r(&mut e, 0xe000), 31);
    assert_eq!(e.cart_mut().ppu_read(0, &Default::default()), 20);
    assert_eq!(nt(&mut e, 0x2000), 0x42);
    assert_eq!(nt(&mut e, 0x23c0), 0x55);
    assert_eq!(r(&mut e, 0x5209), 0);
}

#[test]
fn timer_is_one_shot_and_independent_of_pcm_and_scanline_irqs() {
    let mut e = load(0);
    w(&mut e, 0x520a, 1);
    for _ in 0..256 {
        e.bus_mut().tick_cart();
    }
    assert_eq!(r(&mut e, 0x5209), 0);
    w(&mut e, 0x5209, 0);
    for _ in 0..255 {
        e.bus_mut().tick_cart();
    }
    let mut e = resume(&e, 0);
    assert_eq!(r(&mut e, 0x5209), 0);
    e.bus_mut().tick_cart();
    assert!(e.cart().irq_line());
    w(&mut e, 0x5204, 0);
    assert_eq!(r(&mut e, 0x5204), 0);
    assert_eq!(e.bus().peek(0x5209), 0x80);
    w(&mut e, 0x5010, 0x80);
    w(&mut e, 0x5011, 0);
    let mut e = resume(&e, 0);
    assert_eq!(r(&mut e, 0x5209), 0x80);
    assert!(e.cart().irq_line());
    r(&mut e, 0x5010);
    assert!(!e.cart().irq_line());
    w(&mut e, 0x5209, 0);
    for _ in 0..=65536 {
        e.bus_mut().tick_cart();
    }
    assert!(!e.cart().irq_line());
    w(&mut e, 0x5209, 2);
    w(&mut e, 0x520a, 1);
    e.bus_mut().tick_cart();
    w(&mut e, 0x520a, 0);
    e.bus_mut().tick_cart();
    assert!(e.cart().irq_line());
}

#[test]
fn peripheral_pins_are_directional_and_decode_only_the_strobe_window() {
    let mut e = load(0);
    w(&mut e, 0x5208, 0xc0);
    assert_eq!(r(&mut e, 0x5208), 0);
    w(&mut e, 0x5207, 0x80);
    assert_eq!(r(&mut e, 0x5208), 0x40);
    w(&mut e, 0x5207, 0x40);
    let mut e = resume(&e, 0);
    assert_eq!(r(&mut e, 0x5208), 0x80);
    w(&mut e, 0x5207, 3);
    w(&mut e, 0x5208, 0);
    assert_eq!(r(&mut e, 0x5208), 0xc0);
    e.bus_mut().open_bus = 0x39;
    assert_eq!(r(&mut e, 0x5800), 0x39);
    assert_eq!(e.bus().peek(0x5208), 0x80);
    e.bus_mut().tick_cart();
    assert_eq!(e.bus().peek(0x5208), 0xc0);
    w(&mut e, 0x5bff, 3);
    assert_eq!(e.bus().peek(0x5208), 0x40);
    e.bus_mut().tick_cart();
    e.bus().peek(0x5800);
    w(&mut e, 0x5c00, 0);
    assert_eq!(e.bus().peek(0x5208), 0xc0);
}
