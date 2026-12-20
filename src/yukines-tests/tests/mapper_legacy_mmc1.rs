//! CM-9309 and FC-41 multicarts.

use yukines_tests::nes2_spec::assert_case_passes;

#[test]
fn m752_cm9309() {
    assert_case_passes("extended/mapper_legacy_mmc1.json", "m752_cm9309");
}

#[test]
fn m766_fc41() {
    assert_case_passes("extended/mapper_legacy_mmc1.json", "m766_fc41");
}
