//! Full CPU verification against the nestest golden log (8,991 instructions
//! covering all official and the common unofficial opcodes with exact
//! register/memory/PPU/cycle state per instruction).

use yukines_core::mappers::registry;
use yukines_core::rom::loader;
use yukines_core::rom::Cartridge;
use yukines_core::Emulator;
use yukines_tests::testrom_path;

fn load_nestest() -> Cartridge {
    let data = std::fs::read(testrom_path("nestest.nes")).expect("nestest.nes");
    loader::load_from_bytes(&data, "nestest.nes").expect("nestest loads")
}

#[test]
fn nestest_golden_log_matches() {
    let cart = load_nestest();
    let mut emu = Emulator::new();
    emu.machine = Some(yukines_core::MachineCore::new(yukines_core::bus::Bus::new(
        cart,
        None,
        yukines_core::Machine::Ntsc,
    )));

    // nestest automation-mode power-up state
    {
        let core = emu.machine.as_mut().unwrap();
        core.cpu.pc = 0xC000;
        core.cpu.a = 0;
        core.cpu.x = 0;
        core.cpu.y = 0;
        core.cpu.s = 0xFD;
        core.cpu.set_p(0x24);
        core.cpu.cycle = 7;
        core.cpu.trace_enabled = true;
        // 7 power-up CPU cycles have elapsed: the PPU has ticked 21 dots
        for _ in 0..21 {
            core.bus.tick_ppu();
        }
    }

    let log = std::fs::read_to_string(testrom_path("nestest.log")).expect("nestest.log");
    let expected: Vec<&str> = log.lines().collect();

    let mut first_mismatch: Option<usize> = None;
    let mut mine = String::new();
    let mut want = String::new();
    for (n, line) in expected.iter().enumerate() {
        emu.step_cpu();
        mine = emu.cpu().trace_line.clone().unwrap_or_default();
        want = line.to_string();
        if mine != want {
            first_mismatch = Some(n);
            break;
        }
    }

    if let Some(index) = first_mismatch {
        panic!(
            "CPU trace mismatch at instruction {index} (line {}):\nexpected: {want}\nactual:   {mine}",
            index + 1
        );
    }
    assert_eq!(expected.len(), expected.len());
}

#[test]
fn registry_reports_phase2_mappers() {
    assert!(registry::registered_count() >= 10);
}
