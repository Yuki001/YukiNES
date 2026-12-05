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

#[test]
fn ninth_sprite_renders_only_when_unlimited() {
    let dir = TempDirGuard::new("unlimspr");
    let mut emu = Emulator::new();
    emu.load_rom(&build_stub_rom(&dir)).unwrap();

    // solid tile 0 (CHR RAM)
    for i in 0..16 {
        emu.cart_mut().data.chr[i] = 0xFF;
    }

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
        core.bus.ppu.write_register(6, 0x3F, &mut core.bus.cart, None);
        core.bus.ppu.write_register(6, 0x13, &mut core.bus.cart, None);
    }
    for _ in 0..2 {
        emu.step_cpu(); // let the pending v update land
    }
    {
        let core = emu.machine.as_mut().unwrap();
        let core = &mut *core;
        core.bus.ppu.write_register(7, 0x16, &mut core.bus.cart, None);
    }
    // re-solidify tile 0 in case an earlier stray write hit CHR RAM
    for i in 0..16 {
        emu.cart_mut().data.chr[i] = 0xFF;
    }

    // enable sprites only (background off => bgPixel 0 everywhere)
    emu.bus_mut().cpu_write(0x2001, 0x10 | 0x04, 0);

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
