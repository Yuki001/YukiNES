use yukines_bridge::HostSession;
use yukines_core::mappers::PpuBusCtx;
use yukines_core::rom::{loader, ConsoleKind};
use yukines_core::savestate::{CURRENT_STATE_VERSION, MIN_STATE_VERSION, VT_STATE_VERSION};
use yukines_core::vt::{VtCapabilities, VtChrAccess};
use yukines_core::{EmuError, Emulator};
use yukines_tests::synthetic_rom::{build, Spec};

fn rom(kind: ConsoleKind) -> Vec<u8> {
    let mut rom = build(Spec {
        nes2: true,
        prg_banks16k: 2,
        chr_banks8k: 1,
        ..Spec::default()
    });
    if (kind as u8) <= 2 {
        rom[7] |= kind as u8;
    } else {
        rom[7] |= 3;
        rom[13] = 0xA0 | kind as u8;
    }
    rom
}

fn emulator(kind: ConsoleKind) -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom_from_bytes(&rom(kind), "vt-m0.nes").unwrap();
    emu
}

#[test]
fn nes2_console_kinds_preserve_the_raw_header_field() {
    use ConsoleKind::*;
    let kinds = [
        Standard,
        VsSystem,
        PlayChoice10,
        BitCorp,
        Epsm,
        Vt01Stn,
        Vt02,
        Vt03,
        Vt09,
        Vt32,
        Vt369,
        Um6578,
        FcNetwork,
    ];
    for (code, kind) in kinds.into_iter().enumerate() {
        let cart = loader::parse_ines(&rom(kind), "vt-m0.nes").unwrap();
        assert_eq!(code, cart.console_kind as usize);
        assert_eq!(kind, cart.console_kind);
        assert_eq!(code.min(3), usize::from(cart.console_type));
        assert_eq!((5..=10).contains(&code), kind.is_vt());
        assert_eq!((6..=10).contains(&code), kind.is_onebus_vt());
        let caps = VtCapabilities::for_console(kind);
        assert_eq!(kind.is_onebus_vt(), caps.onebus_ppu);
        assert_eq!((7..=10).contains(&code), caps.bpp4_ext_palette);
        assert_eq!((7..=8).contains(&code), caps.vt03_palette);
        assert_eq!((6..=8).contains(&code), caps.dual_apu);
        assert_eq!(kind == Vt32, caps.vt32_palette);
        assert_eq!(kind == Vt32, caps.vt32_adpcm_alu);
        assert_eq!(kind == Vt369, caps.vt369_palette);
        assert_eq!(kind == Vt369, caps.vt369_spu_and_modes);
    }

    let mut legacy = rom(Vt369);
    legacy[7] &= !0x08;
    assert_eq!(
        Standard,
        loader::parse_ines(&legacy, "old.nes").unwrap().console_kind
    );
    let mut standard_onebus = rom(Standard);
    standard_onebus[8] = 1;
    standard_onebus[13] = Vt369 as u8;
    let cart = loader::parse_ines(&standard_onebus, "onebus.nes").unwrap();
    assert_eq!(256, cart.mapper_number);
    assert_eq!(Standard, cart.console_kind);
}

#[test]
fn misc_rom_uses_the_entire_tail_and_respects_partition_lengths() {
    for len in [0, 255, 256, 4095, 4096, 4351, 4352, 9137] {
        let mut data = rom(ConsoleKind::Vt369);
        data[14] = 1;
        let misc = (0..len).map(|i| (i * 17) as u8).collect::<Vec<_>>();
        data.extend_from_slice(&misc);
        let cart = loader::parse_ines(&data, "vt-misc.nes").unwrap();
        assert_eq!(misc, cart.misc_rom);
        assert_eq!(misc.get(..4096), cart.vt369_embedded_rom());
        assert_eq!(len < 4096, cart.needs_vt369_external_bios());
        assert_eq!(
            (len == 256 || len >= 4352).then(|| &misc[len - 256..]),
            cart.serial_rom_256()
        );
        data[14] = 0xFC;
        assert!(loader::parse_ines(&data, "vt-misc.nes")
            .unwrap()
            .misc_rom
            .is_empty());
    }
}

#[test]
fn internal_ram_mirrors_match_dma_and_debug_access() {
    use ConsoleKind::*;
    for (kind, len) in [
        (Standard, 0x800),
        (Vt01Stn, 0x800),
        (Vt02, 0x800),
        (Vt03, 0x800),
        (Vt09, 0x1000),
        (Vt32, 0x1000),
        (Vt369, 0x1000),
    ] {
        let mut emu = emulator(kind);
        let bus = emu.bus_mut();
        assert_eq!(len, bus.ram_mask + 1);
        assert_eq!(len == 0x1000, VtCapabilities::for_console(kind).ram_4k);
        assert_eq!(kind.is_onebus_vt(), bus.vt_regs.is_some());
        bus.cpu_write(0x0123, 0x12, 0);
        bus.cpu_write(0x0923, 0x34, 0);
        let low = if len == 0x800 { 0x34 } else { 0x12 };
        for (addr, expected) in [(0x0123, low), (0x0923, 0x34), (0x1923, 0x34)] {
            assert_eq!(expected, bus.cpu_read(addr, 0));
            assert_eq!(expected, bus.peek_cpu(addr, 0));
            assert_eq!(expected, bus.peek(addr));
            assert_eq!(expected, bus.dma_fetch(addr, 0));
        }
    }
}

#[test]
fn bridge_exposes_contiguous_ram_with_a_compatible_low_view() {
    let mut session = HostSession::new();
    assert!(session.system_ram_slice().is_empty());
    assert!(session.system_ram_slice_mut().is_empty());
    for (kind, len) in [(ConsoleKind::Standard, 0x800), (ConsoleKind::Vt09, 0x1000)] {
        session.load_bytes(&rom(kind), "vt-m0.nes").unwrap();
        let ram = session.system_ram_slice_mut();
        assert_eq!(len, ram.len());
        ram[len - 1] = 0xAB;
        session.system_ram_mut().unwrap()[0] = 0xCD;
        assert_eq!(0xCD, session.system_ram_slice()[0]);
        assert_eq!(0xAB, session.system_ram_slice()[len - 1]);
        assert_eq!(0x800, session.system_ram().unwrap().len());
    }
}

#[test]
fn vt_register_bus_keeps_full_addresses_and_updates_relative8k() {
    let mut emu = emulator(ConsoleKind::Vt369);
    let bus = emu.bus_mut();
    bus.cpu_write(0x2003, 0x37, 0);
    bus.cpu_write(0x2013, 0xFE, 0);
    bus.cpu_write(0x2103, 0xFF, 0);
    bus.cpu_write(0x3003, 0x55, 0);
    assert_eq!(0x37, bus.ppu.oam_addr);
    assert_eq!(0xFE, bus.cpu_read(0x2013, 0));
    assert_eq!(0xFE, bus.dma_fetch(0x2013, 0));
    bus.cpu_write(0x4161, 0xFA, 0);
    assert_eq!(0xA00, bus.vt_regs.as_ref().unwrap().relative8k);
    bus.cpu_write(0x4160, 0xB5, 0);
    bus.cpu_write(0x411C, 0xFF, 0);
    assert_eq!(0xAB5, bus.vt_regs.as_ref().unwrap().relative8k);
    bus.cpu_write(0x4161, 0xF0, 0);
    assert_eq!(0x0B5, bus.vt_regs.as_ref().unwrap().relative8k);

    let mut standard = emulator(ConsoleKind::Standard);
    standard.bus_mut().cpu_write(0x2013, 0xFE, 0);
    assert_eq!(0xFE, standard.bus().ppu.oam_addr);
}

#[test]
fn vt_ppu_hook_defaults_to_the_existing_mapper_read() {
    let mut emu = emulator(ConsoleKind::Vt02);
    let bus = emu.bus_mut();
    bus.cart.data.chr[0x123] = 0xD4;
    let ctx = PpuBusCtx::default();
    assert_eq!(VtChrAccess::Cpu2007, ctx.vt_access);
    assert_eq!(0, ctx.vt_eva);
    assert!(!ctx.vt_plane_hi && !ctx.vt_v16b_en);
    assert_eq!(
        0xD4,
        bus.cart
            .mapper
            .ppu_read_vt(&bus.cart.data, 0x123, &ctx, bus.vt_regs.as_ref().unwrap())
    );
}

#[test]
fn vt_state_appends_to_v13_and_round_trips_both_register_layouts() {
    let standard = emulator(ConsoleKind::Standard).save_state().unwrap();
    assert_eq!(CURRENT_STATE_VERSION.to_le_bytes(), standard[8..12]);
    for kind in [ConsoleKind::Vt01Stn, ConsoleKind::Vt09] {
        let mut emu = emulator(kind);
        let initial = emu.save_state().unwrap();
        assert_eq!(VT_STATE_VERSION.to_le_bytes(), initial[8..12]);
        let marker = if kind == ConsoleKind::Vt09 { b"VTM2" } else { b"VTM1" };
        assert_eq!(marker, &initial[standard.len()..standard.len() + marker.len()]);
        if kind == ConsoleKind::Vt01Stn {
            assert!(standard[12..] == initial[12..standard.len()]);
        }
        // VT09 now runs the OneBus APU, so its legacy-layout DMC fields can differ.

        let bus = emu.bus_mut();
        bus.cpu_write(0x0040, 0x33, 0);
        if kind.is_onebus_vt() {
            bus.cpu_write(0x0840, 0x77, 0);
            bus.cpu_write(0x20FF, 0x46, 0);
            bus.cpu_write(0x4160, 0x24, 0);
            bus.cpu_write(0x4161, 0xB5, 0);
        }
        let state = emu.save_state().unwrap();
        let mut restored = emulator(kind);
        restored.load_state(&state).unwrap();
        assert_eq!(0x33, restored.bus().peek(0x0040));
        assert_eq!(emu.bus().vt_regs, restored.bus().vt_regs);
        assert_eq!(emu.bus().ram, restored.bus().ram);
        assert_eq!(state, restored.save_state().unwrap());
    }
}

#[test]
fn incompatible_vt_states_are_rejected_before_restore() {
    let mut standard = emulator(ConsoleKind::Standard);
    let mut legacy = standard.save_state().unwrap();
    let mut vt = emulator(ConsoleKind::Vt09);
    let state = vt.save_state().unwrap();
    for version in MIN_STATE_VERSION..=CURRENT_STATE_VERSION {
        legacy[8..12].copy_from_slice(&version.to_le_bytes());
        let err = vt.load_state(&legacy).unwrap_err();
        assert!(
            matches!(err, EmuError::CorruptState(msg) if msg.contains("requires a v14 VT save state"))
        );
    }
    let err = standard.load_state(&state).unwrap_err();
    assert!(matches!(err, EmuError::CorruptState(msg) if msg.contains("requires a VT console")));

    let mut vt32 = emulator(ConsoleKind::Vt32);
    let err = vt32.load_state(&state).unwrap_err();
    assert!(matches!(err, EmuError::CorruptState(msg) if msg.contains("does not match")));

    let mut damaged = state.clone();
    let base_high = damaged.len() - b"VT14".len() - 1;
    damaged[base_high] ^= 1;
    let err = vt.load_state(&damaged).unwrap_err();
    assert!(matches!(err, EmuError::CorruptState(msg) if msg.contains("relative 8 KiB base")));
    assert_eq!(state, vt.save_state().unwrap());
}
