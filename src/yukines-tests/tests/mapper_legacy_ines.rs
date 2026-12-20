//! Legacy iNES latch and TC-021A boards.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m039_study_prg_latch() {
    assert_case_passes("extended/mapper_legacy_ines.json", "m039_study_prg_latch");
}

#[test]
fn m054_novel_diamond() {
    assert_case_passes("extended/mapper_legacy_ines.json", "m054_novel_diamond");
}

#[test]
fn m135_tc021a_ports() {
    assert_case_passes("extended/mapper_legacy_ines.json", "m135_tc021a_ports");
}

#[test]
fn m135_fixed_pattern_ram() {
    assert_case_passes("extended/mapper_legacy_ines.json", "m135_fixed_pattern_ram");
}

#[test]
fn m179_henggedianzi() {
    assert_case_passes("extended/mapper_legacy_ines.json", "m179_henggedianzi");
}
