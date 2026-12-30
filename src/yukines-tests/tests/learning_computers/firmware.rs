//! Opt-in checks using the unmodified ZIPs in YUKINES_LEARNING_ROMS.
//! Expected CRCs below describe the default framebuffer after normal input.
use super::{emulator, Emulator, Key, KeyboardState, MouseKind, BBK, BT, EDITOR, PB, ZOSON};
use std::{fs, path::PathBuf};
use yukines_core::rom::{loader::read_rom_bytes, patcher::crc32};
use yukines_tests::TempDirGuard;

fn path(stem: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("YUKINES_LEARNING_ROMS").expect("set YUKINES_LEARNING_ROMS"))
        .join(format!("{stem}.zip"))
}

struct Run {
    e: Emulator,
    frame: usize,
}

impl Run {
    fn open(stem: &str, crc: u32, mapper: u16) -> Self {
        let mut e = emulator();
        let file = path(stem);
        e.load_rom(file.to_str().unwrap()).unwrap();
        let cart = &e.cart().data;
        assert_eq!(cart.rom_crc32, crc, "{stem}");
        assert_eq!(cart.mapper_number, mapper);
        assert_eq!(cart.rom_path, file.to_str().unwrap());
        assert_eq!(
            cart.source_prg_len(),
            read_rom_bytes(&file).unwrap().len() - 16
        );
        Self { e, frame: 0 }
    }

    fn until(&mut self, frame: usize) {
        assert!(frame >= self.frame);
        while self.frame < frame {
            self.e.step_frame();
            self.frame += 1;
        }
    }

    fn key(&mut self, frame: usize, key: Key) {
        self.until(frame);
        let mut keys = KeyboardState::default();
        keys.set(key, true);
        self.e.bus_mut().input.set_keyboard(keys);
        self.until(frame + 6);
        self.e
            .bus_mut()
            .input
            .set_keyboard(KeyboardState::default());
    }

    fn speech_before(&mut self, end: usize) {
        let mut heard = false;
        while self.frame < end {
            self.until(self.frame + 1);
            let cart = self.e.cart();
            heard |= cart.mapper.expansion_audio_level(&cart.data) != 0.0;
        }
        assert!(heard, "no speech from {}", self.e.cart().data.rom_path);
    }

    fn screen(&mut self, frame: usize, expected: u32) {
        self.until(frame);
        let rgba: Vec<_> = self
            .e
            .framebuffer()
            .iter()
            .flat_map(|p| p.to_le_bytes())
            .collect();
        assert_eq!(
            crc32(&[&rgba]),
            expected,
            "{} frame {frame}",
            self.e.cart().data.rom_path
        );
    }

    fn resume(mut self) {
        let mut fresh = emulator();
        let file = self.e.cart().data.rom_path.clone();
        fresh.load_rom(&file).unwrap();
        fresh.load_state(&self.e.save_state().unwrap()).unwrap();
        for _ in 0..24 {
            self.e.step_frame();
            fresh.step_frame();
            assert!(fresh.framebuffer() == self.e.framebuffer(), "{file}");
        }
        assert!(
            fresh.save_state().unwrap() == self.e.save_state().unwrap(),
            "{file}"
        );
    }
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn bbk_voice_no_2_opens_a_word_problem() {
    let mut run = Run::open("BBK Voice No.2 (Yingyongti Daquan card)", BBK, 171);
    run.speech_before(800);
    run.key(810, Key::Enter);
    run.screen(975, 0x2c90_c4c3);
    for frame in [1090, 1270, 1530, 1740] {
        run.key(frame, Key::Enter);
    }
    run.screen(1820, 0xff67_34b3);
    for frame in [1980, 2170, 2370, 2710] {
        run.key(frame, Key::Enter);
    }
    run.screen(3090, 0xbc4a_a7f1);
    run.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn batong_bios_reads_the_second_side_of_a_720k_disk() {
    let mut bios = Run::open("[BIOS] Batong BT-686", BT, 169);
    let mut disk = vec![0xe5; 720 * 1024];
    // The BIOS requests track 0, head 1, sectors 6 and 7 on startup.
    disk[14 * 512..15 * 512].fill(0x61);
    disk[15 * 512..16 * 512].fill(0x72);
    bios.e
        .cart_mut()
        .mapper
        .floppy_mut()
        .unwrap()
        .mount(&disk, true)
        .unwrap();
    bios.until(68);
    for (i, &value) in disk[14 * 512..16 * 512].iter().enumerate() {
        assert_eq!(bios.e.bus().peek(0x7600 + i as u16), value);
    }
    bios.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn batong_disk_prompt_system_cards_dictionary_and_typing() {
    let mut bios = Run::open("[BIOS] Batong BT-686", BT, 169);
    bios.screen(730, 0x01f6_0256);
    bios.resume();
    for (label, crc, help) in [
        ("System V2.0", 0x0a30_4c7a, 0x3957_3920),
        ("System V2.0, HT-DOS V1.0", 0xea66_ac41, 0x3957_3920),
        ("System V3.0", 0xe797_6c10, 0x3957_3920),
        ("System, HT-DOS V1.0", 0x0481_68e4, 0x2ed9_7ea4),
    ] {
        let mut run = Run::open(&format!("Batong BT-686 Card ({label})"), crc, 169);
        run.speech_before(1400);
        run.key(1420, Key::Space);
        run.key(2470, Key::Enter);
        run.screen(2580, 0xfd3f_368b); // WPS with the header in a separate font page
        run.key(2650, Key::H);
        run.screen(2870, help);
        run.resume();
    }
    let mut english = Run::open("Batong BT-686 Card (Yingyu Shengba II)", 0xdbd1_a903, 169);
    english.speech_before(680);
    english.key(700, Key::Space);
    english.key(1060, Key::Enter);
    english.screen(1400, 0xf734_cf18);
    english.resume();
    let mut integrated = Run::open("[BIOS] Batong BT-686 (BT040)", 0xc52d_bbb9, 169);
    integrated.speech_before(1400);
    integrated.key(1420, Key::Space);
    integrated.key(2470, Key::Right);
    integrated.key(2650, Key::Enter);
    integrated.key(2950, Key::Enter);
    integrated.screen(3130, 0xa8eb_3fc2);
    integrated.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn pec9388_distinct_host_and_knowledge_card_keep_their_original_data() {
    // These two checks cover loading and socket selection only.
    let mut alternate = Run::open("Pyramid PEC-9388", 0xf137_1ed2, 257);
    let image = read_rom_bytes(&path("Pyramid PEC-9388")).unwrap();
    assert!(alternate.e.cart().data.prg == image[16..]);
    alternate.until(900);
    alternate.resume();
    let name = "Pyramid PEC-9388 Card (Zhi Shi Da Quan)";
    let mut run = Run::open(name, 0x2bcd_4e88, 257);
    let card = read_rom_bytes(&path(name)).unwrap();
    assert!(run.e.cart().data.misc_rom == card[16..]);
    run.screen(390, 0x91fc_0a0f);
    run.key(410, Key::Num2);
    run.until(900);
    run.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn pec9388_basic_and_editor_with_printing() {
    let mut host = Run::open("Pyramid PEC-9388 (T1037)", 0xa385_b194, 257);
    host.screen(390, 0x91fc_0a0f);
    host.key(410, Key::Num4);
    host.screen(730, 0x57e8_c0f5);
    host.resume();
    let mut editor = Run::open(
        "Pyramid PEC-9388 Card (Zhong Wen Bian Ji Da Yin Ka)",
        0xb16e_4f14,
        257,
    );
    editor.key(410, Key::Num2);
    editor.key(740, Key::Num1);
    editor.screen(900, 0x56b8_8e59);
    editor.key(1060, Key::Space);
    editor.key(1320, Key::A);
    editor.key(1380, Key::B);
    editor.screen(1480, 0x4127_3f1c);
    editor.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn pec9388_soft_reset_starts_pb_and_the_short_editor_card() {
    // On these cards the menu entry point displays the title. Pressing
    // Reset retains the slot latch and WRAM and runs the card's reset vector.
    let mut pb = Run::open(
        "Pyramid PEC-9388 Card (PB Sheng Xiang Ka)",
        0x875b_f4a7,
        257,
    );
    pb.key(410, Key::Num2);
    pb.screen(720, 0xa0f7_6e70);
    pb.until(780);
    pb.e.soft_reset();
    pb.screen(920, 0x783d_dbf2);
    pb.key(970, Key::Numpad2);
    pb.screen(1050, 0xcdf9_abac);
    pb.key(1110, Key::Numpad8);
    pb.screen(1200, 0x783d_dbf2);
    pb.key(1240, Key::C);
    pb.screen(1370, 0x06bf_7a2f);
    pb.resume();

    let mut editor = Run::open("Pyramid PEC-9388 Card (Zhong Wen Bian Ji Ka)", EDITOR, 257);
    editor.key(410, Key::Num2);
    editor.screen(720, 0xef0d_de0e);
    editor.until(780);
    editor.e.soft_reset();
    editor.screen(900, 0x24fa_2898);
    editor.key(1080, Key::Space);
    editor.key(1250, Key::A);
    editor.key(1310, Key::B);
    editor.screen(1390, 0x4127_3f1c);
    editor.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn pec9588_corrected_systems_and_pb_typing() {
    for (stem, crc) in [
        ("Pyramid PEC-9588", 0xfe31_765b),
        ("Pyramid PEC-9588 (Xi Tong Han Zi Ka)", 0x8e6b_53da),
    ] {
        let mut run = Run::open(stem, crc, 164);
        run.key(340, Key::Enter);
        run.key(480, Key::Num1);
        run.screen(750, 0xa4b6_47e8);
        run.resume();
    }
    let mut pb = Run::open("Pyramid PEC-9588 Card (PB Xue Xi Ka)", PB, 164);
    pb.key(340, Key::Enter);
    pb.key(480, Key::Num2);
    pb.screen(750, 0x4487_70de);
    pb.key(800, Key::Num1);
    pb.key(1130, Key::Enter);
    pb.screen(1380, 0xe59e_cd71);
    pb.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn shuqiyu_lesson_selection_login_and_ps2_pointer() {
    for (label, crc, lesson) in [
        (
            "Duo Mei Ti Xin Xi Ji Shu Ru Men (1)",
            0x2d91_ec4a,
            0xd294_1b79,
        ),
        (
            "Duo Mei Ti Xin Xi Ji Shu Ru Men (2)",
            0x8e51_97e9,
            0xdb2d_d233,
        ),
        (
            "Duo Mei Ti Xin Xi Ji Shu Ru Men (4)",
            0xce7d_2a16,
            0xb3e1_60f0,
        ),
        (
            "Duo Mei Ti Yu Yin Shu Biao Dian Nao Jiao Xue Ji",
            0xe3d2_99be,
            0x9846_c9d0,
        ),
    ] {
        let mut run = Run::open(&format!("ShuQiYu {label} (Minimal host)"), crc, 178);
        assert_eq!(
            run.e.bus().input.mouse_ports()[1],
            Some(MouseKind::SuborPs2)
        );
        if crc != 0xe3d2_99be {
            run.speech_before(540);
        }
        run.key(550, Key::Down);
        run.key(690, Key::Enter);
        run.key(815, Key::Num1);
        run.screen(1000, lesson);
        run.resume();
    }
    let mut win = Run::open(
        "ShuQiYu Windows98 Lian Xi Ka (Minimal host)",
        0x36f4_6ed6,
        178,
    );
    win.key(1710, Key::Enter);
    win.screen(1910, 0x3336_9795);
    win.until(1990);
    win.e.bus_mut().input.set_mouse(15, 12, false, false);
    win.screen(2080, 0x154b_bf90);
    win.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn zoson_vcd_pointer_moves_on_both_axes() {
    let mut run = Run::open("[BIOS] ZosonVCD-G2002", ZOSON, 174);
    run.screen(154, 0xaa27_feb8);
    // The firmware copies the pointer to the first OAM entry on activity.
    for (frame, dx, dy, x, y) in [(170, 8, 6, 120, 134), (244, -5, -4, 115, 130)] {
        run.until(frame);
        run.e.bus_mut().input.set_mouse(dx, dy, false, false);
        run.until(frame + 65);
        assert_eq!(run.e.bus().peek(0x203), x);
        assert_eq!(run.e.bus().peek(0x200), y);
    }
    run.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn zoson_dram_probe_dos_and_dir() {
    let mut run = Run::open("[BIOS] ZosonVCD-G2002", ZOSON, 174);
    run.screen(620, 0x426a_d427);
    run.key(940, Key::D);
    run.key(999, Key::I);
    run.key(1050, Key::R);
    run.key(1100, Key::Enter);
    run.screen(1400, 0x73d7_02e9);
    run.resume();
}

#[test]
#[ignore = "requires the original learning computer ZIPs"]
fn companion_lookup_checks_payload_and_preserves_card_identity() {
    let dir = TempDirGuard::new("learning-card");
    let card = read_rom_bytes(&path("Pyramid PEC-9588 Card (PB Xue Xi Ka)")).unwrap();
    let file = dir.join("card.nes");
    let file = file.to_str().unwrap();
    let mut e = emulator();
    let error = e.load_rom_from_bytes(&card, file).unwrap_err();
    assert!(error.to_string().contains("Pyramid PEC-9588"));
    let host = dir.join("Pyramid PEC-9588.nes");
    let mut bytes = read_rom_bytes(&path("Pyramid PEC-9588")).unwrap();
    bytes[16] ^= 1;
    fs::write(&host, &bytes).unwrap();
    assert!(e.load_rom_from_bytes(&card, file).is_err());
    bytes[16] ^= 1;
    fs::write(&host, &bytes).unwrap();
    e.load_rom_from_bytes(&card, file).unwrap();
    let data = &e.cart().data;
    assert_eq!(data.rom_crc32, PB);
    assert_eq!(data.rom_path, file);
    assert!(data.prg == bytes[16..]);
    assert!(data.misc_rom == card[16..]);
}
