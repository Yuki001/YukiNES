//! LZ93D50 address pins, SRAM enable and serial memory on the CPU bus.

use yukines_core::{savestate::CURRENT_STATE_VERSION, Emulator, StateReader, StateWriter};
use yukines_tests::synthetic_rom::{build, Spec};

fn board(mapper: u16, submapper: u8, nvram: u8) -> Emulator {
    let mut e = Emulator::new();
    e.config.auto_save_battery = false;
    e.config.load_battery_from_disk = false;
    e.config.auto_patch = false;
    let image = build(Spec {
        mapper,
        submapper,
        battery: nvram != 0,
        prg_ram_byte10: nvram,
        prg_banks16k: 32,
        chr_banks8k: if matches!(mapper, 153 | 157) || matches!(submapper, 2 | 3) {
            0
        } else {
            8
        },
        ..Spec::default()
    });
    e.load_rom_from_bytes(&image, "bandai.nes").unwrap();
    e
}

fn write(e: &mut Emulator, addr: u16, value: u8) {
    e.bus_mut().cpu_write(addr, value, 0);
}

fn read(e: &mut Emulator, addr: u16, db: u8) -> u8 {
    e.bus_mut().dma_drive_bus(db);
    let peek = e.bus().peek(addr);
    assert_eq!(e.bus().open_bus, db);
    let value = e.bus_mut().cpu_read(addr, 0);
    assert_eq!(peek, value, "${addr:04x}");
    value
}

fn ppu(e: &mut Emulator, addr: u16) {
    e.cart_mut().ppu_clock(addr, &Default::default());
}

#[test]
fn fcg_and_lz_without_eeprom_leave_the_bus_floating() {
    for sub in [4, 5] {
        let mut e = board(16, sub, 0);
        for value in [0x40, 0x60, 0x20, 0] {
            write(&mut e, 0x600d, value);
            write(&mut e, 0x800d, value);
        }
        assert!(e.cart().mapper.get_battery_blocks().is_empty());
        for db in [0, 0x10, 0x7f, 0xe7] {
            for addr in [0x6000, 0x7f07, 0x7fff] {
                assert_eq!(read(&mut e, addr, db), db);
            }
        }
    }
}

#[test]
fn jump_sram_enable_is_live_and_independent_of_battery_data() {
    for (mapper, sub) in [(153, 0), (16, 3)] {
        let mut e = board(mapper, sub, 0x70);
        let cells = [(0x6000, 0x76), (0x6123, 0x34), (0x7fff, 0x8e)];
        for (a, _) in cells {
            write(&mut e, a, 0x19);
            assert_eq!(read(&mut e, a, 0x42), 0x42);
        }
        write(&mut e, 0x800d, 0x20);
        for (a, v) in cells {
            assert_ne!(read(&mut e, a, 0), 0x19);
            write(&mut e, a, v);
        }
        e.soft_reset();
        let enabled = e.save_state().unwrap();
        write(&mut e, 0xfffd, 0xdf);
        let disabled = e.save_state().unwrap();
        let mut fresh = board(mapper, sub, 0x70);
        fresh
            .cart_mut()
            .load_battery_bytes(&e.cart().battery_bytes())
            .unwrap();
        for target in [&mut e, &mut fresh] {
            for (a, _) in cells {
                write(target, a, 0xa1);
                assert_eq!(read(target, a, 0x20), 0x20);
            }
            write(target, 0x900d, 0xff);
            for (a, v) in cells {
                assert_eq!(read(target, a, 0), v);
            }
            target.reset();
            assert_eq!(read(target, 0x6000, 0x52), 0x52);
            target.load_state(&enabled).unwrap();
            assert_eq!(read(target, 0x6000, 0x52), 0x76);
            target.load_state(&disabled).unwrap();
            assert_eq!(read(target, 0x6000, 0x52), 0x52);
        }
    }
}

#[test]
fn jump_outer_prg_bank_tracks_pa10_and_pa11_on_both_windows() {
    let mut e = board(153, 0, 0x70);
    write(&mut e, 0x8008, 5);
    for selected in 0..4 {
        for slot in 0..8 {
            write(&mut e, 0x8000 | slot, u8::from(slot == selected));
        }
        for addr in [0, 0x0400, 0x0800, 0x0c00, 0x1000, 0x2400, 0x3800, 0x3c00] {
            ppu(&mut e, addr);
            let base = if ((addr >> 10) & 3) == selected {
                32
            } else {
                0
            };
            assert_eq!(read(&mut e, 0x8000, 0), base + 10);
            assert_eq!(read(&mut e, 0xc000, 0), base + 30);
        }
    }
    let state = e.save_state().unwrap();
    ppu(&mut e, 0);
    assert_eq!(read(&mut e, 0x8000, 0), 10);
    e.load_state(&state).unwrap();
    assert_eq!(read(&mut e, 0x8000, 0), 42);
}

// Select SCL either from $800D or from the D3 output of an external
// cartridge's CHR register. Both devices use the same SDA input.
#[derive(Clone, Copy)]
enum Port {
    Internal,
    External,
}

impl Port {
    fn pins(self, e: &mut Emulator, v: u8) {
        match self {
            Self::Internal => write(e, 0x800d, v),
            Self::External => {
                if v & 0x20 == 0 {
                    ppu(e, 0);
                }
                write(e, 0x800d, v & 0x40);
                if v & 0x20 != 0 {
                    ppu(e, 0x0400);
                }
            }
        }
    }

    fn start(self, e: &mut Emulator) {
        for v in [0x40, 0x60, 0x20] {
            self.pins(e, v);
        }
    }

    fn stop(self, e: &mut Emulator) {
        for v in [0, 0x20, 0x60, 0x40] {
            self.pins(e, v);
        }
    }

    fn bit(self, e: &mut Emulator, value: bool) {
        let v = u8::from(value) << 6;
        self.pins(e, v);
        self.pins(e, v | 0x20);
    }

    fn send(self, e: &mut Emulator, v: u8) -> bool {
        for bit in (0..8).rev() {
            self.bit(e, v & (1 << bit) != 0);
        }
        self.bit(e, true);
        read(e, 0x7f00, 0x10) & 0x10 == 0
    }

    fn receive(self, e: &mut Emulator, expected: u8, float_mask: u8) {
        for bit in (0..8).rev() {
            self.bit(e, true);
            let pin = ((expected >> bit) & 1) << 4;
            for db in [0, 0x7f, 0x84, 0xff] {
                assert_eq!(read(e, 0x7f00, db), (db & float_mask) | pin, "D{bit}");
            }
        }
    }
}

#[test]
fn x24c02_rejects_wrong_device_and_clocks_one_data_bit_at_a_time() {
    let port = Port::Internal;
    for (mapper, sub, nvram, mask) in [(16, 5, 0x20, 0xef), (157, 0, 0, 0xe7), (157, 0, 0x10, 0xe7)]
    {
        let mut e = board(mapper, sub, nvram);
        for cmd in [0x01, 0xa2, 0xb1] {
            port.start(&mut e);
            assert!(!port.send(&mut e, cmd));
            port.stop(&mut e);
        }
        port.start(&mut e);
        for v in [0xa0, 0x23, 0xd2] {
            assert!(port.send(&mut e, v));
        }
        port.stop(&mut e);
        e.reset();
        port.start(&mut e);
        assert!(port.send(&mut e, 0xa0));
        assert!(port.send(&mut e, 0x23));
        port.start(&mut e);
        assert!(port.send(&mut e, 0xa1));
        let state = e.save_state().unwrap();
        port.receive(&mut e, 0xd2, mask);
        port.bit(&mut e, true);
        assert_eq!(read(&mut e, 0x6000, 0), 0x10);
        e.load_state(&state).unwrap();
        port.receive(&mut e, 0xd2, mask);
    }
}

#[test]
fn x24c02_page_write_wraps_at_sixteen_but_sequential_read_advances() {
    let port = Port::Internal;
    for (mapper, sub, nvram, mask) in [(16, 5, 0x20, 0xef), (157, 0, 0, 0xe7)] {
        let mut e = board(mapper, sub, nvram);
        port.start(&mut e);
        for v in [0xa0, 0x3f, 0x27, 0x8e] {
            assert!(port.send(&mut e, v));
        }
        port.stop(&mut e);
        let offset = if mapper == 157 { 256 } else { 0 };
        let block = &e.cart().mapper.get_battery_blocks()[0][offset..];
        assert_eq!(block[0x30], 0x8e);
        assert_eq!(block[0x3f], 0x27);
        assert_eq!(block[0x40], 0);
        port.start(&mut e);
        assert!(port.send(&mut e, 0xa0));
        assert!(port.send(&mut e, 0x3f));
        port.start(&mut e);
        assert!(port.send(&mut e, 0xa1));
        port.receive(&mut e, 0x27, mask);
        port.bit(&mut e, false);
        port.receive(&mut e, 0, mask);
    }
}

#[test]
fn x24c01_wraps_writes_within_a_page_and_reads_across_the_last_byte() {
    let port = Port::Internal;
    let mut e = board(159, 0, 0x10);
    port.start(&mut e);
    for v in [0xfe, 0xd3, 0x26] {
        assert!(port.send(&mut e, v));
    }
    port.stop(&mut e);
    let block = &e.cart().mapper.get_battery_blocks()[0];
    assert_eq!(block.len(), 128);
    assert_eq!(block[0x7f], 0xd3);
    assert_eq!(block[0x7c], 0x26);
    port.start(&mut e);
    assert!(port.send(&mut e, 0));
    assert!(port.send(&mut e, 0xbc));
    port.stop(&mut e);
    port.start(&mut e);
    assert!(port.send(&mut e, 0xff));
    port.receive(&mut e, 0xd3, 0xef);
    let state = e.save_state().unwrap();
    for _ in 0..2 {
        port.bit(&mut e, false);
        port.receive(&mut e, 0xbc, 0xef);
        e.load_state(&state).unwrap();
    }
}

#[test]
fn datach_external_clock_uses_chr_pins_only_when_the_chip_is_populated() {
    let port = Port::External;
    for (mapper, sub, nvram) in [(157, 0, 0), (157, 0, 0x10), (16, 2, 0x10)] {
        let mut e = board(mapper, sub, nvram);
        write(&mut e, 0x8008, 5);
        write(&mut e, 0x6008, 3);
        assert_eq!(read(&mut e, 0x8000, 0), 10);
        write(&mut e, 0x8001, 8);
        port.start(&mut e);
        assert_eq!(port.send(&mut e, 0x0a), nvram != 0);
        let state = e.save_state().unwrap();
        e.reset();
        e.load_state(&state).unwrap();
        assert_eq!(port.send(&mut e, 0x69), nvram != 0);
        port.stop(&mut e);
        let blocks = e.cart().mapper.get_battery_blocks();
        assert_eq!(blocks[0][5], if nvram == 0 { 0 } else { 0x69 });
        assert!(blocks[0][256..].iter().all(|&v| v == 0));
        if nvram != 0 {
            port.start(&mut e);
            assert!(port.send(&mut e, 0x0b));
            port.receive(&mut e, 0x69, 0xe7);
        }
    }
}

#[test]
fn jump_and_datach_load_legacy_registers_without_consuming_the_next_section() {
    for (mapper, nvram) in [(153, 0x70), (157, 0x10)] {
        let mut e = board(mapper, 0, nvram);
        let mut w = StateWriter::new();
        e.cart().mapper.save_state(&mut w);
        let mut legacy = w.into_bytes();
        let end = legacy.len() - 5;
        assert_eq!(&legacy[end..end + 4], b"PA10");
        legacy.truncate(end);
        legacy[0] = if mapper == 153 { 1 } else { 0x20 };
        legacy.extend_from_slice(b"NEXT");
        let mut r = StateReader::new(&legacy);
        let c = e.cart_mut();
        c.mapper
            .load_state(&mut c.data, &mut r, CURRENT_STATE_VERSION)
            .unwrap();
        let mut next = [0u8; 4];
        r.read_into(&mut next).unwrap();
        assert_eq!(&next, b"NEXT");
        if mapper == 153 {
            assert!(e.cart().mapper.wram_enabled());
            ppu(&mut e, 0x0c00);
            assert_eq!(read(&mut e, 0x8000, 0), 32);
        }
    }
}
