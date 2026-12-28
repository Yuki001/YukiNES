//! Exercise the cartridge bus with synthetic data, including partially
//! decoded register addresses that a game's normal startup might never hit.
use yukines_core::error::EmuError;
use yukines_core::ppu::Mirroring;
use yukines_core::Emulator;
use yukines_tests::synthetic_rom::{build, Spec};

#[derive(Debug, PartialEq, Eq)]
struct Mapping {
    prg: [u8; 8],
    low: [u8; 8],
    chr: [u8; 8],
    nametables: [u8; 4],
    mirroring: Mirroring,
    irq: bool,
}

fn sample(e: &mut Emulator) -> Mapping {
    Mapping {
        prg: std::array::from_fn(|i| e.bus_mut().cpu_read(0x8000 + 4096 * i as u16, 0)),
        low: std::array::from_fn(|i| e.bus_mut().cpu_read(0x6000 + 1024 * i as u16, 0)),
        chr: std::array::from_fn(|i| e.cart_mut().ppu_read(1024 * i as u16, &Default::default())),
        nametables: std::array::from_fn(|i| e.bus().peek_nametable(0x2027 + 0x411 * i as u16)),
        mirroring: e.cart().data.mirroring,
        irq: e.cart().irq_line(),
    }
}

// Read from a disposable copy. Actual CPU reads can advance serial ports,
// switch banks or acknowledge IRQs. Peeks must show the same data each time.
fn verify_debug_reads(e: &mut Emulator, mapper: &str, pass: u32) {
    for addr in [
        0x4020, 0x4030, 0x4035, 0x410e, 0x410f, 0x4119, 0x412d, 0x4140, 0x4142, 0x4143, 0x414b,
        0x4153, 0x415c, 0x418a, 0x41b9, 0x41e1, 0x4100, 0x412c, 0x4151, 0x415f, 0x4201, 0x4280,
        0x4282, 0x4800, 0x5000, 0x5002, 0x5032, 0x5204, 0x5300, 0x5500, 0x5800, 0x5c00, 0x5fff,
        0x6000, 0x6003, 0x6800, 0x7000, 0x7800, 0x7fff, 0x8000, 0x9000, 0xa001, 0xc003, 0xce97,
        0xe000, 0xfffa, 0xfffc, 0xffff,
    ] {
        let value = e.bus().peek(addr);
        assert_eq!(
            e.bus().peek(addr),
            value,
            "mapper {mapper} pass {pass} peek ${addr:04x}"
        );
        assert_eq!(
            e.bus_mut().cpu_read(addr, 0),
            value,
            "mapper {mapper} pass {pass} read ${addr:04x}"
        );
    }
}

fn machine(rom: &[u8]) -> Result<Emulator, EmuError> {
    let mut e = Emulator::new();
    e.config.auto_patch = false;
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.load_rom_from_bytes(rom, "power.nes")?;
    Ok(e)
}

#[test]
fn rare_registers_survive_soft_reset_but_not_power_loss() {
    for (mapper, addr, value) in [
        (43, 0x4022, 7),
        (82, 0x7efa, 12),
        (120, 0x41ff, 3),
        (552, 0x7efa, 12),
    ] {
        let rom = build(Spec {
            mapper,
            prg_banks16k: if mapper == 43 { 5 } else { 16 },
            chr_banks8k: 8,
            ..Spec::default()
        });
        let mut e = machine(&rom).unwrap();
        let initial = sample(&mut e);
        let pc = e.cpu().pc;
        e.bus_mut().cpu_write(addr, value, 0);
        if mapper == 43 {
            e.bus_mut().cpu_write(0x4120, 1, 0);
            e.bus_mut().cpu_write(0x4122, 1, 0);
            for _ in 0..4096 {
                e.bus_mut().tick_cart();
            }
            assert!(e.cart().irq_line());
        } else if matches!(mapper, 82 | 552) {
            e.bus_mut().cpu_write(0x7ef6, 3, 0);
            e.bus_mut().cpu_write(0x7ef0, 12, 0);
        }
        let programmed = sample(&mut e);
        assert_ne!(programmed, initial);
        let state = e.save_state().unwrap();
        e.soft_reset();
        assert_eq!(sample(&mut e), programmed);
        e.reset();
        assert_eq!(e.cpu().pc, pc);
        assert_eq!(sample(&mut e), initial);
        e.load_state(&state).unwrap();
        assert_eq!(sample(&mut e), programmed);
    }
}

#[test]
fn tony_bank_switch_changes_the_next_opcode_fetch() {
    let mut rom = build(Spec {
        mapper: 43,
        prg_banks16k: 5,
        ..Spec::default()
    });
    // Enter bank 5, select bank 6 from within the switchable window, then
    // observe the immediate operand of the very next instruction.
    let prg = &mut rom[16..];
    prg[0x13ffc..0x13ffe].copy_from_slice(&0xc000u16.to_le_bytes());
    prg[5 * 8192..5 * 8192 + 5].copy_from_slice(&[0xa9, 7, 0x8d, 0x22, 0x40]);
    prg[6 * 8192 + 5..6 * 8192 + 7].copy_from_slice(&[0xa9, 0x63]);
    let mut e = machine(&rom).unwrap();
    e.bus_mut().cpu_write(0x4022, 6, 0);
    assert_eq!(e.cpu().pc, 0xc000);
    e.step_cpu();
    e.step_cpu();
    let state = e.save_state().unwrap();
    let mut fresh = machine(&rom).unwrap();
    fresh.load_state(&state).unwrap();
    for emu in [&mut e, &mut fresh] {
        emu.step_cpu();
        assert_eq!(emu.cpu().pc, 0xc007);
        assert_eq!(emu.cpu().a, 0x63);
    }
}

fn program(e: &mut Emulator, pass: u32) {
    match pass {
        0 => (), // Save before the first latch write.
        1 => {
            for value in [0x33, 0xA2, 0x17, 0x00, 0x86, 0x01] {
                for addr in [
                    0x4100, 0x5000, 0x5001, 0x5002, 0x5100, 0x5117, 0x5800, 0x5FF0, 0x6000, 0x6001,
                    0x6002, 0x6003, 0x6500, 0x7000, 0x7FFF, 0x8000, 0x8001, 0x8003, 0x8155, 0x9000,
                    0x9FFF, 0xA000, 0xA001, 0xA003, 0xB000, 0xB001, 0xC000, 0xC001, 0xD000, 0xE000,
                    0xE001, 0xF000, 0xFFF3, 0xFFFF,
                ] {
                    e.bus_mut().cpu_write(addr, value, 17);
                }
            }
        }
        _ => {
            // Fixed seeds make an address-decoder failure reproducible.
            let mut seed = pass * 17 + 23;
            for _ in 0..100 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let addr = 0x4020 + (seed % 0xBFE0) as u16;
                e.bus_mut().cpu_write(addr, (seed >> 23) as u8, 2000);
            }
        }
    }
}

fn exercise_ram(e: &mut Emulator) {
    let bus = e.bus_mut();
    for page in 0..4 {
        bus.ppu.poke_nametable(
            &mut bus.cart,
            None,
            0x2027 + 0x411 * page,
            (0x30 + page) as u8,
        );
    }
    let cart = e.cart_mut();
    for page in 0..8 {
        let addr = page * 1024;
        cart.ppu_clock(addr, &Default::default());
        cart.ppu_write(addr, (5 + page * 13) as u8, &Default::default());
    }
    for _ in 0..164 {
        cart.mapper.cpu_tick(&mut cart.data, &Default::default());
    }
}

fn exercise_board(rom: &[u8], mut e: Emulator) {
    let data = &e.cart().data;
    let id = format!(
        "{}.{} {:08X}",
        data.mapper_number, data.submapper, data.rom_crc32
    );
    let boot = sample(&mut e);
    let pc = e.cpu().pc;
    for pass in 0..6 {
        program(&mut e, pass);
        if pass != 0 {
            exercise_ram(&mut e);
        }
        // Sample after saving. Some read ports have side effects.
        let state = e.save_state().unwrap();
        let written = sample(&mut e);
        let mut other = machine(rom).unwrap();
        other
            .load_state(&state)
            .unwrap_or_else(|err| panic!("mapper {id} pass {pass}: {err}"));
        assert!(
            other.save_state().unwrap() == state,
            "mapper {id} pass {pass} serialized state"
        );
        assert_eq!(sample(&mut other), written, "mapper {id} pass {pass} load");
        // Reset may change the actual mapping without changing the
        // bank-select latch. Saving at that point must preserve both.
        e.soft_reset();
        other.soft_reset();
        let reset_state = e.save_state().unwrap();
        assert_eq!(
            other.cpu().pc,
            e.cpu().pc,
            "mapper {id} pass {pass} soft vector"
        );
        let reset = sample(&mut e);
        assert_eq!(
            sample(&mut other),
            reset,
            "mapper {id} pass {pass} soft reset"
        );
        other.load_state(&reset_state).unwrap();
        assert!(
            other.save_state().unwrap() == reset_state,
            "mapper {id} pass {pass} serialized reset"
        );
        assert_eq!(
            sample(&mut other),
            reset,
            "mapper {id} pass {pass} warm load"
        );
        other.load_state(&state).unwrap();
        verify_debug_reads(&mut other, &id, pass);
        // A power cycle must be equivalent to another cartridge with
        // the same persistent chips. Never write to the user's disks.
        let saved = e.cart().data.battery.then(|| e.cart().battery_bytes());
        e.reset();
        assert_eq!(e.cpu().pc, pc, "mapper {id} pass {pass} vector");
        let actual = sample(&mut e);
        if let Some(bytes) = saved {
            assert!(
                e.cart().battery_bytes() == bytes,
                "mapper {id} pass {pass} battery loss"
            );
            let mut fresh = machine(rom).unwrap();
            fresh.cart_mut().load_battery_bytes(&bytes).unwrap();
            assert!(
                fresh.cart().battery_bytes() == bytes,
                "mapper {id} pass {pass} battery import"
            );
            assert_eq!(
                actual,
                sample(&mut fresh),
                "mapper {id} pass {pass} power with battery"
            );
        } else {
            assert_eq!(actual, boot, "mapper {id} pass {pass} power");
        }
    }
}

fn visit_boards(
    vertical: bool,
    ram: bool,
    sub: u8,
    prepare: fn(&mut [u8]),
    exercise: fn(&[u8], Emulator),
) {
    let mut rom = build(Spec {
        prg_banks16k: 32,
        chr_banks8k: if ram { 0 } else { 32 },
        prg_ram_byte10: 7,
        vertical,
        ..Spec::default()
    });
    if ram {
        rom[11] = 9; // 32 KiB of volatile pattern RAM.
    }
    for (index, bank) in rom[16..].chunks_exact_mut(1024).enumerate() {
        bank.fill(index as u8);
        // Leave some high bits available on boards with bus conflicts.
        bank[3] = 255;
        bank[0x155] = 255;
    }
    let mut count = 0;
    for id in (0u16..=801).chain([3870, 3872, 3927]) {
        if id == 20 {
            continue; // FDS requires a disk image and BIOS.
        }
        // These boards only decode a specific submapper and CHR ROM layout.
        if matches!(id, 220 | 800 | 801 | 3927) {
            let mut image = build(Spec {
                mapper: id,
                submapper: u8::from(id == 220),
                prg_banks16k: if id == 3927 { 32 } else { 2 },
                chr_banks8k: if id == 3927 { 64 } else { 3 },
                vertical,
                ..Spec::default()
            });
            prepare(&mut image);
            exercise(&image, machine(&image).unwrap());
            count += 1;
            continue;
        }
        rom[6] = ((id as u8) << 4) | u8::from(vertical);
        rom[7] = (id as u8 & 0xF0) | 8;
        rom[8] = ((id >> 8) as u8) | (sub << 4);
        prepare(&mut rom);
        let e = match machine(&rom) {
            Ok(e) => e,
            Err(EmuError::UnsupportedMapper(n)) if n == id => continue,
            Err(err) => panic!("mapper {id} failed to load: {err}"),
        };
        count += 1;
        exercise(&rom, e);
    }
    assert_eq!(
        count + 1,
        yukines_core::mappers::registry::registered_count()
    );
}

fn check_boards(vertical: bool, ram: bool, sub: u8) {
    visit_boards(vertical, ram, sub, |_| {}, exercise_board);
}

#[test]
fn pattern_batteries_have_the_same_contents_after_power_and_fresh_import() {
    fn prepare(rom: &mut [u8]) {
        rom[6] |= 2;
        rom[11] = 0x66; // 4 KiB volatile and 4 KiB of CHR NVRAM.
    }
    fn check(rom: &[u8], mut e: Emulator) {
        let id = e.cart().data.mapper_number;
        let addrs = std::array::from_fn::<_, 8, _>(|i| i as u16 * 1024 + 0x21);
        let sample =
            |e: &mut Emulator| addrs.map(|a| e.cart_mut().ppu_read(a, &Default::default()));
        // Some slots hold ROM or are aliases. Power and a fresh import
        // must agree even when the header describes an unpopulated socket.
        for (addr, value) in addrs.into_iter().zip(0xe1..) {
            e.cart_mut().ppu_write(addr, value, &Default::default());
        }
        let bytes = e.cart().battery_bytes();
        e.reset();
        let mut fresh = machine(rom).unwrap();
        fresh.cart_mut().load_battery_bytes(&bytes).unwrap();
        assert!(e.cart().battery_bytes() == bytes, "mapper {id} power");
        assert!(fresh.cart().battery_bytes() == bytes, "mapper {id} import");
        assert_eq!(sample(&mut e), sample(&mut fresh), "mapper {id} CHR");
    }
    for ram in [false, true] {
        visit_boards(false, ram, 0, prepare, check);
    }
}

#[test]
fn horizontal_header_mapper_states_and_power_cycles() {
    check_boards(false, false, 0);
}

#[test]
fn vertical_header_mapper_states_and_power_cycles() {
    check_boards(true, false, 0);
}

#[test]
fn horizontal_header_volatile_ram_and_power_cycles() {
    check_boards(false, true, 0);
}

#[test]
fn vertical_header_volatile_ram_and_power_cycles() {
    check_boards(true, true, 0);
}

#[test]
#[ignore = "exhaustive NES 2.0 header stress test, run with --release"]
fn nonzero_submapper_headers() {
    // Reserved encodings need consistent power and state behavior too.
    // This test makes no assumptions about the existence of those PCBs.
    for sub in 1..16 {
        for vertical in [false, true] {
            for ram in [false, true] {
                check_boards(vertical, ram, sub);
            }
        }
    }
}

#[test]
#[ignore = "set MAPPER_STRESS_ROMS to one or more paths, run with --release"]
fn external_cartridges() {
    let roots = std::env::var_os("MAPPER_STRESS_ROMS").expect("MAPPER_STRESS_ROMS");
    let mut stack: Vec<_> = std::env::split_paths(&roots).collect();
    let mut files = 0;
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                if !entry.file_type().unwrap().is_symlink() {
                    stack.push(entry.path());
                }
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nes"))
        {
            let bytes = std::fs::read(&path).unwrap();
            let e = machine(&bytes).unwrap_or_else(|err| panic!("{} {err}", path.display()));
            exercise_board(&bytes, e);
            files += 1;
        }
    }
    assert!(files > 0, "no NES files found");
    eprintln!("checked {files} cartridges");
}
