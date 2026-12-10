#![allow(non_snake_case)]

//! FDS disk system tests.

use yukines_core::audio::fds::FdsAudio;
use yukines_core::mappers::CpuBusCtx;
use yukines_core::ppu::Mirroring;
use yukines_core::rom::fds::{BIOS_SIZE, SIDE_SIZE};
use yukines_core::rom::loader;
use yukines_core::{Bus, Cartridge, Emulator, Machine};
use yukines_tests::TempDirGuard;

fn image(sides: usize, header: bool) -> Vec<u8> {
    let mut data = vec![0u8; sides * SIDE_SIZE + if header { 16 } else { 0 }];
    if header {
        data[0..4].copy_from_slice(b"FDS\x1a");
        data[4] = sides as u8;
    }
    for i in 0..sides {
        let p = (if header { 16 } else { 0 }) + i * SIDE_SIZE;
        data[p] = 1;
        data[p + 1..p + 15].copy_from_slice(b"*NINTENDO-HVC*");
        data[p + 21] = i as u8;
        data[p + 56] = 2;
        data[p + 57] = 1;
        data[p + 58] = 3;
        data[p + 71] = 4; // file size
        data[p + 74] = 4;
        data[p + 75] = 0x10;
        data[p + 76] = 0x20;
    }
    data
}

fn bios() -> Vec<u8> {
    let mut data = vec![0u8; BIOS_SIZE];
    // CLI; JMP $E001. IRQ reads the disk byte and records it in CPU RAM.
    data[0..4].copy_from_slice(&[0x58, 0x4C, 1, 0xE0]);
    data[0x100..0x10B].copy_from_slice(&[0xAD, 0x31, 0x40, 0xA6, 1, 0x9D, 0, 2, 0xE6, 1, 0x40]);
    data[0x1FFD] = 0xE0;
    data[0x1FFE] = 0;
    data[0x1FFF] = 0xE1;
    data
}

/// Test harness wrapping the bus surface for FDS tests.
struct TestBus {
    core: yukines_core::MachineCore,
}

impl TestBus {
    fn new(cart: Cartridge) -> TestBus {
        TestBus {
            core: yukines_core::MachineCore::new(Bus::new(cart, None, Machine::Ntsc)),
        }
    }

    fn cart(&self) -> &Cartridge {
        &self.core.bus.cart
    }

    fn cart_mut(&mut self) -> &mut Cartridge {
        &mut self.core.bus.cart
    }

    fn ram(&self) -> &[u8; 0x800] {
        self.core.bus.ram.first_chunk().unwrap()
    }

    fn ram_mut(&mut self) -> &mut [u8; 0x800] {
        self.core.bus.ram.first_chunk_mut().unwrap()
    }

    fn cpu_read(&mut self, addr: u16, cycle: i64) -> u8 {
        self.core.bus.cpu_read(addr, cycle)
    }

    fn cpu_write(&mut self, addr: u16, value: u8, cycle: i64) {
        self.core.bus.cpu_write(addr, value, cycle);
    }

    fn dma_drive_bus(&mut self, value: u8) {
        self.core.bus.dma_drive_bus(value);
    }

    fn set_machine(&mut self, machine: Machine) {
        self.core.bus.set_machine(machine);
        self.core.bus.cart.mapper.set_machine_hint(machine);
    }

    fn step_cpu(&mut self) {
        self.core.step_cpu();
    }

    fn cycle(&self) -> i64 {
        self.core.cpu.cycle
    }

    fn set_pc(&mut self, pc: u16) {
        self.core.cpu.pc = pc;
    }
}

fn machine(sides: usize) -> TestBus {
    let cart = loader::load_fds(&image(sides, true), "fds-test.fds", &bios()).unwrap();
    TestBus::new(cart)
}

fn clock(bus: &mut TestBus, cycles: usize) {
    for _ in 0..cycles {
        let ctx = CpuBusCtx {
            open_bus: bus.core.bus.open_bus,
            machine: bus.core.bus.machine,
            cpu_cycle: 0,
            ..CpuBusCtx::default()
        };
        let core = &mut bus.core;
        let cart = &mut core.bus.cart;
        cart.mapper.cpu_tick(&mut cart.data, &ctx);
    }
}

fn exp_read(bus: &mut TestBus, addr: u16) -> u8 {
    let ctx = CpuBusCtx {
        open_bus: bus.core.bus.open_bus,
        machine: bus.core.bus.machine,
        cpu_cycle: 0,
        ..CpuBusCtx::default()
    };
    let cart = &mut bus.core.bus.cart;
    cart.mapper.cpu_read_exp(&cart.data, addr, &ctx)
}

fn exp_write(bus: &mut TestBus, addr: u16, value: u8) {
    let ctx = CpuBusCtx {
        open_bus: bus.core.bus.open_bus,
        machine: bus.core.bus.machine,
        cpu_cycle: 0,
        ..CpuBusCtx::default()
    };
    let cart = &mut bus.core.bus.cart;
    cart.mapper.cpu_write_exp(&mut cart.data, addr, value, &ctx);
}

fn irq(bus: &TestBus) -> bool {
    bus.cart().irq_line()
}

fn save(bus: &TestBus) -> Vec<u8> {
    let mut w = yukines_core::savestate::StateWriter::new();
    bus.cart().mapper.save_state(&mut w);
    w.into_bytes()
}

fn restore(bus: &mut TestBus, data: &[u8]) -> Result<(), yukines_core::EmuError> {
    let mut r = yukines_core::savestate::StateReader::new(data);
    let cart = bus.cart_mut();
    cart.mapper.load_state(&mut cart.data, &mut r, 12)
}

fn side_of(bus: &TestBus) -> (i32, i32) {
    bus.cart().mapper.fds_side_state()
}

#[test]
fn loads_header_and_raw_sides__header_true() {
    let cart = loader::load_fds(&image(2, true), "fds-test.fds", &bios()).unwrap();
    assert_eq!(20, cart.data.mapper_number);
    assert_eq!(32768, cart.data.wram.len());
    assert_eq!(8192, cart.data.chr.len());
    assert_eq!(2, cart.mapper.fds_side_state().0.max(0) + 2);
    assert!(cart.mapper.side_count() == 2);
    assert_eq!(Mirroring::Vertical, cart.data.mirroring);
}

#[test]
fn loads_header_and_raw_sides__header_false() {
    let cart = loader::load_fds(&image(2, false), "fds-test.fds", &bios()).unwrap();
    assert_eq!(20, cart.data.mapper_number);
    assert_eq!(32768, cart.data.wram.len());
    assert_eq!(8192, cart.data.chr.len());
    assert_eq!(2, cart.mapper.side_count());
    assert_eq!(Mirroring::Vertical, cart.data.mirroring);
}

#[test]
fn rejects_bad_image_and_bios() {
    assert!(loader::load_fds(&image(1, true), "fds-test.fds", &vec![0u8; 8191]).is_err());
    let mut truncated = image(1, true);
    truncated.pop();
    assert!(loader::load_fds(&truncated, "fds-test.fds", &bios()).is_err());
    let mut bad = image(1, true);
    bad[4] = 0;
    assert!(loader::load_fds(&bad, "fds-test.fds", &bios()).is_err());
    let mut bad = image(1, true);
    bad[17] = 0;
    assert!(loader::load_fds(&bad, "fds-test.fds", &bios()).is_err());
}

#[test]
fn maps_all_ram_and_read_only_bios() {
    let mut bus = machine(1);
    for addr in [0x6000u16, 0x7FFF, 0x8000, 0xDFFF] {
        bus.cpu_write(addr, (addr >> 8) as u8, 0);
        assert_eq!((addr >> 8) as u8, bus.cpu_read(addr, 0));
    }
    bus.cpu_write(0xE000, 0xFF, 0);
    assert_eq!(0x58, bus.cpu_read(0xE000, 0));
    bus.core.bus.cart.ppu_write(0x1234, 0xA5, &Default::default());
    assert_eq!(0xA5, bus.core.bus.cart.ppu_read(0x1234, &Default::default()));
}

#[test]
fn timer_one_shot_repeat_disable_and_acknowledgement() {
    let mut bus = machine(1);
    exp_write(&mut bus, 0x4020, 2);
    exp_write(&mut bus, 0x4022, 2);
    clock(&mut bus, 10);
    assert!(!irq(&bus)); // register enable gates timer start
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4022, 2);
    clock(&mut bus, 2);
    assert!(!irq(&bus));
    clock(&mut bus, 1);
    assert!(irq(&bus));
    assert_eq!(1, exp_read(&mut bus, 0x4030) & 1);
    assert!(!irq(&bus));
    clock(&mut bus, 10);
    assert!(!irq(&bus));
    exp_write(&mut bus, 0x4022, 3);
    clock(&mut bus, 3);
    exp_read(&mut bus, 0x4030);
    clock(&mut bus, 3);
    assert!(irq(&bus));
    exp_write(&mut bus, 0x4023, 0);
    assert!(!irq(&bus));
}

#[test]
fn disk_status_open_bus_mirroring_and_side_controls() {
    let mut bus = machine(2);
    bus.dma_drive_bus(0xF8);
    assert_eq!(0xFA, exp_read(&mut bus, 0x4032));
    bus.cart_mut().mapper.eject_fds_disk();
    assert_eq!(0xFF, exp_read(&mut bus, 0x4032));
    bus.cart_mut().mapper.insert_fds_disk(1).unwrap();
    assert_eq!(1, side_of(&bus).0);
    assert!(bus.cart_mut().mapper.insert_fds_disk(2).is_err());
    bus.cart_mut().mapper.set_fds_write_protected(true);
    assert_eq!(6, exp_read(&mut bus, 0x4032) & 7);
    exp_write(&mut bus, 0x4025, 8);
    assert_eq!(Mirroring::Vertical, bus.cart().data.mirroring);
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4025, 8);
    assert_eq!(Mirroring::Horizontal, bus.cart().data.mirroring);
    bus.dma_drive_bus(0x24);
    assert_eq!(0x2C, exp_read(&mut bus, 0x4030));
}

#[test]
fn cpu_firmware_receives_disk_bytes_with_real_irq_and_bus_clocks() {
    let mut bus = machine(1);
    let core = &mut bus.core;
    core.cpu.reset(&mut core.bus);
    bus.cpu_write(0x4017, 0x40, 0); // isolate disk IRQ from the APU frame IRQ
    bus.cpu_write(0x4023, 3, 0);
    bus.cpu_write(0x4025, 0xC5, 0);
    while bus.ram()[1] < 5 && bus.cycle() < 700000 {
        bus.step_cpu();
    }
    assert_eq!(5, bus.ram()[1]);
    assert_eq!(&[1u8, b'*', b'N', b'I', b'N'], &bus.ram()[0x200..0x205]);
    assert_eq!(0, exp_read(&mut bus, 0x4030) & 3);
}

#[test]
fn motor_stop_and_ejection_cancel_transfer() {
    let mut bus = machine(1);
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4025, 0xC5);
    clock(&mut bus, 600000);
    assert!(irq(&bus));
    bus.cart_mut().mapper.eject_fds_disk();
    assert!(!irq(&bus));
    assert_eq!(7, exp_read(&mut bus, 0x4032) & 7);
    bus.cart_mut().mapper.insert_fds_disk(0).unwrap();
    exp_write(&mut bus, 0x4025, 0xC4);
    clock(&mut bus, 600000);
    assert!(!irq(&bus));
    assert_eq!(2, exp_read(&mut bus, 0x4032) & 2);
}

#[test]
fn write_protection_and_battery_blocks_preserve_disk_changes() {
    let mut bus = machine(1);
    let original = bus.cart_mut().mapper.get_battery_blocks();
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4024, 0xA5);
    exp_write(&mut bus, 0x4025, 0xC1);
    bus.cart_mut().mapper.set_fds_write_protected(true);
    clock(&mut bus, 51000);
    assert_eq!(original[0], bus.cart_mut().mapper.get_battery_blocks()[0]);
    bus.cart_mut().mapper.set_fds_write_protected(false);
    clock(&mut bus, 150);
    let changed = bus.cart_mut().mapper.get_battery_blocks();
    assert!(changed[0][..20].contains(&0xA5));

    let mut copy = machine(1);
    copy.cart_mut().mapper.set_battery_blocks(&changed);
    assert_eq!(changed[0], copy.cart_mut().mapper.get_battery_blocks()[0]);
}

#[test]
fn mid_transfer_state_resumes_exactly_and_rejects_other_disk() {
    let mut bus = machine(1);
    exp_write(&mut bus, 0x4023, 3);
    exp_write(&mut bus, 0x4025, 0xCD);
    clock(&mut bus, 580000);
    let state = save(&bus);
    clock(&mut bus, 750);
    let expected = save(&bus);
    restore(&mut bus, &state).unwrap();
    clock(&mut bus, 750);
    assert_eq!(expected, save(&bus));
    let mut other = machine(2);
    assert!(restore(&mut other, &state).is_err());
}

#[test]
fn block_crc_and_inter_block_gap_preserve_data_and_clear_transfer_irq() {
    let mut bus = machine(1);
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4025, 0xC5);
    // Head delay, leading gap and suppressed IRQ on the $80 block mark.
    clock(&mut bus, 50001 + 3537 * 150 + 1);
    assert!(!irq(&bus));
    assert_eq!(0x80, exp_read(&mut bus, 0x4031));
    let mut bytes = [0u8; 58];
    for byte in bytes.iter_mut() {
        clock(&mut bus, 150);
        assert!(irq(&bus));
        *byte = exp_read(&mut bus, 0x4031);
        assert!(!irq(&bus));
    }
    let image = image(1, true);
    assert_eq!(&image[16..16 + 56], &bytes[..56]);
    exp_write(&mut bus, 0x4025, 0xD5);
    clock(&mut bus, 150);
    assert_eq!(0, exp_read(&mut bus, 0x4030) & 16); // generated block CRC verifies
    exp_write(&mut bus, 0x4025, 0x85);
    clock(&mut bus, 150);
    exp_read(&mut bus, 0x4030);
    clock(&mut bus, 120 * 150);
    assert!(!irq(&bus));
    exp_write(&mut bus, 0x4025, 0xC5);
    clock(&mut bus, 150);
    assert!(!irq(&bus));
    clock(&mut bus, 150);
    assert_eq!(2, exp_read(&mut bus, 0x4031)); // file-count block
}

#[test]
fn disk_acknowledgement_does_not_clear_pending_timer() {
    let mut bus = machine(1);
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4022, 2);
    clock(&mut bus, 1);
    exp_read(&mut bus, 0x4031);
    assert!(irq(&bus));
    exp_write(&mut bus, 0x4025, 0);
    assert!(irq(&bus));
    assert_eq!(1, exp_read(&mut bus, 0x4030) & 1);
    assert!(!irq(&bus));
}

#[test]
fn reset_preserves_ram_disk_and_selected_side_but_clears_irq() {
    let mut bus = machine(2);
    bus.cart_mut().mapper.insert_fds_disk(1).unwrap();
    bus.cpu_write(0xC000, 0x77, 0);
    exp_write(&mut bus, 0x4023, 1);
    exp_write(&mut bus, 0x4022, 2);
    clock(&mut bus, 1);
    assert!(irq(&bus));
    let cart = bus.cart_mut();
    cart.mapper.reset(&mut cart.data);
    assert!(!irq(&bus));
    assert_eq!(0x77, bus.cpu_read(0xC000, 0));
    assert_eq!(1, side_of(&bus).0);
    let cart = bus.cart_mut();
    cart.mapper.power_on(&mut cart.data);
    assert_eq!(1, side_of(&bus).0);
    assert!(!irq(&bus));
}

fn switching_sides(region: Machine, cycles: i32) {
    let mut bus = machine(2);
    bus.set_machine(region);
    bus.cart_mut().mapper.set_machine_hint(region);
    bus.cart_mut().mapper.change_fds_disk(1).unwrap();
    assert_eq!(-1, side_of(&bus).0);
    assert_eq!(1, side_of(&bus).1);
    assert_eq!(7, exp_read(&mut bus, 0x4032) & 7);
    clock(&mut bus, (cycles - 1) as usize);
    assert_eq!(-1, side_of(&bus).0);
    clock(&mut bus, 1);
    assert_eq!(1, side_of(&bus).0);
    assert_eq!(-1, side_of(&bus).1);
    assert_eq!(2, exp_read(&mut bus, 0x4032) & 7);
    let state = save(&bus);
    bus.cart_mut().mapper.change_fds_disk(1).unwrap();
    assert_eq!(state, save(&bus));
}

#[test]
fn switching_sides_exposes_ejection_before_inserting_target__region_ntsc_cycles_2863637() {
    switching_sides(Machine::Ntsc, 2863637);
}

#[test]
fn switching_sides_exposes_ejection_before_inserting_target__region_pal_cycles_2660171() {
    switching_sides(Machine::Pal, 2660171);
}

#[test]
fn switching_sides_exposes_ejection_before_inserting_target__region_dendy_cycles_2837517() {
    switching_sides(Machine::Dendy, 2837517);
}

#[test]
fn cpu_polling_sees_both_ejected_and_inserted_states_during_switch() {
    let mut bus = machine(2);
    bus.cpu_write(0x4017, 0x40, 0);
    // Poll $4032. Mark RAM $10 on ejection and $11 on insertion.
    let code: [u8; 21] = [
        0xAD, 0x32, 0x40, 0x29, 1, 0xF0, 7, 0xA9, 1, 0x85, 0x10, 0x4C, 0, 2, 0xA9, 1, 0x85, 0x11,
        0x4C, 0, 2,
    ];
    let len = code.len();
    bus.ram_mut()[0x200..0x200 + len].copy_from_slice(&code);
    bus.set_pc(0x200);
    bus.core.cpu.set_p(0x24);
    bus.cart_mut().mapper.change_fds_disk(1).unwrap();
    while bus.ram()[0x10] == 0 && bus.cycle() < 1000 {
        bus.step_cpu();
    }
    assert_eq!(1, bus.ram()[0x10]);
    assert_eq!(0, bus.ram()[0x11]);
    while bus.ram()[0x11] == 0 && bus.cycle() < 2900000 {
        bus.step_cpu();
    }
    assert_eq!(1, bus.ram()[0x11]);
    assert_eq!(1, side_of(&bus).0);
}

#[test]
fn pending_switch_restores_and_ejection_cancels_it() {
    let mut bus = machine(2);
    bus.cart_mut().mapper.change_fds_disk(1).unwrap();
    clock(&mut bus, 1000);
    let state = save(&bus);
    clock(&mut bus, (2863637 - 1000) as usize);
    assert_eq!(1, side_of(&bus).0);
    restore(&mut bus, &state).unwrap();
    assert_eq!(-1, side_of(&bus).0);
    assert_eq!(1, side_of(&bus).1);
    clock(&mut bus, (2863637 - 1001) as usize);
    assert_eq!(-1, side_of(&bus).0);
    clock(&mut bus, 1);
    assert_eq!(1, side_of(&bus).0);
    bus.cart_mut().mapper.change_fds_disk(0).unwrap();
    bus.cart_mut().mapper.eject_fds_disk();
    clock(&mut bus, 3000000);
    assert_eq!(-1, side_of(&bus).0);
    assert_eq!(-1, side_of(&bus).1);
    bus.cart_mut().mapper.change_fds_disk(1).unwrap();
    assert_eq!(1, side_of(&bus).0); // explicit insertion after ejection is immediate
}

#[test]
fn version11_fds_state_still_loads_without_pending_switch() {
    let mut bus = machine(2);
    let full = save(&bus);
    let old_state = &full[..full.len() - 8];
    bus.cart_mut().mapper.change_fds_disk(1).unwrap();
    let mut r = yukines_core::savestate::StateReader::new(old_state);
    let cart = bus.cart_mut();
    cart.mapper.load_state(&mut cart.data, &mut r, 11).unwrap();
    assert_eq!(0, side_of(&bus).0);
    assert_eq!(-1, side_of(&bus).1);
}

#[test]
fn wave_write_gate_readback_gain_and_master_volume() {
    let mut audio = FdsAudio::new();
    audio.write(0x4040, 63);
    audio.write(0x4089, 128);
    assert_eq!(0xC0, audio.read(0x4040, 0xC0));
    for addr in 0x4040..=0x407F {
        audio.write(addr, 0xFF);
    }
    assert_eq!(0xFF, audio.read(0x4040, 0xC0));
    audio.write(0x4080, 0xBF);
    assert_eq!(0xFF, audio.read(0x4090, 0xC0));
    audio.write(0x4089, 0);
    audio.clock();
    let full = audio.output();
    assert!(full > 0.0);
    audio.write(0x4089, 1);
    audio.clock();
    assert!((full * 24.0 / 36.0 - audio.output()).abs() < 1e-5);
}

#[test]
fn envelopes_halt_and_master_speed_zero() {
    let mut audio = FdsAudio::new();
    audio.write(0x408A, 1);
    audio.write(0x4080, 0x40);
    for _ in 0..15 {
        audio.clock();
    }
    assert_eq!(0, audio.read(0x4090, 0));
    audio.clock();
    assert_eq!(1, audio.read(0x4090, 0));
    audio.write(0x4083, 0x40);
    for _ in 0..32 {
        audio.clock();
    }
    assert_eq!(1, audio.read(0x4090, 0));
    audio.write(0x4083, 0);
    audio.write(0x408A, 0);
    for _ in 0..32 {
        audio.clock();
    }
    assert_eq!(1, audio.read(0x4090, 0));
}

#[test]
fn modulation_signed_wrap_and_table_writes_require_halt() {
    let mut audio = FdsAudio::new();
    audio.write(0x4085, 63);
    audio.write(0x4088, 1);
    audio.write(0x4086, 255);
    audio.write(0x4087, 15);
    for _ in 0..17 {
        audio.clock();
    }
    assert_eq!(63, audio.read(0x4097, 0));
    audio.write(0x4087, 128);
    for _ in 0..32 {
        audio.write(0x4088, 1);
    }
    audio.write(0x4087, 15);
    for _ in 0..17 {
        audio.clock();
    }
    assert_eq!(64, audio.read(0x4097, 0)); // +63 wraps to -64
}

#[test]
fn audio_state_is_deterministic_across_wave_and_envelope_clocks() {
    let mut audio = FdsAudio::new();
    audio.write(0x4089, 128);
    for addr in 0x4040..=0x407F {
        audio.write(addr, (addr & 63) as u8);
    }
    audio.write(0x4089, 0);
    audio.write(0x4080, 0xA0);
    audio.write(0x4082, 255);
    audio.write(0x4083, 15);
    let mut w = yukines_core::savestate::StateWriter::new();
    audio.save_state(&mut w);
    let bytes = w.into_bytes();
    let mut r = yukines_core::savestate::StateReader::new(&bytes);
    let mut copy = FdsAudio::new();
    copy.load_state(&mut r).unwrap();
    for _ in 0..1000 {
        audio.clock();
        copy.clock();
        assert_eq!(audio.output(), copy.output());
    }
}

#[test]
fn file_zip_battery_and_full_machine_state_integration() {
    let dir = TempDirGuard::new("yukines-fds");
    let image_path = dir.join("disk.fds");
    let bios_path = dir.join("disksys.rom");
    let data = image(2, true);
    std::fs::write(&image_path, &data).unwrap();
    std::fs::write(&bios_path, bios()).unwrap();

    let zip_path = dir.join("disk.zip");
    {
        let file = std::fs::File::create(&zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("disk.fds", options).unwrap();
        use std::io::Write;
        zip.write_all(&data).unwrap();
        zip.finish().unwrap();
    }

    let mut emu = Emulator::new();
    emu.config.fds_bios_path = bios_path.to_string_lossy().to_string();
    emu.load_rom(&zip_path.to_string_lossy()).unwrap();
    // ZIP dispatch with an FDS payload needs the BIOS too.
    assert!(emu.is_fds());

    emu.load_fds(&image_path.to_string_lossy()).unwrap();
    emu.insert_fds_disk(1).unwrap();
    emu.bus_mut().cpu_write(0xB123, 0x55, 0);
    let state = emu.save_state().unwrap();
    emu.eject_fds_disk();
    emu.bus_mut().cpu_write(0xB123, 0, 0);
    emu.load_state(&state).unwrap();
    assert_eq!(1, emu.bus().cart.mapper.fds_side_state().0);
    assert_eq!(0x55, emu.bus_mut().cpu_read(0xB123, 0));
    emu.reset();
    assert_eq!(0xE000, emu.cpu().pc);
    emu.save_battery();
    assert!(std::path::Path::new(&image_path).with_extension("sav").exists());
    assert_eq!(data, std::fs::read(&image_path).unwrap());
    emu.load_fds(&image_path.to_string_lossy()).unwrap();
    assert_eq!(0x55, emu.bus_mut().cpu_read(0xB123, 0));
}
