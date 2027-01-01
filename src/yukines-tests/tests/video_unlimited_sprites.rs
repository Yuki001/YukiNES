//! UnlimitedSprites display extension (P2/T06 gate).

use yukines_core::ppu::Palette;
use yukines_core::Emulator;
use yukines_tests::TempDirGuard;

fn build_stub_rom(dir: &TempDirGuard) -> String {
    // NROM with CHR RAM; reset vector -> $8000, code: JMP $8000 (infinite loop)
    let mut data = vec![0u8; 16 + 16384];
    data[0..4].copy_from_slice(b"NES\x1a");
    data[4] = 1; // 16KB PRG
    data[5] = 0; // CHR RAM
    let prg = 16;
    data[prg] = 0x4C; // JMP $8000
    data[prg + 1] = 0x00;
    data[prg + 2] = 0x80;
    data[prg + 0x3FFC] = 0x00; // reset vector (mirrored at $FFFC)
    data[prg + 0x3FFD] = 0x80;
    let path = dir.join("unlimspr.nes");
    std::fs::write(&path, data).unwrap();
    path.to_string_lossy().to_string()
}

fn scene() -> Emulator {
    let dir = TempDirGuard::new("unlimspr");
    let mut emu = Emulator::new();
    emu.load_rom(&build_stub_rom(&dir)).unwrap();

    emu.bus_mut().ppu.oam.fill(0xff);

    // 10 sprites on scanline 100, each 8px apart, tile 0, palette 0
    {
        let ppu = &mut emu.bus_mut().ppu;
        for i in 0..10 {
            ppu.oam[i * 4] = 99; // Y (top-1)
            ppu.oam[i * 4 + 1] = 0; // tile 0
            ppu.oam[i * 4 + 2] = 0; // palette 0, no flip, front
            ppu.oam[i * 4 + 3] = (i * 8) as u8;
        }
    }

    // sprite palette 0 entry 1 -> distinctive color. Do this with rendering OFF:
    // the second $2006 write updates v after a 3-tick delay.
    {
        let core = emu.machine.as_mut().unwrap();
        let core = &mut *core;
        core.bus.ppu.read_register(2, &mut core.bus.cart, None); // reset the w toggle
        core.bus
            .ppu
            .write_register(6, 0x3F, &mut core.bus.cart, None);
        core.bus
            .ppu
            .write_register(6, 0x13, &mut core.bus.cart, None);
    }
    for _ in 0..2 {
        emu.step_cpu(); // let the pending v update land
    }
    {
        let core = emu.machine.as_mut().unwrap();
        let core = &mut *core;
        core.bus
            .ppu
            .write_register(7, 0x16, &mut core.bus.cart, None);
    }
    // re-solidify tile 0 in case an earlier stray write hit CHR RAM
    for i in 0..16 {
        emu.cart_mut().data.chr[i] = 0xFF;
    }

    // enable sprites only (background off => bgPixel 0 everywhere)
    emu.bus_mut().cpu_write(0x2001, 0x10 | 0x04, 0);

    emu
}

#[test]
fn sprite_counters_and_patterns_are_independent_at_every_x() {
    let mut emu = scene();
    for slot in 0..8 {
        let pattern = 0x91u8.rotate_left(slot as u32);
        emu.cart_mut().data.chr[slot * 16..slot * 16 + 16].fill(pattern);
        emu.bus_mut().ppu.oam[slot * 4 + 1] = slot as u8;
    }
    // Exercise X=0, the 127/128 boundary and the partially visible right edge.
    for offset in 0..32 {
        for slot in 0..8 {
            emu.bus_mut().ppu.oam[slot * 4 + 3] = (slot * 32 + offset) as u8;
        }
        emu.step_frame();
        for x in 0usize..256 {
            let expected = x.checked_sub(offset).is_some_and(|dx| {
                let pattern = 0x91u8.rotate_left((dx / 32) as u32);
                let bit = dx % 32;
                bit < 8 && pattern & (0x80 >> bit) != 0
            });
            assert_eq!(
                emu.bus().ppu.raw_pixels[100 * 256 + x] == 0x16,
                expected,
                "x={x}, offset={offset}"
            );
        }
    }
}

#[test]
fn ninth_sprite_renders_only_when_unlimited() {
    let mut emu = scene();
    emu.step_frame();

    let spr_color = Palette::default().lookup(0x16, 0);
    let x9 = 9 * 8 + 4; // inside sprite #9 (OAM index 9)

    // 8-sprite hardware limit: sprite #9 is not evaluated
    assert_ne!(spr_color, emu.framebuffer()[100 * 256 + x9]);
    // sprite #0 does render
    assert_eq!(spr_color, emu.framebuffer()[100 * 256 + 4]);

    emu.bus_mut().ppu.unlimited_sprites = true;
    emu.step_frame();
    assert_eq!(spr_color, emu.framebuffer()[100 * 256 + x9]);
}

fn adaptive_scene() -> Emulator {
    let mut emu = scene();
    let ppu = &mut emu.bus_mut().ppu;
    ppu.unlimited_sprites = true;
    ppu.adaptive_sprite_limit = true;
    emu
}

fn extra_visible(emu: &Emulator, y: usize) -> bool {
    emu.framebuffer()[y * 256 + 76] == Palette::default().lookup(0x16, 0)
}

#[test]
fn masks_fall_back_on_the_affected_line_only() {
    let mut emu = adaptive_scene();
    let oam = &mut emu.bus_mut().ppu.oam;
    // Sprite 0 shares X with sprite 5, but ends on row 100.
    oam[0] = 92;
    oam[3] = 40;
    emu.step_frame();
    assert!(!extra_visible(&emu, 100));
    assert!(extra_visible(&emu, 101));
    assert!(extra_visible(&emu, 107));
    assert!(!extra_visible(&emu, 108));
    emu.bus_mut().ppu.adaptive_sprite_limit = false;
    emu.step_frame();
    assert!(extra_visible(&emu, 100));
}

#[test]
fn priority_masks_and_left_edge_clipping_are_preserved() {
    let mut emu = adaptive_scene();
    for i in 0..8 {
        emu.bus_mut().ppu.oam[i * 4 + 2] = 0x20;
    }
    emu.step_frame();
    assert!(!extra_visible(&emu, 101));
    emu.bus_mut().ppu.oam[2] = 0;
    emu.step_frame();
    assert!(extra_visible(&emu, 101));
    // Swap the first and last X so the extra sprite is in the clipped area.
    emu.bus_mut().ppu.oam.swap(3, 39);
    emu.bus_mut().cpu_write(0x2001, 0x10, 0);
    emu.step_frame();
    let color = Palette::default().lookup(0x16, 0);
    assert_ne!(emu.framebuffer()[101 * 256 + 4], color);
    emu.bus_mut().cpu_write(0x2001, 0x14, 0);
    emu.step_frame();
    assert_eq!(emu.framebuffer()[101 * 256 + 4], color);
}

#[test]
fn tall_extra_sprites_follow_pattern_rows_and_vertical_flip() {
    let mut emu = adaptive_scene();
    emu.bus_mut().cpu_write(0x2000, 0x20, 0);
    emu.cart_mut().data.chr[16..32].fill(0);
    emu.step_frame();
    assert!(extra_visible(&emu, 107));
    assert!(!extra_visible(&emu, 108));
    emu.bus_mut().ppu.oam[38] = 0x80;
    emu.step_frame();
    assert!(!extra_visible(&emu, 107));
    assert!(extra_visible(&emu, 108));
    assert!(extra_visible(&emu, 115));
    assert!(!extra_visible(&emu, 116));
}

#[test]
fn display_modes_do_not_change_the_machine_snapshot_or_mapper_latches() {
    use yukines_core::mappers::PpuBusCtx;
    use yukines_tests::synthetic_rom::{build, Spec};
    let mut emu = scene();
    emu.bus_mut().cpu_write(0x2001, 0x1e, 0);
    let start = emu.save_state().unwrap();
    emu.step_frame();
    let hardware = emu.save_state().unwrap();
    for adaptive in [true, false] {
        emu.load_state(&start).unwrap();
        emu.bus_mut().ppu.unlimited_sprites = true;
        emu.bus_mut().ppu.adaptive_sprite_limit = adaptive;
        emu.step_frame();
        assert!(hardware == emu.save_state().unwrap());
    }
    for mapper in [9, 10, 165] {
        let rom = build(Spec {
            mapper,
            prg_banks16k: 8,
            chr_banks8k: 8,
            ..Default::default()
        });
        emu.load_rom_from_bytes(&rom, "latch.nes").unwrap();
        let ctx = PpuBusCtx {
            display_only: true,
            sprite_fetch: true,
            ..Default::default()
        };
        let before = emu.save_state().unwrap();
        let addr = if mapper == 165 { 0x1fe8 } else { 0x0fd8 };
        emu.cart_mut().ppu_read(addr, &ctx);
        assert!(before == emu.save_state().unwrap(), "mapper {mapper}");
        emu.cart_mut().ppu_read(addr, &PpuBusCtx::default());
        assert!(
            before != emu.save_state().unwrap(),
            "mapper {mapper} should latch real fetches"
        );
    }
}
