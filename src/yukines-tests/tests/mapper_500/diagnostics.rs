//! Opt-in integration with NES MultiCart Builder. The input cartridges
//! contain only a small 6502 probe and uniquely labelled PRG/CHR pages.

use super::{image, Emulator};
use std::fs;
use yukines_tests::synthetic_rom::{build, Spec};

// Mapper, PRG KiB, CHR KiB, submapper and NES 2.0 RAM size byte.
// Indices are stable, one-based IDs in the menu test file names.
const INPUTS: &[(u8, usize, usize, u8, u8)] = &[
    (2, 128, 0, 0, 0),
    (2, 256, 0, 0, 0),
    (2, 512, 0, 0, 0),
    (7, 128, 0, 0, 0),
    (7, 256, 0, 0, 0),
    (34, 128, 0, 0, 0),
    (0, 16, 8, 0, 0),
    (3, 32, 32, 0, 0),
    (66, 128, 32, 0, 0),
    (11, 128, 64, 0, 0),
    (1, 128, 64, 0, 0),
    (1, 256, 0, 0, 0),
    (4, 128, 128, 0, 0),
    (118, 128, 128, 0, 0),
    (119, 128, 64, 0, 0),
    (74, 128, 128, 0, 0),
    (5, 128, 128, 0, 7),
    (5, 256, 0, 0, 9),
    (75, 128, 128, 0, 0),
    (22, 128, 128, 0, 0),
    (73, 128, 0, 0, 0),
    (21, 128, 128, 1, 0),
    (24, 128, 128, 0, 0),
    (26, 128, 128, 0, 0),
    (85, 128, 128, 1, 0),
    (85, 128, 128, 2, 0),
    (4, 256, 0, 0, 0),
    (0, 32, 8, 0, 0),
    (23, 128, 128, 3, 0),
    (25, 128, 128, 3, 0),
    (2, 32, 0, 0, 0),
    (2, 64, 0, 0, 0),
    (7, 512, 0, 0, 0),
    (34, 1024, 0, 0, 0),
    (1, 512, 0, 0, 0),
    (4, 1024, 256, 0, 0),
    (5, 1024, 1024, 0, 10),
    (23, 128, 128, 1, 0),
    (25, 128, 128, 1, 0),
    (1, 64, 32, 0, 0),
    (4, 64, 32, 0, 0),
    (5, 64, 32, 0, 7),
];

fn diagnostic(id: u8) -> Vec<u8> {
    let (mapper, prg, chr, submapper, ram) = INPUTS[usize::from(id) - 1];
    let mut bytes = build(Spec {
        mapper: u16::from(mapper),
        prg_banks16k: prg / 16,
        chr_banks8k: chr / 8,
        vertical: id & 1 != 0,
        submapper,
        prg_ram_byte10: ram,
        ..Spec::default()
    });
    if chr == 0 || matches!(mapper, 74 | 119) {
        bytes[11] = 7;
    }
    let (program, patterns) = bytes[16..].split_at_mut(prg * 1024);
    program.fill(0xEA);
    for (i, page) in program.chunks_exact_mut(8192).enumerate() {
        page[..4].copy_from_slice(&[i as u8, id, mapper, submapper]);
    }
    for (i, page) in patterns.chunks_exact_mut(1024).enumerate() {
        page[..4].copy_from_slice(&[i as u8, id, mapper, submapper]);
    }

    // Start at $E200, disable interrupts and rendering, initialize the stack.
    let mut code = vec![
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0xE8, 0x8E, 0, 0x20, 0x8E, 1, 0x20, 0x2C, 2, 0x20,
    ];
    for (i, v) in [b'Y', b'H', b'C', id, mapper, submapper]
        .into_iter()
        .enumerate()
    {
        code.extend([0xA9, v, 0x8D, i as u8, 6]);
    }
    // Record all four PRG windows and the first two bytes read through PPUDATA.
    for (i, hi) in [0x80, 0xA0, 0xC0, 0xE0].into_iter().enumerate() {
        code.extend([0xAD, 0, hi, 0x8D, 6 + i as u8, 6]);
    }
    code.extend([0xA9, 0, 0x8D, 6, 0x20, 0x8D, 6, 0x20, 0xAD, 7, 0x20]);
    for i in [10, 11] {
        code.extend([0xAD, 7, 0x20, 0x8D, i, 6]);
    }
    // Set the backdrop, then increment $060C continuously.
    code.extend([0xA9, 0x3F, 0x8D, 6, 0x20, 0xA9, 0, 0x8D, 6, 0x20]);
    code.extend([
        0xA9,
        0x11 + id % 11,
        0x8D,
        7,
        0x20,
        0x8E,
        6,
        0x20,
        0x8E,
        6,
        0x20,
    ]);
    let [lo, hi] = (0xE200 + code.len() as u16).to_le_bytes();
    code.extend([0xEE, 12, 6, 0x4C, lo, hi]);
    for page in program.chunks_mut(32768) {
        let n = page.len();
        page[n - 0x1E00..][..code.len()].copy_from_slice(&code);
        page[n - 6..].copy_from_slice(&[0, 0xE2, 0, 0xE2, 0, 0xE2]);
    }
    bytes
}

#[test]
#[ignore = "set YHC500_INPUTS to a new directory to export diagnostic cartridges"]
fn export_inputs() {
    let path = std::path::PathBuf::from(std::env::var_os("YHC500_INPUTS").expect("YHC500_INPUTS"));
    fs::create_dir(&path).unwrap();
    for id in 1..=INPUTS.len() as u8 {
        let mapper = INPUTS[usize::from(id) - 1].0;
        fs::write(
            path.join(format!("T{id:02}_{mapper:03}.nes")),
            diagnostic(id),
        )
        .unwrap();
    }
}

fn expected_tag(id: u8) -> [u8; 12] {
    let (mapper, prg, chr, sub, _) = INPUTS[usize::from(id) - 1];
    let last = (prg / 8 - 1) as u8;
    let [a, b, c, d] = match mapper {
        0 | 3 | 7 | 11 | 34 | 66 => [0, 1, 2 & last, 3 & last],
        1 => [0, 1, (last & 31) - 1, last & 31],
        5 => [last; 4],
        75 => [0, 2, 0, last],
        21..=23 | 25 => [0, 0, last - 1, last],
        _ => [0, 1, last - 1, last],
    };
    let chr_bank = match mapper {
        5 if chr > 0 => (chr - 1) as u8,
        75 => 8,
        _ => 0,
    };
    [
        b'Y',
        b'H',
        b'C',
        id,
        mapper,
        sub,
        a,
        b,
        c,
        d,
        chr_bank,
        if chr == 0 { 0 } else { id },
    ]
}

fn frames(e: &mut Emulator, keys: u8, count: usize) {
    e.set_buttons1(keys);
    for _ in 0..count {
        e.step_frame();
    }
}

#[test]
#[ignore = "set YHC500_ROMS to a path list of diagnostic multicarts named 500N-ID-ID.nes"]
fn builder_multicarts() {
    let paths = std::env::var_os("YHC500_ROMS").expect("YHC500_ROMS");
    let mut checked = 0;
    for path in std::env::split_paths(&paths) {
        let rom = std::fs::read(&path).unwrap();
        let mut e = image(&rom);
        let file = path.file_stem().unwrap().to_str().unwrap();
        let mut names = file.split('-');
        assert_eq!(e.cart().data.mapper_number, 500);
        assert_eq!(
            names.next().unwrap(),
            format!("500{}", e.cart().data.submapper)
        );
        let reset = e.cpu().pc;
        frames(&mut e, 0, 81);
        frames(&mut e, 8, 3);
        frames(&mut e, 0, 75);
        let colors = e
            .framebuffer()
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        eprintln!("{file} menu @ ${reset:04X}, {colors} colors");
        assert!(colors >= 4, "{file} blank menu");
        for (n, name) in names.enumerate() {
            let id: u8 = name.parse().unwrap();
            // Return to the live selection before moving down one row.
            if n != 0 {
                frames(&mut e, 32, 6);
                frames(&mut e, 0, 14);
            }
            let menu = e.save_state().unwrap();
            frames(&mut e, 1, 8);
            frames(&mut e, 0, 50);
            let tag: [u8; 12] = std::array::from_fn(|i| e.bus().peek(0x600 + i as u16));
            eprintln!("  {} @ ${:04X} {tag:02X?}", n + 1, e.cpu().pc);
            assert_eq!(tag, expected_tag(id), "{file} item {}", n + 1);
            assert_eq!(e.bus().peek(0xE001), id);
            assert_eq!(e.bus().peek(0x8001), id);
            let game = e.save_state().unwrap();
            let mut other = image(&rom);
            other.load_state(&game).unwrap();
            frames(&mut e, 0, 3);
            frames(&mut other, 0, 3);
            assert_eq!(e.framebuffer(), other.framebuffer());
            assert!(e.save_state().unwrap() == other.save_state().unwrap());
            other.soft_reset();
            assert_eq!(other.cpu().pc, reset, "{file} reset");
            frames(&mut other, 0, 10);
            assert_ne!(other.bus().peek(0x600), b'Y');
            e.load_state(&menu).unwrap();
            checked += 1;
        }
    }
    assert!(checked > 0);
    eprintln!("{checked} menu launches, resets and state replays passed");
}
