#![allow(non_snake_case)]

//! 2005 sprite-hit ROMs, which report through the on-screen text console (P3/T09).

use yukines_tests::{console, testrom_path};

fn sprite_hit(name: &str) {
    console::assert_passed(&testrom_path(&format!("sprite_hit/{name}.nes")), 900, |_| {});
}

#[test]
fn test_passes__name_01_basics() {
    sprite_hit("01.basics");
}

#[test]
fn test_passes__name_02_alignment() {
    sprite_hit("02.alignment");
}

#[test]
fn test_passes__name_03_corners() {
    sprite_hit("03.corners");
}

#[test]
fn test_passes__name_04_flip() {
    sprite_hit("04.flip");
}

#[test]
fn test_passes__name_05_left_clip() {
    sprite_hit("05.left_clip");
}

#[test]
fn test_passes__name_06_right_edge() {
    sprite_hit("06.right_edge");
}

#[test]
fn test_passes__name_07_screen_bottom() {
    sprite_hit("07.screen_bottom");
}

#[test]
fn test_passes__name_08_double_height() {
    sprite_hit("08.double_height");
}

#[test]
fn test_passes__name_09_timing_basics() {
    sprite_hit("09.timing_basics");
}

#[test]
fn test_passes__name_10_timing_order() {
    sprite_hit("10.timing_order");
}

#[test]
fn test_passes__name_11_edge_timing() {
    sprite_hit("11.edge_timing");
}
