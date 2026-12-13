#![allow(non_snake_case)]

//! AccuracyCoin (100thCoin) — 147 accuracy tests on one NROM cartridge (P3/T09).
//!
//! The ROM boots to a main menu (the splash auto-advances) with the cursor on
//! the page header; pressing A there runs the whole page and stores per-test
//! result bytes at `$0400-$04FF` (`$FF` = skipped, 0 = not run, bit0 set =
//! pass, otherwise the error code is in bits 2-7).
//!
//! Run each scored menu page independently so a hang only fails that page.
//! Require a pass for each slot, including tests with success codes.
//!
//! Pad byte note: hardware shift order is A,B,Select,Start,Up,Down,Left,Right
//! (bits 0-7), so Right = 0x80 and A = 0x01.

use yukines_core::Emulator;
use yukines_tests::testrom_path;

const ROM: &str = "AccuracyCoin.nes";

/// Result-slot indices per menu page (from AccuracyCoin.asm suite tables).
/// Page 16 (Power On State) has no result slots (DRAW tests).
fn page_slots(page: usize) -> Option<&'static [usize]> {
    match page {
        1 => Some(&[0x05, 0x03, 0x4D, 0x74, 0x75, 0x06, 0x07, 0x08, 0x7D]),
        2 => Some(&[0x6E, 0x6F, 0x70, 0x71, 0x72, 0x73]),
        3 => Some(&[0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F]),
        4 => Some(&[0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F]),
        5 => Some(&[0x20, 0x7F, 0x22, 0x23, 0x24, 0x25, 0x26]),
        6 => Some(&[0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D]),
        7 => Some(&[0x2E, 0x2F, 0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37]),
        8 => Some(&[0x38, 0x39, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E]),
        9 => Some(&[0x3F, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45]),
        10 => Some(&[0x46, 0x47, 0x48, 0x49, 0x4A, 0x4B]),
        11 => Some(&[0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]),
        12 => Some(&[0x61, 0x62, 0x63]),
        13 => Some(&[0x6C, 0x88, 0x4C, 0x4F, 0x5D, 0x5E, 0x6B, 0x77, 0x79, 0x78]),
        14 => Some(&[0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x5C, 0x5F, 0x7A]),
        15 => Some(&[0x60, 0x6D, 0x8B, 0x7C, 0x90, 0x96, 0x97, 0x98]),
        16 => None, // Power On State (DRAW, no results)
        17 => Some(&[0x85, 0x04, 0x4E, 0x76, 0x7E]),
        18 => Some(&[0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56]),
        19 => Some(&[0x59, 0x57, 0x8D, 0x89, 0x94, 0x58, 0x5A, 0x7B]),
        20 => Some(&[0x82, 0x5B, 0x80, 0x86, 0x8A, 0x8C, 0x8E]),
        21 => Some(&[0x81, 0x83, 0x87, 0x91, 0x92]),
        22 => Some(&[0x84, 0x8F, 0x93, 0x95]),
        _ => panic!("unknown AccuracyCoin page {page}"),
    }
}

/// Test names by result-slot index (extracted from AccuracyCoin.asm).
fn name_of(slot: usize) -> &'static str {
    match slot {
        0x00 => "Unimplemented",
        0x01 => "CPUInstr",
        0x03 => "RAM Mirroring",
        0x04 => "PPU Register Mirroring",
        0x05 => "ROM is not writable",
        0x06 => "Dummy read cycles",
        0x07 => "Dummy write cycles",
        0x08 => "Open Bus",
        0x09 => "$03   SLO indirect,X",
        0x0A => "$07   SLO zeropage",
        0x0B => "$0F   SLO absolute",
        0x0C => "$13   SLO indirect,Y",
        0x0D => "$17   SLO zeropage,X",
        0x0E => "$1B   SLO absolute,Y",
        0x0F => "$1F   SLO absolute,X",
        0x10 => "$0B   ANC Immediate",
        0x11 => "$2B   ANC Immediate",
        0x12 => "$4B   ASR Immediate",
        0x13 => "$6B   ARR Immediate",
        0x14 => "$8B   ANE Immediate",
        0x15 => "$AB   LXA Immediate",
        0x16 => "$CB   AXS Immediate",
        0x17 => "$EB   SBC Immediate",
        0x19 => "$23   RLA indirect,X",
        0x1A => "$27   RLA zeropage",
        0x1B => "$2F   RLA absolute",
        0x1C => "$33   RLA indirect,Y",
        0x1D => "$37   RLA zeropage,X",
        0x1E => "$3B   RLA absolute,Y",
        0x1F => "$3F   RLA absolute,X",
        0x20 => "$43   SRE indirect,X",
        0x22 => "$4F   SRE absolute",
        0x23 => "$53   SRE indirect,Y",
        0x24 => "$57   SRE zeropage,X",
        0x25 => "$5B   SRE absolute,Y",
        0x26 => "$5F   SRE absolute,X",
        0x27 => "$63   RRA indirect,X",
        0x28 => "$67   RRA zeropage",
        0x29 => "$6F   RRA absolute",
        0x2A => "$73   RRA indirect,Y",
        0x2B => "$77   RRA zeropage,X",
        0x2C => "$7B   RRA absolute,Y",
        0x2D => "$7F   RRA absolute,X",
        0x2E => "$83   SAX indirect,X",
        0x2F => "$87   SAX zeropage",
        0x30 => "$8F   SAX absolute",
        0x31 => "$97   SAX zeropage,Y",
        0x32 => "$A3   LAX indirect,X",
        0x33 => "$A7   LAX zeropage",
        0x34 => "$AF   LAX absolute",
        0x35 => "$B3   LAX indirect,Y",
        0x36 => "$B7   LAX zeropage,Y",
        0x37 => "$BF   LAX absolute,Y",
        0x38 => "$C3   DCP indirect,X",
        0x39 => "$C7   DCP zeropage",
        0x3A => "$CF   DCP absolute",
        0x3B => "$D3   DCP indirect,Y",
        0x3C => "$D7   DCP zeropage,X",
        0x3D => "$DB   DCP absolute,Y",
        0x3E => "$DF   DCP absolute,X",
        0x3F => "$E3   ISC indirect,X",
        0x40 => "$E7   ISC zeropage",
        0x41 => "$EF   ISC absolute",
        0x42 => "$F3   ISC indirect,Y",
        0x43 => "$F7   ISC zeropage,X",
        0x44 => "$FB   ISC absolute,Y",
        0x45 => "$FF   ISC absolute,X",
        0x46 => "$93   SHA indirect,Y",
        0x47 => "$9F   SHA absolute,Y",
        0x48 => "$9B   SHS absolute,Y",
        0x49 => "$9C   SHY absolute,X",
        0x4A => "$9E   SHX absolute,Y",
        0x4B => "$BB   LAE absolute,Y",
        0x4C => "DMA + $2007 Read",
        0x4D => "PC Wraparound",
        0x4E => "PPU Register Open Bus",
        0x4F => "DMA + $2007 Write",
        0x50 => "VBlank beginning",
        0x51 => "VBlank end",
        0x52 => "NMI Control",
        0x53 => "NMI Timing",
        0x54 => "NMI Suppression",
        0x55 => "NMI at VBlank end",
        0x56 => "NMI disabled at VBlank",
        0x57 => "Sprite 0 Hit behavior",
        0x58 => "Arbitrary Sprite zero",
        0x59 => "Sprite overflow behavior",
        0x5A => "Misaligned OAM behavior",
        0x5B => "Address $2004 behavior",
        0x5C => "APU Register Activation",
        0x5D => "DMA + $4015 Read",
        0x5E => "DMA + $4016 Read",
        0x5F => "Controller Strobing",
        0x60 => "Instruction Timing",
        0x61 => "Interrupt flag latency",
        0x62 => "NMI Overlap BRK",
        0x63 => "NMI Overlap IRQ",
        0x64 => "RMW2007",
        0x65 => "Length Counter",
        0x66 => "Length Table",
        0x67 => "Frame Counter IRQ",
        0x68 => "Frame Counter 4-step",
        0x69 => "Frame Counter 5-step",
        0x6A => "Delta Modulation Channel",
        0x6B => "DMC DMA Bus Conflicts",
        0x6C => "DMA + Open Bus",
        0x6D => "Implied Dummy Reads",
        0x6E => "Absolute Indexed",
        0x6F => "Zero Page Indexed",
        0x70 => "Indirect",
        0x71 => "Indirect, X",
        0x72 => "Indirect, Y",
        0x73 => "Relative",
        0x74 => "The Decimal Flag",
        0x75 => "The B Flag",
        0x76 => "PPU Read Buffer",
        0x77 => "DMC DMA + OAM DMA",
        0x78 => "Implicit DMA Abort",
        0x79 => "Explicit DMA Abort",
        0x7A => "Controller Clocking",
        0x7B => "OAM Corruption",
        0x7C => "JSR Edge Cases",
        0x7D => "All NOP instructions",
        0x7E => "Palette RAM Quirks",
        0x7F => "$47   SRE zeropage",
        0x80 => "INC $4014",
        0x81 => "Attributes As Tiles",
        0x82 => "t Register Quirks",
        0x83 => "Stale BG Shift Registers",
        0x84 => "Sprites On Scanline 0",
        0x85 => "CHR ROM is not writable",
        0x86 => "Rendering Flag Behavior",
        0x87 => "BG Serial In",
        0x88 => "DMA + $2002 Read",
        0x89 => "Suddenly Resize Sprite",
        0x8A => "$2007 read w/ rendering",
        0x8B => "Branch Dummy Reads",
        0x8C => "$2004 Stress Test",
        0x8D => "$2002 flag timing",
        0x8E => "$2007 Stress Test",
        0x8F => "Stale Sprite Shift Regs",
        0x90 => "Internal Data Bus",
        0x91 => "ALE + Read",
        0x92 => "Hybrid Addresses",
        0x93 => "Frozen OAM2 Increment",
        0x94 => "Misaligned OAM DMA",
        0x95 => "Misaligned OAM2 Address",
        0x96 => "DMA Landing on Write",
        0x97 => "DMC Reload Timing",
        0x98 => "DMC Playback Rate",
        _ => panic!("unknown AccuracyCoin result slot {slot:#04x}"),
    }
}

fn state_of(r: u8) -> String {
    if r == 0xFF {
        "SKIP".to_string()
    } else if r == 0 {
        "UNRUN".to_string()
    } else if (r & 1) == 1 {
        "PASS".to_string()
    } else {
        format!("FAIL#{}", r >> 2)
    }
}

fn boot_to_menu() -> Emulator {
    let mut emu = Emulator::new();
    emu.load_rom(&testrom_path(ROM).to_string_lossy()).unwrap();
    for _ in 0..120 {
        emu.step_frame();
    }
    emu
}

fn press(emu: &mut Emulator, button: u8) {
    emu.set_buttons1(button);
    for _ in 0..2 {
        emu.step_frame();
    }
    emu.set_buttons1(0);
    for _ in 0..6 {
        emu.step_frame();
    }
}

/// Run the whole page from the header and return the $0400-$04FF results.
fn run_page(page: usize) -> ([u8; 0x100], String) {
    let mut emu = boot_to_menu();
    for _ in 1..page {
        press(&mut emu, 0x80); // Right to the target page
    }
    for _ in 0..30 {
        emu.step_frame();
    }
    press(&mut emu, 0x01); // A: run this page

    // wait for the page run to start (AutomateTestSuite, zp$34) ...
    let mut f = 0;
    while emu.bus().peek(0x34) == 0 && f < 600 {
        emu.step_frame();
        f += 1;
    }
    // ... then to finish (cleared again), allowing for inter-test gaps
    let mut quiet = 0;
    while f < 3600 {
        emu.step_frame();
        f += 1;
        quiet = if emu.bus().peek(0x34) == 0 {
            quiet + 1
        } else {
            0
        };
        if quiet >= 90 && emu.bus().peek(0x34) == 0 && f > 300 {
            break;
        }
    }

    let debug = format!(
        "cursor=$16:{:02X} pc={:04X} frames={} runningAll=$35:{:02X}",
        emu.bus().peek(0x16),
        emu.cpu().pc,
        f,
        emu.bus().peek(0x35)
    );
    let mut results = [0u8; 0x100];
    for (a, slot) in results.iter_mut().enumerate() {
        *slot = emu.bus().peek(0x400 + a as u16);
    }
    (results, debug)
}

fn run_page_and_check(page: usize) {
    let (results, debug) = run_page(page);
    let slots = page_slots(page).expect("page has result slots");

    let mut failures = Vec::new();
    for &slot in slots {
        let state = state_of(results[slot]);
        if state != "PASS" {
            failures.push(format!("{} (${:04X} {state})", name_of(slot), 0x400 + slot));
        }
    }
    assert!(
        failures.is_empty(),
        "AccuracyCoin page {page}: {} ({debug})",
        failures.join("; ")
    );
}

#[test]
fn accuracy_coin_boots_to_menu() {
    let emu = boot_to_menu();
    // the menu draws text into nametable $2000; a broken boot leaves it blank
    let mut non_blank = 0;
    for a in 0x2000..0x23C0u16 {
        if emu.bus().peek_nametable(a) != 0 {
            non_blank += 1;
        }
    }
    assert!(
        non_blank > 64,
        "menu nametable looks blank ({non_blank} non-blank tiles) - boot is broken"
    );
}

#[test]
fn accuracy_coin_run_all() {
    // Check the ROM's own total independently of the per-page assertions.
    let slots = (1..=22).filter_map(page_slots).flatten();
    assert_eq!(slots.clone().count(), 147);
    assert_eq!(slots.collect::<std::collections::BTreeSet<_>>().len(), 147);

    let mut emu = boot_to_menu();
    press(&mut emu, 0x08); // Start
    for _ in 0..12_000 {
        emu.step_frame();
        // RunningAllTests clears before the ROM rebuilds both tallies.
        if emu.bus().peek(0x35) == 0 && emu.bus().peek(0x37) == 147 {
            // The total is incremented a few instructions before the pass count.
            emu.step_frame();
            assert_eq!(emu.bus().peek(0x37), 147, "ROM test tally");
            assert_eq!(emu.bus().peek(0x38), 147, "ROM pass tally");
            assert_eq!(emu.bus().peek(0x3F), 0, "ROM skip tally");
            return;
        }
    }
    panic!(
        "AccuracyCoin timed out: running={} total={} passed={}",
        emu.bus().peek(0x35),
        emu.bus().peek(0x37),
        emu.bus().peek(0x38)
    );
}

#[test]
fn accuracy_coin_page__page_1() {
    run_page_and_check(1);
}

#[test]
fn accuracy_coin_page__page_2() {
    run_page_and_check(2);
}

#[test]
fn accuracy_coin_page__page_3() {
    run_page_and_check(3);
}

#[test]
fn accuracy_coin_page__page_4() {
    run_page_and_check(4);
}

#[test]
fn accuracy_coin_page__page_5() {
    run_page_and_check(5);
}

#[test]
fn accuracy_coin_page__page_6() {
    run_page_and_check(6);
}

#[test]
fn accuracy_coin_page__page_7() {
    run_page_and_check(7);
}

#[test]
fn accuracy_coin_page__page_8() {
    run_page_and_check(8);
}

#[test]
fn accuracy_coin_page__page_9() {
    run_page_and_check(9);
}

#[test]
fn accuracy_coin_page__page_10() {
    run_page_and_check(10);
}

#[test]
fn accuracy_coin_page__page_11() {
    run_page_and_check(11);
}

#[test]
fn accuracy_coin_page__page_12() {
    run_page_and_check(12);
}

#[test]
fn accuracy_coin_page__page_13() {
    run_page_and_check(13);
}

#[test]
fn accuracy_coin_page__page_14() {
    run_page_and_check(14);
}

#[test]
fn accuracy_coin_page__page_15() {
    run_page_and_check(15);
}

#[test]
fn accuracy_coin_page__page_17() {
    run_page_and_check(17);
}

#[test]
fn accuracy_coin_page__page_18() {
    run_page_and_check(18);
}

#[test]
fn accuracy_coin_page__page_19() {
    run_page_and_check(19);
}

#[test]
fn accuracy_coin_page__page_20() {
    run_page_and_check(20);
}

#[test]
fn accuracy_coin_page__page_21() {
    run_page_and_check(21);
}

#[test]
fn accuracy_coin_page__page_22() {
    run_page_and_check(22);
}
