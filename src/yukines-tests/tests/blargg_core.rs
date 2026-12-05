#![allow(non_snake_case)]

//! Blargg CPU/PPU/APU test ROMs using the `$6000` result protocol (P3/T09).

use yukines_tests::{blargg, blargg_rom_tests, console, testrom_path};

blargg_rom_tests! {
    instr_test_passes__name_01_basics => "instr_test/01-basics.nes";
    instr_test_passes__name_02_implied => "instr_test/02-implied.nes";
    instr_test_passes__name_03_immediate => "instr_test/03-immediate.nes";
    instr_test_passes__name_04_zero_page => "instr_test/04-zero_page.nes";
    instr_test_passes__name_05_zp_xy => "instr_test/05-zp_xy.nes";
    instr_test_passes__name_06_absolute => "instr_test/06-absolute.nes";
    instr_test_passes__name_07_abs_xy => "instr_test/07-abs_xy.nes";
    instr_test_passes__name_08_ind_x => "instr_test/08-ind_x.nes";
    instr_test_passes__name_09_ind_y => "instr_test/09-ind_y.nes";
    instr_test_passes__name_10_branches => "instr_test/10-branches.nes";
    instr_test_passes__name_11_stack => "instr_test/11-stack.nes";
    instr_test_passes__name_12_jmp_jsr => "instr_test/12-jmp_jsr.nes";
    instr_test_passes__name_13_rts => "instr_test/13-rts.nes";
    instr_test_passes__name_14_rti => "instr_test/14-rti.nes";
    instr_test_passes__name_15_brk => "instr_test/15-brk.nes";
    instr_test_passes__name_16_special => "instr_test/16-special.nes";

    test_passes__name_01_vbl_basics => "ppu_vbl/01-vbl_basics.nes";
    test_passes__name_02_vbl_set_time => "ppu_vbl/02-vbl_set_time.nes";
    test_passes__name_03_vbl_clear_time => "ppu_vbl/03-vbl_clear_time.nes";
    test_passes__name_04_nmi_control => "ppu_vbl/04-nmi_control.nes";
    test_passes__name_05_nmi_timing => "ppu_vbl/05-nmi_timing.nes";
    test_passes__name_06_suppression => "ppu_vbl/06-suppression.nes";
    test_passes__name_07_nmi_on_timing => "ppu_vbl/07-nmi_on_timing.nes";
    test_passes__name_08_nmi_off_timing => "ppu_vbl/08-nmi_off_timing.nes";
    test_passes__name_09_even_odd_frames => "ppu_vbl/09-even_odd_frames.nes";
    test_passes__name_10_even_odd_timing => "ppu_vbl/10-even_odd_timing.nes";

    test_passes__name_1_len_ctr => "apu_test/1-len_ctr.nes", max_frames = 3000;
    test_passes__name_2_len_table => "apu_test/2-len_table.nes", max_frames = 3000;
    test_passes__name_3_irq_flag => "apu_test/3-irq_flag.nes", max_frames = 3000;
    test_passes__name_4_jitter => "apu_test/4-jitter.nes", max_frames = 3000;
    test_passes__name_5_len_timing => "apu_test/5-len_timing.nes", max_frames = 3000;
    test_passes__name_6_irq_flag_timing => "apu_test/6-irq_flag_timing.nes", max_frames = 3000;
    test_passes__name_7_dmc_basics => "apu_test/7-dmc_basics.nes", max_frames = 3000;
    test_passes__name_8_dmc_rates => "apu_test/8-dmc_rates.nes", max_frames = 3000;
}

#[test]
fn spr_dma_and_dmc_dma_exact() {
    blargg::assert_pass(&testrom_path("misc/sprdma_and_dmc_dma.nes"), 2000);
}

#[test]
fn test_passes__name_oam_read_nes_maxframes_1000() {
    blargg::assert_pass(&testrom_path("misc/oam_read.nes"), 1000);
}

#[test]
fn test_passes__name_oam_stress_nes_maxframes_30000() {
    blargg::assert_pass(&testrom_path("misc/oam_stress.nes"), 30000);
}

#[test]
fn console_test_passes__name_cpu_dummy_reads_nes_maxframes_2500() {
    console::assert_passed(&testrom_path("misc/cpu_dummy_reads.nes"), 2500, |_| {});
}

#[test]
fn console_test_passes__name_cpu_timing_test_nes_maxframes_2500() {
    console::assert_passed(&testrom_path("misc/cpu_timing_test.nes"), 2500, |_| {});
}
