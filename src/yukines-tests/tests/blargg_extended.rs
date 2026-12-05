#![allow(non_snake_case)]

//! Additional blargg suites (P3/T09): APU 2005, apu_reset, PAL APU, CPU
//! interrupts/reset/exec-space, dummy writes, DMC DMA, instr_misc/timing,
//! branch timing, PPU 2005 / open bus and sprite overflow.

use yukines_core::Machine;
use yukines_tests::{blargg, blargg_rom_tests, console, testrom_path};

blargg_rom_tests! {
    instr_misc__name_01_abs_x_wrap => "instr_misc/01-abs_x_wrap.nes";
    instr_misc__name_02_branch_wrap => "instr_misc/02-branch_wrap.nes";
    instr_misc__name_03_dummy_reads => "instr_misc/03-dummy_reads.nes";
    instr_misc__name_04_dummy_reads_apu => "instr_misc/04-dummy_reads_apu.nes";

    cpu_interrupts__name_1_cli_latency => "cpu_interrupts/1-cli_latency.nes", max_frames = 2000;
    cpu_interrupts__name_2_nmi_and_brk => "cpu_interrupts/2-nmi_and_brk.nes", max_frames = 2000;
    cpu_interrupts__name_3_nmi_and_irq => "cpu_interrupts/3-nmi_and_irq.nes", max_frames = 2000;
    cpu_interrupts__name_4_irq_and_dma => "cpu_interrupts/4-irq_and_dma.nes", max_frames = 2000;
    cpu_interrupts__name_5_branch_delays_irq => "cpu_interrupts/5-branch_delays_irq.nes", max_frames = 2000;

    cpu_reset__name_ram_after_reset => "ram_after_reset.nes", max_frames = 600;
    cpu_reset__name_registers => "registers.nes", max_frames = 600;

    cpu_dummy_writes__name_cpu_dummy_writes_oam => "misc/cpu_dummy_writes_oam.nes", max_frames = 3000;
    cpu_dummy_writes__name_cpu_dummy_writes_ppumem => "misc/cpu_dummy_writes_ppumem.nes", max_frames = 3000;

    cpu_exec_space__name_test_cpu_exec_space_apu => "cpu_exec_space/test_cpu_exec_space_apu.nes", max_frames = 3000;
    cpu_exec_space__name_test_cpu_exec_space_ppuio => "cpu_exec_space/test_cpu_exec_space_ppuio.nes", max_frames = 3000;

    apu_reset__name_4015_cleared => "apu_reset/4015_cleared.nes", max_frames = 3000;
    apu_reset__name_4017_timing => "apu_reset/4017_timing.nes", max_frames = 3000;
    apu_reset__name_4017_written => "apu_reset/4017_written.nes", max_frames = 3000;
    apu_reset__name_irq_flag_cleared => "apu_reset/irq_flag_cleared.nes", max_frames = 3000;
    apu_reset__name_len_ctrs_enabled => "apu_reset/len_ctrs_enabled.nes", max_frames = 3000;
    apu_reset__name_works_immediately => "apu_reset/works_immediately.nes", max_frames = 3000;

    branch_timing => "instr_timing/2-branch_timing.nes";

    ppu_open_bus => "ppu_open_bus/ppu_open_bus.nes", max_frames = 2000;

}

#[test]
fn dmc_dma__name_dma_2007_write() {
    console::assert_passed(&testrom_path("dmc_dma/dma_2007_write.nes"), 600, |_| {});
}

#[test]
fn dmc_dma__name_read_write_2007() {
    console::assert_passed(&testrom_path("dmc_dma/read_write_2007.nes"), 600, |_| {});
}

#[test]
fn instr_timing() {
    console::assert_passed(&testrom_path("instr_timing/1-instr_timing.nes"), 6000, |_| {});
}

#[test]
fn branch_timing__name_2_backward_branch() {
    console::assert_passed(
        &testrom_path("branch_timing/2.Backward_Branch.nes"),
        1200,
        |_| {},
    );
}

#[test]
fn branch_timing__name_3_forward_branch() {
    console::assert_passed(
        &testrom_path("branch_timing/3.Forward_Branch.nes"),
        1200,
        |_| {},
    );
}

#[test]
fn branch_timing__name_1_branch_basics() {
    console::assert_passed(
        &testrom_path("branch_timing/1.Branch_Basics.nes"),
        1200,
        |_| {},
    );
}

#[test]
fn dma4016_read() {
    let text = console::run_and_get_console(
        &testrom_path("dmc_dma/dma_4016_read.nes"),
        600,
        |_| {},
    );
    assert!(text.contains("Passed"), "dma_4016_read console=\n{text}");
}

fn assert_diagnostic_crc(name: &str, accepted: &[&str]) {
    let text = console::run_and_get_console(&testrom_path(&format!("dmc_dma/{name}.nes")), 900, |_| {});
    let lower = text.to_lowercase();
    assert!(
        accepted.iter().any(|crc| lower.contains(&crc.to_lowercase())),
        "{name}: expected one of {accepted:?}, console=\n{text}"
    );
}

#[test]
fn dma2007_read_diagnostic_crc() {
    assert_diagnostic_crc("dma_2007_read", &["159A7A8F", "5E3DF9C4"]);
}

#[test]
fn double2007_read_diagnostic_crc() {
    assert_diagnostic_crc(
        "double_2007_read",
        &["85CFD627", "F018C287", "440EF923", "E52F41A5"],
    );
}

#[test]
fn spr_dma_and_dmc_dma_512_exact() {
    blargg::assert_pass(&testrom_path("misc/sprdma_and_dmc_dma_512.nes"), 3000);
}

fn apu2005(name: &str) {
    // 2005 framework: no $6000 protocol, prints "$01" (= pass) on the console.
    let text = console::run_and_get_console(
        &testrom_path(&format!("apu2005/{name}.nes")),
        1200,
        |_| {},
    );
    assert!(text.contains("$01"), "apu2005/{name} console=
{text}");
}

#[test]
fn apu2005__name_01_len_ctr() {
    apu2005("01.len_ctr");
}

#[test]
fn apu2005__name_02_len_table() {
    apu2005("02.len_table");
}

#[test]
fn apu2005__name_03_irq_flag() {
    apu2005("03.irq_flag");
}

#[test]
fn apu2005__name_04_clock_jitter() {
    apu2005("04.clock_jitter");
}

#[test]
fn apu2005__name_05_len_timing_mode0() {
    apu2005("05.len_timing_mode0");
}

#[test]
fn apu2005__name_06_len_timing_mode1() {
    apu2005("06.len_timing_mode1");
}

#[test]
fn apu2005__name_07_irq_flag_timing() {
    apu2005("07.irq_flag_timing");
}

#[test]
fn apu2005__name_08_irq_timing() {
    apu2005("08.irq_timing");
}

#[test]
fn apu2005__name_09_reset_timing() {
    apu2005("09.reset_timing");
}

#[test]
fn apu2005__name_10_len_halt_timing() {
    apu2005("10.len_halt_timing");
}

#[test]
fn apu2005__name_11_len_reload_timing() {
    apu2005("11.len_reload_timing");
}

fn pal_console(name: &str) {
    console::assert_passed(&testrom_path(&format!("pal_apu/{name}.nes")), 1200, |emu| {
        emu.bus_mut().set_machine(Machine::Pal);
    });
}

#[test]
fn pal_apu__name_01_len_ctr() {
    pal_console("01.len_ctr");
}

#[test]
fn pal_apu__name_02_len_table() {
    pal_console("02.len_table");
}

#[test]
fn pal_apu__name_03_irq_flag() {
    pal_console("03.irq_flag");
}

#[test]
fn pal_apu__name_04_clock_jitter() {
    pal_console("04.clock_jitter");
}

#[test]
fn pal_apu__name_05_len_timing_mode0() {
    pal_console("05.len_timing_mode0");
}

#[test]
fn pal_apu__name_06_len_timing_mode1() {
    pal_console("06.len_timing_mode1");
}

#[test]
fn pal_apu__name_07_irq_flag_timing() {
    pal_console("07.irq_flag_timing");
}

#[test]
fn pal_apu__name_08_irq_timing() {
    pal_console("08.irq_timing");
}

#[test]
fn pal_apu__name_10_len_halt_timing() {
    pal_console("10.len_halt_timing");
}

#[test]
fn pal_apu__name_11_len_reload_timing() {
    pal_console("11.len_reload_timing");
}

fn ppu2005_result_code1(name: &str) {
    let text = console::run_and_get_console(&testrom_path(&format!("ppu2005/{name}.nes")), 900, |_| {});
    assert!(text.contains("$01"), "ppu2005/{name} console=\n{text}");
}

#[test]
fn result_code1__name_palette_ram() {
    ppu2005_result_code1("palette_ram");
}

#[test]
fn result_code1__name_sprite_ram() {
    ppu2005_result_code1("sprite_ram");
}

#[test]
fn result_code1__name_vbl_clear_time() {
    ppu2005_result_code1("vbl_clear_time");
}

#[test]
fn result_code1__name_vram_access() {
    ppu2005_result_code1("vram_access");
}

#[test]
fn power_up_palette() {
    ppu2005_result_code1("power_up_palette");
}

fn sprite_overflow(name: &str) {
    console::assert_passed(
        &testrom_path(&format!("sprite_overflow/{name}.nes")),
        900,
        |_| {},
    );
}

#[test]
fn sprite_overflow__name_1_basics() {
    sprite_overflow("1.Basics");
}

#[test]
fn sprite_overflow__name_2_details() {
    sprite_overflow("2.Details");
}

#[test]
fn sprite_overflow__name_3_timing() {
    sprite_overflow("3.Timing");
}

#[test]
fn sprite_overflow__name_4_obscure() {
    sprite_overflow("4.Obscure");
}

#[test]
fn sprite_overflow__name_5_emulator() {
    sprite_overflow("5.Emulator");
}
