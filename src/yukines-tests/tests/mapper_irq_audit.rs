//! Board-level interrupt and memory mapping regressions.

use yukines_core::emulator::Emulator;
use yukines_core::mappers::PpuBusCtx;
use yukines_core::ppu::Mirroring;
use yukines_tests::synthetic_rom::{build, Spec};

fn board(mapper: u16, submapper: u8, prg_ram_byte10: u8) -> Emulator {
    let rom = build(Spec {
        mapper,
        submapper,
        prg_banks16k: 8,
        chr_banks8k: 0,
        battery: prg_ram_byte10 & 0xF0 != 0,
        prg_ram_byte10,
        ..Spec::default()
    });
    let mut emu = Emulator::new();
    emu.config.load_battery_from_disk = false;
    emu.config.auto_save_battery = false;
    emu.load_rom_from_bytes(&rom, "irq-audit.nes").unwrap();
    emu
}

fn tick(emu: &mut Emulator, cycles: usize) {
    for _ in 0..cycles {
        emu.bus_mut().tick_cart();
    }
}

fn assert_irq_after(emu: &mut Emulator, cycles: usize) {
    assert!(!emu.cart().irq_line());
    tick(emu, cycles - 1);
    assert!(!emu.cart().irq_line(), "asserted before cycle {cycles}");
    tick(emu, 1);
    assert!(emu.cart().irq_line(), "missing IRQ on cycle {cycles}");
}

#[test]
fn multicart_vrc_timers_bypass_the_prescaler_for_long_cpu_runs() {
    // Each row selects an ASIC through its host board, then programs a
    // three-cycle timer. VRC4 has a split latch, VRC6 and VRC7 a full byte.
    for (id, sub, selector, value, control, ack) in [
        (445, 0, 0x5003, 0x10, 0xf002, 0xf003),
        (446, 0, 0x5000, 0x88, 0xf002, 0xf003),
        (446, 0, 0x5000, 0x89, 0xf001, 0xf002),
        (446, 0, 0x5000, 0x8d, 0xf000, 0xf010),
        (468, 2, 0x5700, 0x10, 0xf002, 0xf003),
        (468, 3, 0x5700, 0x00, 0xf001, 0xf002),
        (468, 4, 0x5700, 0x10, 0xf000, 0xf010),
        (556, 0, 0x5000, 0x8f, 0xf002, 0xf003),
    ] {
        let mut e = board(id, sub, 0);
        if id == 556 {
            e.bus_mut().cpu_write(selector, 0, 0);
            e.bus_mut().cpu_write(selector, 0, 0);
        }
        e.bus_mut().cpu_write(selector, value, 0);
        match control {
            0xf002 => {
                e.bus_mut().cpu_write(0xf000, 13, 0);
                e.bus_mut().cpu_write(0xf001, 15, 0);
            }
            0xf001 => e.bus_mut().cpu_write(0xf000, 0xfd, 0),
            _ => e.bus_mut().cpu_write(0xe010, 0xfd, 0),
        }
        e.bus_mut().cpu_write(control, 7, 0);
        tick(&mut e, 11_036);
        assert!(e.cart().irq_line(), "{id}.{sub} selector {value:#x}");
        e.bus_mut().cpu_write(ack, 0, 0);
        let state = e.save_state().unwrap();
        assert_irq_after(&mut e, 1);
        e.load_state(&state).unwrap();
        assert_irq_after(&mut e, 1);
        tick(&mut e, 30_000);
        e.bus_mut().cpu_write(ack, 0, 0);
        assert_irq_after(&mut e, 3);
        // Enable through acknowledge without resetting the prescaler.
        e.bus_mut().cpu_write(control, 1, 0);
        e.bus_mut().cpu_write(ack, 0, 0);
        assert_irq_after(&mut e, 341);
    }
}

fn hblank(e: &mut Emulator) {
    e.cart_mut().ppu_clock(
        0,
        &PpuBusCtx {
            scanline: 10,
            dot: 260,
            render_enabled: true,
            ..Default::default()
        },
    );
}

#[test]
fn techline_switches_irq_sources_and_keeps_the_inactive_counter_still() {
    for mode in [2, 3] {
        let mut e = board(351, 0, 0);
        for (addr, value) in [(0xc000, 1), (0xc001, 0), (0xe001, 0)] {
            e.bus_mut().cpu_write(addr, value, 0);
        }
        hblank(&mut e);
        e.bus_mut().cpu_write(0x5000, mode, 0);
        let state = e.save_state().unwrap();
        hblank(&mut e);
        assert!(!e.cart().irq_line());
        e.load_state(&state).unwrap();
        hblank(&mut e);
        assert!(!e.cart().irq_line());
        e.bus_mut().cpu_write(0x5000, 1, 0);
        hblank(&mut e);
        assert!(e.cart().irq_line());
        e.bus_mut().cpu_write(0x5000, mode, 0);
        assert!(!e.cart().irq_line());
    }
}

#[test]
fn dg574b_latch_overlays_keep_the_selected_irq_source() {
    let mut e = board(445, 0, 0);
    // A small CHR region adds a CNROM latch in parallel with the ASIC.
    for (addr, value) in [
        (0x5002, 0x28),
        (0x5003, 0),
        (0xc000, 0),
        (0xc001, 0),
        (0xe001, 0),
    ] {
        e.bus_mut().cpu_write(addr, value, 0);
    }
    hblank(&mut e);
    assert!(e.cart().irq_line());
    e.bus_mut().cpu_write(0x5003, 0x10, 0);
    assert!(!e.cart().irq_line());
    for (addr, value) in [(0xf000, 14), (0xf001, 15), (0xf002, 6)] {
        e.bus_mut().cpu_write(addr, value, 0);
    }
    let state = e.save_state().unwrap();
    hblank(&mut e);
    assert_irq_after(&mut e, 2);
    e.load_state(&state).unwrap();
    assert_irq_after(&mut e, 2);
    e.bus_mut().cpu_write(0x5002, 0, 0);
    e.bus_mut().cpu_write(0x5003, 0, 0);
    tick(&mut e, 5);
    assert!(!e.cart().irq_line());
}

#[test]
fn jy215_switches_cpu_timer_and_ram_write_protection_with_the_asic() {
    let mut e = board(556, 0, 7);
    let select = |e: &mut Emulator, mode| {
        for value in [0, 0, mode, 0] {
            e.bus_mut().cpu_write(0x5000, value, 0);
        }
    };
    e.bus_mut().cpu_write(0xa001, 0x40, 0);
    select(&mut e, 0x8f);
    for (addr, value) in [(0x6042, 0x51), (0xf000, 14), (0xf004, 15), (0xf008, 6)] {
        e.bus_mut().cpu_write(addr, value, 0);
    }
    tick(&mut e, 1);
    select(&mut e, 15);
    e.bus_mut().cpu_write(0x6042, 0x7c, 0);
    assert_eq!(e.bus().peek(0x6042), 0x51);
    let state = e.save_state().unwrap();
    for _ in 0..2 {
        tick(&mut e, 256);
        assert!(!e.cart().irq_line());
        select(&mut e, 0x8f);
        assert_irq_after(&mut e, 1);
        e.load_state(&state).unwrap();
    }
}

#[test]
fn jy215_reselects_vrc4_after_the_outer_sequence_wraps() {
    let mut e = board(556, 0, 0);
    for value in [0, 0, 15, 0, 0, 0] {
        e.bus_mut().cpu_write(0x5000, value, 0);
    }
    let state = e.save_state().unwrap();
    for _ in 0..2 {
        for (addr, value) in [(0x5000, 0x8f), (0xf000, 14), (0xf004, 15), (0xf008, 6)] {
            e.bus_mut().cpu_write(addr, value, 0);
        }
        assert_irq_after(&mut e, 2);
        e.load_state(&state).unwrap();
    }
    // A2/A3 aliases must also acknowledge the shared line, including
    // when A11 reverses their order.
    for ack in [0xf008, 0xf00c, 0xf804, 0xf80c] {
        for addr in [0xc000, 0xc001, 0xe001] {
            e.bus_mut().cpu_write(addr, 0, 0);
        }
        hblank(&mut e);
        assert!(e.cart().irq_line());
        e.bus_mut().cpu_write(0x5000, 0x8f, 0);
        e.bus_mut().cpu_write(ack, 0, 0);
        assert!(!e.cart().irq_line(), "acknowledge at ${ack:04x}");
        e.load_state(&state).unwrap();
    }
}

#[test]
fn multicart_power_cycle_drops_pending_vrc4_timers_and_bank_registers() {
    for id in [351, 556] {
        let mut e = board(id, 0, 0);
        let select = |e: &mut Emulator| {
            let values: &[u8] = if id == 351 { &[3] } else { &[0, 0, 0x8f] };
            for &value in values {
                e.bus_mut().cpu_write(0x5000, value, 0);
            }
        };
        select(&mut e);
        let bank = e.bus().peek(0x8000);
        let pin = if id == 351 { 2 } else { 4 };
        for (addr, value) in [
            (0x8000, 5),
            (0xf000, 15),
            (0xf000 | pin, 15),
            (0xf000 | (pin * 2), 6),
        ] {
            e.bus_mut().cpu_write(addr, value, 0);
        }
        assert_ne!(e.bus().peek(0x8000), bank);
        assert_irq_after(&mut e, 1);
        e.reset();
        tick(&mut e, 256);
        assert!(!e.cart().irq_line(), "{id} in menu");
        select(&mut e);
        assert_eq!(e.bus().peek(0x8000), bank);
        tick(&mut e, 256);
        assert!(!e.cart().irq_line(), "{id} after reselect");
    }
}

#[test]
fn m183_vrc4e_irq_preserves_the_scanline_prescaler_and_pending_line() {
    let mut e = board(183, 0, 0);
    // $C3 requires 61 prescaler clocks, or ceil(61 * 341 / 3) CPU cycles.
    for (addr, value) in [(0xf000, 3), (0xf004, 12), (0xf008, 2)] {
        e.bus_mut().cpu_write(addr, value, 0);
    }
    tick(&mut e, 337);
    let partial = e.save_state().unwrap();
    assert_irq_after(&mut e, 6934 - 337);
    let pending = e.save_state().unwrap();
    e.bus_mut().cpu_write(0xf00c, 0, 0);
    tick(&mut e, 7000);
    assert!(!e.cart().irq_line());

    let mut restored = board(183, 0, 0);
    restored.load_state(&partial).unwrap();
    assert_irq_after(&mut restored, 6934 - 337);
    restored.reset();
    assert!(!restored.cart().irq_line());
    restored.load_state(&pending).unwrap();
    assert!(restored.cart().irq_line());
    restored.bus_mut().cpu_write(0xf008, 0, 0);
    assert!(!restored.cart().irq_line());
}

#[test]
fn x1017_gates_irq_independently_and_reloads_on_acknowledge() {
    for mapper in [82, 552] {
        for (latch, stopped, ack) in [(0, 17, 1), (1, 48, 32), (255, 4112, 4096)] {
            let mut e = board(mapper, 0, 0x70);
            e.bus_mut().cpu_write(0x7efd, latch, 0);
            e.bus_mut().cpu_write(0x7efe, 7, 0);
            tick(&mut e, stopped * 2);
            assert!(!e.cart().irq_line());
            e.bus_mut().cpu_write(0x7efe, 3, 0);
            tick(&mut e, stopped - 1);
            let state = e.save_state().unwrap();
            assert_irq_after(&mut e, 1);
            e.bus_mut().cpu_write(0x7efe, 1, 0);
            tick(&mut e, 10);
            assert!(!e.cart().irq_line());
            e.bus_mut().cpu_write(0x7efe, 3, 0);
            assert!(e.cart().irq_line());
            e.bus_mut().cpu_write(0x7eff, 0xff, 0);
            assert_irq_after(&mut e, ack);
            e.reset();
            assert!(!e.cart().irq_line());
            e.load_state(&state).unwrap();
            assert_irq_after(&mut e, 1);
            e.bus_mut().cpu_write(0x7efe, 0, 0);
            tick(&mut e, 1);
            e.bus_mut().cpu_write(0x7efe, 3, 0);
            assert_irq_after(&mut e, stopped);
        }
    }
}

#[test]
fn ss88006_selects_counter_width_and_acknowledges_reload() {
    let mut emu = board(18, 0, 0);
    for (addr, value) in [(0xE000, 4), (0xE001, 4), (0xE002, 2), (0xE003, 1)] {
        emu.bus_mut().cpu_write(addr, value, 0);
    }
    for (mode, cycles) in [(1, 0x1244), (3, 0x244), (5, 0x44), (9, 4), (15, 4)] {
        emu.bus_mut().cpu_write(0xF000, 0, 0);
        assert!(!emu.cart().irq_line());
        emu.bus_mut().cpu_write(0xF001, mode, 0);
        tick(&mut emu, 2);
        let state = emu.save_state().unwrap();
        emu.bus_mut().cpu_write(0xF001, 0, 0);
        emu.load_state(&state).unwrap();
        assert_irq_after(&mut emu, cycles - 2);
    }
    // Switching back to 16 bits exposes the retained upper nibbles.
    emu.bus_mut().cpu_write(0xF001, 1, 0);
    assert_irq_after(&mut emu, 0x1240);
}

#[test]
fn ss88006_speech_leaves_mirroring_alone_and_ram_protection_survives_restore() {
    let mut emu = board(18, 0, 0x70);
    let bus = emu.bus_mut();
    bus.cpu_write(0xF002, 3, 0);
    bus.cpu_write(0xF003, 1, 0);
    bus.cpu_write(0x9002, 3, 0);
    bus.cpu_write(0x6123, 0x5A, 0);
    bus.cpu_write(0x9002, 1, 0);
    let state = emu.save_state().unwrap();
    emu.cart_mut().power_on();
    emu.load_state(&state).unwrap();
    assert_eq!(emu.cart().data.mirroring, Mirroring::SingleHigh);
    let bus = emu.bus_mut();
    bus.cpu_write(0x6123, 0xA5, 0);
    assert_eq!(bus.cpu_read(0x6123, 0), 0x5A);
    for disabled in [0, 2] {
        bus.cpu_write(0x9002, disabled, 0);
        bus.cpu_write(0x6123, 0x33, 0);
        bus.open_bus = 0x88;
        assert_eq!(bus.cpu_read(0x6123, 0), 0x88);
    }
    bus.cpu_write(0x9002, 3, 0);
    assert_eq!(bus.cpu_read(0x6123, 0), 0x5A);
}

#[test]
fn sunsoft3_interrupts_once_on_unsigned_underflow() {
    let mut emu = board(67, 0, 0);
    for count in [0u16, 1, 0x7FFF, 0x8001, 0xFFFF] {
        emu.bus_mut().cpu_write(0xD800, 0, 0);
        for byte in count.to_be_bytes() {
            emu.bus_mut().cpu_write(0xC800, byte, 0);
        }
        emu.bus_mut().cpu_write(0xD800, 0x10, 0);
        let state = emu.save_state().unwrap();
        emu.cart_mut().power_on();
        emu.load_state(&state).unwrap();
        assert_irq_after(&mut emu, usize::from(count) + 1);
        tick(&mut emu, 5);
        emu.bus_mut().cpu_write(0xD800, 0x10, 0);
        assert_irq_after(&mut emu, 65536);
    }
}

fn fme7(emu: &mut Emulator, command: u8, value: u8) {
    emu.bus_mut().cpu_write(0x8000, command, 0);
    emu.bus_mut().cpu_write(0xA000, value, 0);
}

#[test]
fn fme7_clock_and_irq_output_are_independent() {
    let mut emu = board(69, 0, 0);
    fme7(&mut emu, 14, 4);
    fme7(&mut emu, 15, 0);
    fme7(&mut emu, 13, 1);
    tick(&mut emu, 8);
    assert!(!emu.cart().irq_line());
    fme7(&mut emu, 13, 0x81);
    assert_irq_after(&mut emu, 5);
    fme7(&mut emu, 13, 0x80);
    tick(&mut emu, 65536);
    assert!(!emu.cart().irq_line());

    // Three masked cycles still count. An asserted IRQ also leaves the clock running.
    fme7(&mut emu, 14, 4);
    fme7(&mut emu, 15, 0);
    tick(&mut emu, 3);
    let state = emu.save_state().unwrap();
    emu.cart_mut().power_on();
    emu.load_state(&state).unwrap();
    fme7(&mut emu, 13, 0x81);
    assert_irq_after(&mut emu, 2);
    tick(&mut emu, 2);
    fme7(&mut emu, 13, 0x81);
    assert_irq_after(&mut emu, 65534);
}

#[test]
fn fme7_banked_nvram_survives_power_and_battery_transfer() {
    let mut emu = board(69, 0, 0x90);
    for page in 0..4 {
        fme7(&mut emu, 8, 0xC0 | page);
        emu.bus_mut().cpu_write(0x6000, 0x50 | page, 0);
    }
    let state = emu.save_state().unwrap();
    fme7(&mut emu, 8, 0xC0);
    emu.load_state(&state).unwrap();
    assert_eq!(emu.bus_mut().cpu_read(0x6000, 0), 0x53);
    let battery = emu.cart().battery_bytes();
    let mut loaded = board(69, 0, 0x90);
    loaded.cart_mut().load_battery_bytes(&battery).unwrap();
    loaded.reset();
    loaded.soft_reset();
    for page in 0..4 {
        fme7(&mut loaded, 8, 0xC0 | page);
        assert_eq!(loaded.bus_mut().cpu_read(0x6000, 0), 0x50 | page);
        let cart = loaded.cart();
        assert_eq!(cart.data.wram[usize::from(page) * 8192], 0x50 | page);
        assert_eq!(
            cart.mapper.banked_work_ram(&cart.data).unwrap()[0],
            0x50 | page
        );
    }
    fme7(&mut loaded, 8, 0xC5);
    assert_eq!(loaded.bus_mut().peek(0x6000), 0x51);
}

#[test]
fn vrc7_submappers_decode_the_wired_register_select() {
    for (submapper, expected) in [(0, [0, 5]), (1, [5, 3]), (2, [3, 5])] {
        let mut emu = board(85, submapper, 0);
        let bus = emu.bus_mut();
        bus.cpu_write(0x8008, 3, 0);
        bus.cpu_write(0x8010, 5, 0);
        assert_eq!([bus.peek(0x8000), bus.peek(0xA000)], expected);
    }
}

#[test]
fn vrc7_chr_writes_follow_banks_and_wram_requires_enable() {
    let mut emu = board(85, 2, 0x70);
    let ctx = PpuBusCtx::default();
    emu.bus_mut().cpu_write(0xA000, 3, 0);
    emu.cart_mut().ppu_write(0x123, 0x5A, &ctx);
    emu.bus_mut().cpu_write(0xE000, 0x83, 0);
    emu.bus_mut().cpu_write(0x6123, 0x61, 0);
    let state = emu.save_state().unwrap();
    emu.cart_mut().power_on();
    emu.load_state(&state).unwrap();
    assert_eq!(emu.cart().data.mirroring, Mirroring::SingleHigh);
    assert_eq!(emu.cart_mut().ppu_read(0x123, &ctx), 0x5A);
    emu.bus_mut().cpu_write(0xA000, 0, 0);
    assert_eq!(emu.cart_mut().ppu_read(0x123, &ctx), 0);
    assert_eq!(emu.cart_mut().ppu_read(0xD23, &ctx), 0x5A);
    let bus = emu.bus_mut();
    assert_eq!(bus.cpu_read(0x6123, 0), 0x61);
    bus.cpu_write(0xE000, 3, 0);
    bus.cpu_write(0x6123, 0x55, 0);
    bus.open_bus = 0xAA;
    assert_eq!(bus.cpu_read(0x6123, 0), 0xAA);
    bus.cpu_write(0xE000, 0x80, 0);
    assert_eq!(bus.cpu_read(0x6123, 0), 0x61);
}

#[test]
fn vrc7_cycle_mode_and_acknowledge_survive_restore() {
    for (submapper, pin) in [(1, 8), (2, 16)] {
        let mut emu = board(85, submapper, 0);
        emu.bus_mut().cpu_write(0xE000 | pin, 0xFF, 0);
        emu.bus_mut().cpu_write(0xF000, 2, 0);
        assert_irq_after(&mut emu, 114);
        emu.bus_mut().cpu_write(0xF000, 6, 0);
        assert_irq_after(&mut emu, 1);
        emu.bus_mut().cpu_write(0xF000 | pin, 0, 0);
        tick(&mut emu, 114);
        assert!(!emu.cart().irq_line());
        emu.bus_mut().cpu_write(0xF000, 7, 0);
        assert_irq_after(&mut emu, 1);
        let state = emu.save_state().unwrap();
        emu.cart_mut().power_on();
        emu.load_state(&state).unwrap();
        emu.bus_mut().cpu_write(0xE000 | pin, 0xFF, 0);
        assert!(emu.cart().irq_line());
        emu.bus_mut().cpu_write(0xF000 | pin, 0, 0);
        assert_irq_after(&mut emu, 1);
    }
}
