//! Rewind ring buffer tests.

use yukines_core::rewind::{apply_xor_rle, encode_xor_rle, RewindBuffer};
use yukines_core::Emulator;
use yukines_tests::testrom_path;

#[test]
fn rewind_restores_earlier_state() {
    let rom = testrom_path("games/240pee.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    emu.config.rewind_interval = 1;

    emu.step_frame();
    emu.update_rewind();
    let f1 = emu.frame_count();

    for _ in 0..5 {
        emu.step_frame();
        emu.update_rewind();
    }
    assert_eq!(f1 + 5, emu.frame_count());
    assert!(emu.rewind_count() >= 5);

    // drain snapshots: each step goes back one frame
    assert!(emu.rewind_step());
    assert_eq!(f1 + 4, emu.frame_count());
    while emu.rewind_step() {}
    assert_eq!(f1, emu.frame_count());
    assert!(!emu.rewind_step()); // empty

    // deterministic replay: state restored exactly
    for _ in 0..5 {
        emu.step_frame();
    }
    let a = emu.framebuffer().to_vec();
    emu.config.rewind_interval = 1;

    // reload a clean emulator and replay the same frames for comparison
    let mut emu2 = Emulator::new();
    emu2.load_rom(&rom.to_string_lossy()).unwrap();
    for _ in 0..6 {
        emu2.step_frame();
    }
    assert_eq!(emu2.framebuffer(), a.as_slice());
}

#[test]
fn rewind_respects_capacity() {
    let rom = testrom_path("games/240pee.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    emu.config.rewind_interval = 1;
    emu.config.rewind_capacity = 4;
    for _ in 0..10 {
        emu.step_frame();
        emu.update_rewind();
    }
    assert_eq!(4, emu.rewind_count());
}

#[test]
fn xor_rle_roundtrip_edge_cases() {
    let mut delta = Vec::new();

    // Empty slices
    assert!(encode_xor_rle(&[], &[], &mut delta));
    assert!(delta.is_empty());
    let mut empty: Vec<u8> = Vec::new();
    assert!(apply_xor_rle(&mut empty, &delta));

    // Mismatched lengths fail consistently without truncating
    delta.push(0xAA);
    assert!(!encode_xor_rle(&[1, 2], &[1, 2, 3], &mut delta));
    assert!(delta.is_empty());

    // Identical slices produce a 0-byte delta
    let a = vec![0x5Au8; 1024];
    assert!(encode_xor_rle(&a, &a, &mut delta));
    assert!(delta.is_empty());
    let mut work = a.clone();
    assert!(apply_xor_rle(&mut work, &delta));
    assert_eq!(work, a);

    // Zero-run boundary lengths: 1, 2, 126, 127, 128, 129, 65663, 65664, 70000
    for zero_len in [1usize, 2, 126, 127, 128, 129, 65_663, 65_664, 70_000] {
        let total = zero_len + 1;
        let prev = vec![0x11u8; total];
        let mut curr = prev.clone();
        curr[zero_len] = 0xEE;
        assert!(encode_xor_rle(&prev, &curr, &mut delta));
        assert!(delta.len() <= 8, "zero_len={zero_len} delta={}", delta.len());
        let mut decoded = curr.clone();
        assert!(apply_xor_rle(&mut decoded, &delta));
        assert_eq!(decoded, prev);
    }

    // Alternating diff/same bytes spanning multiple 128-byte literal chunks
    let prev: Vec<u8> = (0..600).map(|i| (i * 37) as u8).collect();
    let mut curr = prev.clone();
    for i in (0..curr.len()).step_by(2) {
        curr[i] ^= 0xFF;
    }
    assert!(encode_xor_rle(&prev, &curr, &mut delta));
    let mut decoded = curr.clone();
    assert!(apply_xor_rle(&mut decoded, &delta));
    assert_eq!(decoded, prev);

    // Single diff at index 0 with trailing unchanged bytes omitted
    let prev = vec![0x42u8; 4096];
    let mut curr = prev.clone();
    curr[0] = 0x99;
    assert!(encode_xor_rle(&prev, &curr, &mut delta));
    assert_eq!(delta.len(), 2);
    let mut decoded = curr.clone();
    assert!(apply_xor_rle(&mut decoded, &delta));
    assert_eq!(decoded, prev);

    // Malformed streams fail cleanly without panicking
    let mut small = vec![0u8; 4];
    assert!(!apply_xor_rle(&mut small, &[0x7F])); // truncated u16
    assert!(!apply_xor_rle(&mut small, &[0x7F, 0x00, 0x00])); // skip 128 > 4
    assert!(!apply_xor_rle(&mut small, &[0x80])); // truncated literal
    assert!(!apply_xor_rle(&mut small, &[0x84, 1, 2, 3, 4, 5])); // literal > 4
}

#[test]
fn rewind_buffer_capacity_and_fallback_variants() {
    let mut rb = RewindBuffer::new();

    // Capacity 0 keeps nothing
    rb.push(1, vec![1, 2, 3], 0);
    assert!(rb.is_empty());

    // Capacity 1 keeps only the newest snapshot
    rb.push(1, vec![1, 2, 3], 1);
    rb.push(2, vec![4, 5, 6], 1);
    assert_eq!(rb.len(), 1);
    assert_eq!(rb.pop_before(3), Some(vec![4, 5, 6]));
    assert!(rb.is_empty());

    // Runtime capacity shrink, mixed lengths and adversarial full diff.
    let states: Vec<(i64, Vec<u8>)> = vec![
        (1, vec![0x10; 64]),
        (2, vec![0x20; 64]), // 100% changed -> Full fallback
        (3, vec![0x20; 80]),
        (4, {
            let mut v = vec![0x20; 80];
            v[10] = 0x77;
            v
        }),
        (5, {
            let mut v = vec![0x20; 80];
            v[10] = 0x77;
            v[79] = 0x99;
            v
        }),
    ];
    for (frame, data) in &states {
        rb.push(*frame, data.clone(), 5);
    }
    assert_eq!(rb.len(), 5);

    // Shrink capacity to 3 on next push -> retains frames 4, 5, 6
    let s6 = {
        let mut v = vec![0x20; 80];
        v[10] = 0x77;
        v[79] = 0x99;
        v[0] = 0xAA;
        v
    };
    rb.push(6, s6.clone(), 3);
    assert_eq!(rb.len(), 3);

    // Step back from frame 6 -> discards 6, pops 5
    let popped5 = rb.pop_before(6).unwrap();
    assert_eq!(popped5, states[4].1);
    rb.recycle_scratch(popped5);

    // Push a divergent branch at frame 6b and rewind all the way back through 4
    let s6b = vec![0x55; 80];
    rb.push(6, s6b.clone(), 3);
    assert_eq!(rb.len(), 2); // frames 4 and 6b
    assert_eq!(rb.pop_before(7), Some(s6b));
    assert_eq!(rb.pop_before(6), Some(states[3].1.clone()));
    assert_eq!(rb.pop_before(4), None);

    // Shrinking a large rewind history releases excess deque backing memory
    let mut big = RewindBuffer::new();
    for frame in 1..=2000i64 {
        big.push(frame, vec![(frame & 0xFF) as u8; 64], 2000);
    }
    let bytes_at_2000 = big.memory_bytes();
    big.push(2001, vec![0xAB; 64], 4);
    let bytes_at_4 = big.memory_bytes();
    assert!(
        bytes_at_4 * 4 < bytes_at_2000,
        "expected deque shrink: before={bytes_at_2000}, after={bytes_at_4}"
    );
    big.push(2002, vec![0xCD; 64], 1);
    let bytes_at_1 = big.memory_bytes();
    assert!(
        bytes_at_1 <= bytes_at_4,
        "expected capacity-1 shrink: at4={bytes_at_4}, at1={bytes_at_1}"
    );

    // Draining a large history then pushing once with capacity 1 also releases deque capacity
    let mut drained = RewindBuffer::new();
    for frame in 1..=2000i64 {
        drained.push(frame, vec![(frame & 0xFF) as u8; 64], 2000);
    }
    let before_drain = drained.memory_bytes();
    while let Some(buf) = drained.pop_before(i64::MAX) {
        drained.recycle_scratch(buf);
    }
    assert!(drained.is_empty());
    drained.push(2001, vec![0xEF; 64], 1);
    let after_first_push = drained.memory_bytes();
    assert!(
        after_first_push * 4 < before_drain,
        "expected shrink on first push after drain: before={before_drain}, after={after_first_push}"
    );
}

#[test]
fn optional_trailers_stay_compact_across_eviction_seek_and_branch() {
    const RAM: usize = 256 * 1024;
    let state = |frame: u8| {
        let mut data = Vec::with_capacity(RAM + 12);
        data.resize(RAM, 0x55);
        data[0] = frame;
        data[RAM - 1] = !frame;
        if frame % 2 == 0 {
            data.extend_from_slice(&[frame; 12]);
        }
        data
    };
    let mut ring = RewindBuffer::new();
    for frame in 0..64 {
        ring.push(i64::from(frame), state(frame), 20);
    }
    assert_eq!(ring.len(), 20);
    assert!(ring.memory_bytes() < RAM * 3);
    ring.seal();
    let sealed = ring.memory_bytes();
    assert!(sealed < RAM + 4096);
    assert_eq!(ring.snapshot_before(44), None);
    for frame in 44..64 {
        let (at, data) = ring.snapshot_before(i64::from(frame) + 1).unwrap();
        assert_eq!(at, i64::from(frame));
        assert!(data == state(frame));
    }
    assert_eq!(ring.memory_bytes(), sealed);
    ring.truncate_after(52);
    assert!(ring.memory_bytes() < RAM + 4096);
    ring.seal();
    assert!(ring.memory_bytes() < sealed);
    ring.push(53, state(90), 20);
    assert!(ring.pop_before(54).unwrap() == state(90));
    for frame in (44..=52).rev() {
        assert!(ring.pop_before(i64::from(frame) + 1).unwrap() == state(frame));
    }
    assert!(ring.is_empty());
    ring.clear();
    assert_eq!(ring.memory_bytes(), 0);
}

#[test]
fn rewind_300_snapshots_stays_compact_and_exact() {
    let rom = testrom_path("AccuracyCoin.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    emu.config.rewind_interval = 6;
    emu.config.rewind_capacity = 300;

    let mut checkpoints: Vec<(i64, Vec<u8>)> = Vec::new();
    for _ in 0..1860 {
        emu.step_frame();
        emu.update_rewind();
        let f = emu.frame_count();
        if f >= 1800 && f % 6 == 0 {
            checkpoints.push((f, emu.save_state().unwrap()));
        }
    }

    assert_eq!(emu.rewind_count(), 300);
    // Previously 300 * 64 KiB = ~19.2 MiB; XOR-RLE keeps 300 idle snapshots well under 512 KiB.
    assert!(
        emu.rewind_bytes() < 512 * 1024,
        "rewind buffer too large: {} bytes",
        emu.rewind_bytes()
    );

    // Walk back through the saved checkpoints and confirm byte-for-byte state parity.
    for (expected_frame, expected_state) in checkpoints.iter().rev().skip(1) {
        assert!(emu.rewind_step());
        assert_eq!(emu.frame_count(), *expected_frame);
        assert_eq!(emu.save_state().unwrap(), *expected_state);
    }

    emu.unload();
    assert_eq!(emu.rewind_count(), 0);
    assert_eq!(emu.rewind_bytes(), 0);
}

#[test]
fn save_state_into_matches_save_state_and_reuses_capacity() {
    let rom = testrom_path("AccuracyCoin.nes");
    let mut emu = Emulator::new();
    emu.load_rom(&rom.to_string_lossy()).unwrap();
    emu.step_frame();

    let mut buf = Vec::new();
    emu.save_state_into(&mut buf).unwrap();
    assert_eq!(buf, emu.save_state().unwrap());

    let cap_after_first = buf.capacity();
    let ptr_after_first = buf.as_ptr();
    emu.step_frame();
    emu.save_state_into(&mut buf).unwrap();
    assert_eq!(buf, emu.save_state().unwrap());
    assert_eq!(buf.capacity(), cap_after_first);
    assert_eq!(buf.as_ptr(), ptr_after_first);
}
