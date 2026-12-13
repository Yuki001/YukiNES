//! Flash state size, legacy imports, and rollback across independent snapshots.

use yukines_core::mappers::registry;
use yukines_core::rom::{CartData, Cartridge};
use yukines_core::{StateReader, StateWriter};

fn cart(id: u16, chr_ram: bool) -> Cartridge {
    let mut data = CartData {
        mapper_number: id,
        submapper: if id == 446 { 2 } else { 0 },
        nes2: true,
        battery: true,
        prg: vec![0xff; 512 * 1024],
        chr: vec![0; 32 * 1024],
        chr_is_ram: chr_ram,
        rom_crc32: 0x12567890,
        ..Default::default()
    };
    let mapper = registry::create_mapper(&mut data).unwrap();
    let mut c = Cartridge::new(data, mapper);
    c.power_on();
    c
}

fn snapshot(c: &Cartridge) -> Vec<u8> {
    let mut w = StateWriter::new();
    c.save_state(&mut w);
    w.into_bytes()
}

fn restore(c: &mut Cartridge, data: &[u8]) {
    let mut r = StateReader::new(data);
    c.load_state(&mut r, 13).unwrap();
    assert!(r.is_empty());
}

fn write(c: &mut Cartridge, sequence: &[(u16, u8)]) {
    for &(addr, value) in sequence {
        c.cpu_write(addr, value, &Default::default());
    }
}

fn program_446(c: &mut Cartridge, addr: u16, value: u8) {
    write(
        c,
        &[
            (0x8aaa, 0xaa),
            (0x8555, 0x55),
            (0x8aaa, 0xa0),
            (addr, value),
        ],
    );
}

#[test]
fn smd172b_flash_chr_and_erase_restore_independent_pages() {
    let ctx = Default::default();
    for ram in [false, true] {
        let mut c = cart(446, ram);
        let clean = snapshot(&c);
        assert!(clean.len() < 64 * 1024);
        program_446(&mut c, 0x8010, 0x24);
        program_446(&mut c, 0x8011, 0x38);
        c.ppu_write(0x1200, 0x52, &Default::default());
        let first = snapshot(&c);
        assert_eq!(first.len() - clean.len(), if ram { 4100 } else { 8200 });
        program_446(&mut c, 0x9012, 0x47);
        let second = snapshot(&c);
        assert_eq!(second.len() - first.len(), 4100);
        assert_eq!(c.data.prg[16], 0xff);
        write(
            &mut c,
            &[
                (0x8aaa, 0xaa),
                (0x8555, 0x55),
                (0x8aaa, 0x80),
                (0x8aaa, 0xaa),
                (0x8555, 0x55),
                (0x8010, 0x30),
            ],
        );
        // Sector erase returns a toggling busy status for 128 Ki cycles.
        for _ in 0..0x20000 {
            c.mapper.cpu_tick(&mut c.data, &ctx);
        }
        assert_eq!(c.cpu_read(0x8010, &ctx), 0xff);
        let erased = snapshot(&c);
        restore(&mut c, &second);
        assert_eq!(c.cpu_read(0x9012, &ctx), 0x47);
        restore(&mut c, &first);
        assert_eq!(c.cpu_read(0x8010, &ctx), 0x24);
        assert_eq!(c.cpu_read(0x8011, &ctx), 0x38);
        assert_eq!(c.cpu_read(0x9012, &ctx), 0xff);
        assert_eq!(c.ppu_read(0x1200, &Default::default()), 0x52);
        restore(&mut c, &clean);
        assert_eq!(c.ppu_read(0x1200, &Default::default()), 0);
        assert_eq!(snapshot(&c), clean);
        let mut fresh = cart(446, ram);
        restore(&mut fresh, &erased);
        assert_eq!(fresh.cpu_read(0x8010, &ctx), 0xff);
        restore(&mut fresh, &first);
        assert_eq!(snapshot(&fresh), first);
    }
}

#[test]
fn smd172b_rejects_invalid_page_records_and_wrong_rom() {
    let mut c = cart(446, false);
    program_446(&mut c, 0x8020, 5);
    program_446(&mut c, 0x9020, 6);
    let bytes = snapshot(&c);
    let at = bytes.windows(4).position(|v| v == b"FPD\xff").unwrap();
    for (offset, val) in [(4, 0u32), (8, 129), (12, 128), (12 + 4100, 0)] {
        let mut bad = bytes.clone();
        bad[at + offset..at + offset + 4].copy_from_slice(&val.to_le_bytes());
        assert!(c.load_state(&mut StateReader::new(&bad), 13).is_err());
    }
    assert!(c
        .load_state(&mut StateReader::new(&bytes[..at + 100]), 13)
        .is_err());
    assert_eq!(snapshot(&c), bytes);
}

#[test]
fn flat_legacy_images_import_as_deltas_and_rollback_to_clean_rom() {
    for id in [30, 111, 406, 446, 451, 595] {
        let mut c = cart(id, true);
        let clean = snapshot(&c);
        assert!(clean.len() < 96 * 1024, "mapper {id}");
        let mut legacy = clean.clone();
        let mut image = c.data.prg.clone();
        image[0x20] = 0x5a;
        let start = c.data.wram.len() + c.data.chr.len();
        match id {
            30 => {
                legacy[start + 5] = 0;
                legacy.truncate(start + 7);
                legacy.resize(start + 7 + image.len() / 4096 * 4, 0);
                legacy[start + 7] = 1;
                legacy.extend_from_slice(&image);
            }
            111 => {
                let mode = legacy.len() - 15;
                legacy[mode] &= 0x7f;
                legacy.truncate(legacy.len() - 12);
                image[15 * 32768 + 0x20] = 0x5a;
                legacy.extend_from_slice(&image);
            }
            595 => {
                legacy.truncate(legacy.len() - 16);
                legacy.extend_from_slice(b"PRGF");
                legacy.extend_from_slice(&image);
            }
            _ => {
                let at = legacy.windows(4).position(|v| v == b"FPD\xff").unwrap();
                let mut old = StateWriter::new();
                old.write_sized_bytes(&image);
                if id == 446 {
                    let mut chr = c.data.chr.clone();
                    chr[0x123] = 0x78;
                    old.write_sized_bytes(&chr);
                }
                legacy.splice(at..at + if id == 446 { 24 } else { 12 }, old.into_bytes());
            }
        }
        restore(&mut c, &legacy);
        assert_eq!(c.cpu_read(0x8020, &Default::default()), 0x5a, "mapper {id}");
        if id == 446 {
            assert_eq!(c.ppu_read(0x123, &Default::default()), 0x78);
        }
        let compact = snapshot(&c);
        assert!(compact.len() <= clean.len() + 8200);
        let mut fresh = cart(id, true);
        restore(&mut fresh, &compact);
        assert_eq!(fresh.cpu_read(0x8020, &Default::default()), 0x5a);
        assert_eq!(snapshot(&fresh), compact);
        restore(&mut fresh, &clean);
        assert_eq!(fresh.cpu_read(0x8020, &Default::default()), 0xff);
        assert_eq!(snapshot(&fresh), clean);
    }
}

#[test]
fn unrom_and_cheapocabra_program_only_one_sector() {
    for id in [30, 111] {
        let mut c = cart(id, true);
        let clean = snapshot(&c);
        if id == 30 {
            write(
                &mut c,
                &[
                    (0xc000, 1),
                    (0x9555, 0xaa),
                    (0xc000, 0),
                    (0xaaaa, 0x55),
                    (0xc000, 1),
                    (0x9555, 0xa0),
                    (0xc000, 0),
                    (0x8020, 0x5a),
                ],
            );
        } else {
            write(
                &mut c,
                &[
                    (0xd555, 0xaa),
                    (0xaaaa, 0x55),
                    (0xd555, 0xa0),
                    (0x8020, 0x5a),
                ],
            );
        }
        let changed = snapshot(&c);
        assert_eq!(changed.len() - clean.len(), 4100);
        restore(&mut c, &clean);
        assert_eq!(c.cpu_read(0x8020, &Default::default()), 0xff);
        restore(&mut c, &changed);
        assert_eq!(c.cpu_read(0x8020, &Default::default()), 0x5a);
    }
}

fn unrom_unlock(c: &mut Cartridge) {
    // Upper bank bits are don't-care during the two unlock cycles.
    write(
        c,
        &[
            (0xc000, 7),
            (0x9555, 0xaa),
            (0xc000, 6),
            (0xaaaa, 0x55),
            (0xc000, 3),
        ],
    );
}

#[test]
fn unrom512_flash_keeps_changes_across_power_and_battery_reload() {
    let mut c = cart(30, true);
    unrom_unlock(&mut c);
    let pending = snapshot(&c);
    write(&mut c, &[(0x9555, 0x90)]);
    assert_eq!(c.peek_cpu(0x8000, &Default::default()), 0xbf);
    assert_eq!(c.cpu_read(0x8001, &Default::default()), 0xb7);
    assert_eq!(c.cpu_read(0xc000, &Default::default()), 0xff);
    c.power_on();
    assert_eq!(c.cpu_read(0x8000, &Default::default()), 0xff);
    for (addr, value) in [(0x8020, 0x5a), (0x8020, 0xf0), (0x9020, 0x35)] {
        unrom_unlock(&mut c);
        if addr == 0x8020 && value == 0x5a {
            restore(&mut c, &pending);
        }
        write(&mut c, &[(0x9555, 0xa0), (0xc000, 0), (addr, value)]);
    }
    let saved = c.battery_bytes();
    let mut fresh = cart(30, true);
    fresh.load_battery_bytes(&saved).unwrap();
    fresh.power_on();
    assert_eq!(fresh.cpu_read(0x8020, &Default::default()), 0x50);
    assert_eq!(fresh.cpu_read(0x9020, &Default::default()), 0x35);
    assert_eq!(fresh.data.prg[0x20], 0xff);
    unrom_unlock(&mut fresh);
    write(&mut fresh, &[(0x9555, 0x80)]);
    unrom_unlock(&mut fresh);
    let erase = snapshot(&fresh);
    restore(&mut fresh, &erase);
    assert_eq!(snapshot(&fresh), erase);
    write(&mut fresh, &[(0xc000, 0), (0x8123, 0x30)]);
    assert_eq!(fresh.cpu_read(0x8020, &Default::default()), 0xff);
    assert_eq!(fresh.cpu_read(0x9020, &Default::default()), 0x35);
    restore(&mut fresh, &erase);
    write(&mut fresh, &[(0x9554, 0x10), (0xc000, 0)]);
    assert_eq!(fresh.cpu_read(0x9020, &Default::default()), 0x35);
    restore(&mut fresh, &erase);
    write(&mut fresh, &[(0x9555, 0x10), (0xc000, 0)]);
    assert_eq!(fresh.cpu_read(0x9020, &Default::default()), 0xff);
    let mut wrong = cart(30, true);
    let mut bad = erase.clone();
    let tag = bad.windows(4).position(|v| v == b"FPD\xff").unwrap();
    bad[tag + 4] ^= 1;
    assert!(wrong.load_state(&mut StateReader::new(&bad), 13).is_err());
}

#[test]
fn unrom512_imports_sparse_sector_counts_at_the_saved_bank() {
    let mut c = cart(30, true);
    let start = c.data.wram.len() + c.data.chr.len();
    let mut legacy = snapshot(&c);
    legacy.truncate(start + 7);
    legacy[start + 5] = 0x80;
    legacy[start + 6] = 3;
    legacy.resize(start + 7 + c.data.prg.len() / 4096 * 4, 0);
    legacy[start + 7 + 4 * 14] = 2;
    legacy.extend([0x75; 4096]);
    restore(&mut c, &legacy);
    assert_eq!(c.cpu_read(0xa030, &Default::default()), 0x75);
    assert_eq!(c.cpu_read(0x9030, &Default::default()), 0xff);
    let mut fresh = cart(30, true);
    restore(&mut fresh, &snapshot(&c));
    assert_eq!(fresh.cpu_read(0xa030, &Default::default()), 0x75);
}
