<p align="center">
  <img src="docs/images/yukines-logo.png" alt="YukiNES logo" width="160">
</p>
<h1 align="center">YukiNES</h1>

**English** | [简体中文](README_CN.md)

YukiNES is a high-accuracy NES / Famicom emulator written in pure Rust, available as **native desktop apps for Windows x64 and macOS** and a **standalone, single-file Libretro core for RetroArch**.

It is the **first NES Libretro core to support V.R. Technology VT (OneBus) ROMs**.

| Native desktop | Famicom Girl skin · VT | RetroArch · VT |
|:---:|:---:|:---:|
| ![64-in-1](docs/images/desktop-standard-64in1.png) | ![dreamGEAR DGUN-2561](docs/images/famicom-girl-dreamgear.png) | ![Thumbs-Up! 240-in-1](docs/images/retroarch-thumbsup-240in1.png) |

## Features

- **Exceptional accuracy** — Scores **147/147** on AccuracyCoin with no skips and passes the full blargg CPU, PPU and APU test suites
- **Cartridge support** — 665 iNES / NES 2.0 mapper IDs and 250 UNIF board names
- **Native desktop apps** — DirectX 12 or OpenGL on Windows x64, Metal on both Apple silicon and Intel Macs
- **RetroArch shaders** — Load multi-pass Slang presets (`.slangp`) directly in the desktop app and adjust parameters live
- **Custom desktop skins** — Create window skins from transparent images, drag the window anywhere and switch skins anytime
- **VT support** — Both desktop and Libretro support large game collections from VT01–VT369 (OneBus) Plug and Play consoles and the VT369’s native **512×480** video mode
- **Full-featured NSF player** — Play NSF, NSFe and NSF2 music with a live spectrum display, a track list and keyboard shortcuts for switching tracks

![YukiNES mapper coverage, including legacy IDs 731–753 and 755–767](docs/images/mapper-coverage.png)

## Compatibility

- **Modern high-capacity multicarts** — CoolBoy, CoolGirl, BlazePro, Pixel Games and Yhc (mapper 500.0–500.7)
- **Reset-select multicarts** — Press Reset to cycle through 4, 8 or 16 games on mapper 374
- **Modern mappers** — Rainbow, plus automatic detection of MXM-1 and FlameCyclone on mapper 800.0 based on startup register writes and memory layout
- **Educational computers** — Yuxing D, 98 and F models, PC-95, Bung MFC and Subor SB-2000
- **Arcade systems** — VS. System and single-screen PlayChoice-10
- **Keyboards and mice** — Subor, BBK and Yuxing keyboards and mice, plus Family BASIC, PEC-586 and Bit-79 keyboards
- **Controllers** — Four Score, SNES controllers, Zapper light guns, Arkanoid paddles and the Hori Track trackball
- **Specialty peripherals** — Famicom microphone, Power Pad, Oeka Kids tablet, Datach and Barcode Battler readers
- **Disks and tapes** — Famicom Disk System, floppy drives, Study Box and the Famicom Data Recorder
- **Audio** — VRC6, VRC7, Namco 163, EPSM and other expansion audio chips, with a 12-channel mixer

## Quick start

### Desktop

1. Launch `yukines-desktop-dx.exe` (DirectX 12), `yukines-desktop-gl.exe` (OpenGL) or `YukiNES.app` (macOS).
2. Choose **File → Open ROM** to load a game, or press `⌘O` on macOS.
3. Use **Options → Language** to switch between English, Simplified Chinese and Japanese.

| Action | Default keys |
|---|---|
| Move | Arrow keys |
| A / B | `X` / `Z` |
| Start / Select | `Enter` / `Space` |
| Pause / Frame advance | `P` / `.` |
| Fast-forward / Rewind | Hold `Tab` / `Backspace` |
| Save / Load state | `F5` / `F8` |
| Fullscreen / Settings (Windows) | `Alt+Enter` / `F12` |
| Fullscreen / Settings (macOS) | `⌃⌘F` / `⌘,` |

### RetroArch

1. Copy the YukiNES core (`yukines_libretro.dll` on Windows) to `cores/`.
2. Copy [yukines_libretro.info](src/yukines-libretro/info/yukines_libretro.info) to `info/`.
3. Select YukiNES under **Load Core**, then choose **Load Content**.

### Optional firmware

Supply your own firmware. Set paths under **Settings → General** on desktop or place files in RetroArch’s `system/` folder.

- FDS — `disksys.rom`
- Study Box — `studybox.nes`
- Game Genie — `gamegenie.nes`
- VT369 — `VT369-00.BIN`
- EPSM — `ymf288_adpcm_rom.bin` or `ym2608_adpcm_rom.bin`

<details>
<summary>Building from source</summary>

- Rust 1.88 for all targets, plus CMake for desktop builds
- Windows — MSVC Build Tools and Windows SDK
- macOS — Xcode Command Line Tools

Run the command for your target in `src/`. Binaries go to `src/target/release/`.

```sh
# Windows · DirectX 12
cargo build --release -p yukines-desktop --locked
# Windows · OpenGL
cargo build --release -p yukines-desktop --no-default-features --features gl --locked
# macOS · Metal
cargo build --release -p yukines-desktop --no-default-features --features metal --locked
# Libretro
cargo build --release -p yukines-libretro --locked
```

When running a desktop build directly, keep `Shaders/`, `Skins/` and `Locales/` alongside the desktop executable.

</details>

## Credits and license

- Hardware — NESdev, [puNES](https://github.com/punesemu/puNES), [Mesen](https://github.com/SourMesen/Mesen), [MesenCE](https://github.com/nesdev-org/MesenCE), [AprNes](https://github.com/erspicu/AprNes)
- Mappers and VT — [libretro-fceumm](https://github.com/libretro/libretro-fceumm), [libretro-fceumm_next](https://github.com/negativeExponent/libretro-fceumm_next), [NintendulatorNRS](https://www.qmtpro.com/~nes/nintendulator/), [Furbtendulator](https://github.com/FurblandChannel/Furbtendulator), [FCEUX-2.8.1-Yhc](https://github.com/Yhc-Studio/FCEUX-2.8.1-Yhc)
- Audio — [ymfm](https://github.com/aaronsgiles/ymfm) (Aaron Giles), [emu2413](https://github.com/digital-sound-antiques/emu2413) (Mitsutaka Okazaki)
- Scaling — [xBRZ](https://sourceforge.net/projects/xbrz/) (Zenju), hq2x (Maxim Stepin)
- Scanline and CRT presets adapted from Phosphor Dot v3.2 by Roc-Y / 脑浆油条

[GPL-2.0-or-later](LICENSE) · [Third-party licenses and credits](LICENSES.md) · [Contributing](CONTRIBUTING.md)

## Contributors and special thanks

Special thanks to [@Yhc-Studio](https://github.com/Yhc-Studio) for their ongoing contributions and valuable feedback.
