<p align="center">
  <img src="docs/images/yukines-logo.png" alt="YukiNES logo" width="160">
</p>
<h1 align="center">YukiNES</h1>

**English** | [简体中文](README_CN.md)

**YukiNES** is a high-accuracy Nintendo Entertainment System / Famicom (NES / FC) emulator written in **pure Rust**, built for both hardware fidelity and everyday usability. Its **Windows and macOS desktop application** uses wgpu and statically linked SDL3, with native Win32 and AppKit interfaces. YukiNES also ships as a **standalone single-file Libretro core** for RetroArch — the **first NES Libretro core to support V.R. Technology VT (OneBus) ROMs**.

Passing AccuracyCoin (147/147), `nestest`, and the full blargg CPU/PPU/APU suites, YukiNES covers **655 iNES / NES 2.0 cartridge mapper IDs** (plus FDS), **245 UNIF board names**, and full **V.R. Technology VT01–VT369 (OneBus) SoC** hardware (including native `512×480` HiRes dynamic resolution) while delivering smooth, low-latency gameplay.

> [!WARNING]
> *Most of this project was developed with AI-assisted coding, and real-world testing is not yet exhaustive. If you encounter any bugs or compatibility issues during testing, please open an issue.*

<table>
  <tr>
    <td align="center" width="31%">
      <img src="docs/images/desktop-standard-64in1.png" alt="YukiNES Rust desktop in standard window mode running 64-in-1"><br>
      <sub><b>Standard Window (No Skin)</b> — 64-in-1</sub>
    </td>
    <td align="center" width="37%">
      <img src="docs/images/famicom-girl-dreamgear.png" alt="YukiNES Rust desktop running the dreamGEAR My Arcade DGUN-2561 game menu in the Famicom Girl skin"><br>
      <sub><b>Desktop Skin + VT (OneBus)</b> — dreamGEAR My Arcade DGUN-2561</sub>
    </td>
    <td align="center" width="32%">
      <img src="docs/images/retroarch-thumbsup-240in1.png" alt="YukiNES Libretro core running Thumbs-Up! 240-in-1 Mini Arcade Machine in RetroArch"><br>
      <sub><b>Libretro Core + VT (RetroArch)</b> — Thumbs-Up! 240-in-1 Mini Arcade Machine</sub>
    </td>
  </tr>
</table>

---

## Features

### Accuracy, Regions & Hardware Coverage
- **High-Accuracy Rust Core**: Passes all 147 automated checks in AccuracyCoin, `nestest`, and the full blargg CPU/PPU/APU test suites (**155/155** automatable accuracy ROMs passing, 0 failed).
- **Multi-Region & Power-On Options**: Supports **NTSC**, **PAL**, and **Dendy** timing (auto-detected from headers or selectable manually), plus configurable CPU/PPU power-on alignment and initial RAM state (`0x00`, `0xFF`, or random).
- **Mapper and UNIF support** covers **655 iNES / NES 2.0 cartridge mapper IDs** (plus FDS) and **245 UNIF board names** (including 9 UNIF-only implementations), with support for specialized hardware such as **OneBus / VT01–VT369 SoC**, **PIC16C54 MCU**, **93Cx6 / 24C04 EEPROM**, **SST 39SF Flash**, and **Game Doctor**.

### V.R. Technology VT Series (VT01–VT369 / OneBus)
- **Full Console & OneBus Mapper Coverage**: Supports NES 2.0 Extended Console Types `$05`–`$0A` (**VT01 STN**, **VT02**, **VT03**, **VT09**, **VT32**, **VT369**) and all **13 OneBus mappers** (`256`, `270`, `296`, `407`, `408`, `419`, `423`, `424`, `425`, `426`, `427`, `436`, `496`), including continuous 4 KiB internal RAM (VT09/VT32/VT369) and GPIO serial peripherals (`SerialROM`, `InverterROM`, `24C04` EEPROM).
- **Enhanced VT Graphics & Native `512×480` HiRes**: Implements all four hardware palettes (VT01 red/cyan STN, VT03 4096-color Y/C with selectable styles, VT32 12-bit RGB444 with optional blueish-cast removal, VT369 15-bit RGB555), 4bpp / 256-color modes, 3-bit EVA, 16px wide sprites, and native `512×480` VT369 HiRes rendering with seamless `256×240 ⇄ 512×480` dynamic resolution across the wgpu desktop renderer, overscan/screenshots, auto-splitting AVI recorder, and Libretro (`SET_GEOMETRY`).
- **VT Audio, ALU & Sound CPU**: Includes OneBus dual APU & Raw PCM (VT02–VT09), VT32 delayed opcode decryption, dual-channel PCM/IMA-ADPCM & hardware multiply/divide ALU, and VT369 3× CPU / half-speed PPU-APU clock modes plus a dedicated **VT369 Sound CPU** (LLE with 9 custom opcodes, timer IRQ, hardware MAC & packet ADPCM, plus optional 3/4-channel firmware HLE) and deterministic v14 save states.

### Video, Shaders & Desktop Skins
- **wgpu hardware rendering** uses DirectX 12 or OpenGL/WGL on Windows and Metal on macOS. The DX12 build minimizes graphics memory use. Both platforms support 1×–6× integer scaling, resizable window, fullscreen (`Alt+Enter` on Windows, `⌃⌘F` on macOS), selectable aspect ratios (`1:1` / `8:7` / `5:4` / `11:8`), 0°/90°/180°/270° rotation & horizontal flip, independent per-edge overscan cropping, pixel-coverage sharp scaling or bilinear smoothing, VSync, background/sprite layer toggles, sprite limit removal (Off, Adaptive or Unlimited), and PPU overclock scanlines.
- **Built-in & Custom RetroArch Slang Presets & WGSL Shaders**: Both DX12 and OpenGL builds ship with 7 built-in `.slangp` presets under `Shaders/slangp/` (`Scanline`, `Scanline (Diffusion)`, `CRT`, `CRT (Diffusion)`, plus pure-GPU pixel-art scalers **Scale2x**, **hq2x**, and **xBRZ**), support loading external multi-pass `.slangp` presets in the background (with nested `#reference`, external LUTs, frame history, pass feedback, and a native `Shader Parameters` window), and also support dropping custom single-pass `*.display.wgsl` shaders into `Shaders/` (with up to 8 levels of `#include` and non-destructive fallback).
- **Palette System**: Built-in presets (Default, Sony CXA2025AS, Firebrandx Nostalgia / YUV, Monochrome, Green), external `.pal` import/export, and an interactive 64-color palette editor with live preview.
- **Transparent Desktop Skins**: Borderless transparent desktop/TV-frame skins (bundled with `famicom-girl` and `snow-girl`) featuring cross-process click-through on transparent holes, GPU-scaled texture sampling, free dragging, 35%–150% scale presets, independent skin/viewport opacity (100% / 80% / 50% / 30%), per-skin settings & fixed PAR support, fullscreen round-trip, and custom JSON v1 skin packs.

### Audio & Expansion Sound
- **SDL3 Audio Pipeline & 12-Channel Mixer**: Selectable output playback device, configurable sample rate (11.025–192 kHz) and buffer latency, independent volume, mute toggles, and stereo panning for all 12 internal and expansion channels, plus duty-cycle swap and reverse DMC options.
- In **Settings → Audio**, choose a Famicom sound profile, reduce DMC pops, suppress high triangle tones or switch between clean and multiplexed Namco 163 audio. Headphone crossfeed, room reverb and three-band EQ are optional. Background and fast-forward volume controls and dynamic rate correction with VSync affect playback only.
- **Full Expansion Audio**: Supports **VRC6**, **VRC7 (YM2413)**, **Namco 163**, **Sunsoft 5B**, **MMC5**, **FDS**, **Study Box** PCM voice playback, and **EPSM (Yamaha YMF288 / OPN3L)** (6-channel 4-op FM, 3-channel SSG, 6-channel ADPCM-A rhythm, and timer IRQs for NES 2.0 extended console type `$04`).
- **NSF, NSFe and NSF2 music player** with a GPU spectrum display, clickable transport controls and a track list. The player follows the file’s playlist and shows song names, credits, elapsed time, length and fade. It supports NSF2 timer IRQs, continuous INIT playback, suppressed PLAY and appended metadata.
  - In **Settings > Audio** or the Libretro audio options, untimed songs default to 180 seconds and advance after 5 seconds of silence. A missing fade defaults to 5 seconds. Set any value to 0 to disable that fallback. Explicit track lengths take priority over silence detection. The last song loops to the first.
- **Data folders** in **Settings > General** let you set separate locations for battery saves, save states, game profiles, cheats, screenshots, AVI and WAV. Leave a path blank to keep the portable default. Relative paths start at the executable folder. Reopen the game to change its automatic save, profile and cheat locations. Existing files stay in place.
- **Game profiles** store video, audio preset and mix, system region, controller types, expansion devices and DIP switches. Choose **Emulation > Per-Game Settings > Save Game Profile for This ROM**, then edit the settings. Clear the entry to restore global values. Device bindings, firmware and data folders stay global. Old video profiles and DIP settings remain readable.

### Input & Peripherals
- **SDL3 Gamepad & Keyboard Input**: Fully remappable keyboard and SDL3 gamepad/joystick bindings with persistent device GUID/path identity and hot-plug recognition, adjustable analog dead-zone, configurable Turbo auto-fire rate, and D-pad opposite-direction filtering.
- **4-Player, SNES Pads & Microphones**: Supports **NES Four Score** and **Famicom 4-Player Adapter**, **SNES 16-bit Controllers** (NES 2.0 `$2B` auto-detect or per-port manual override, with keyboard and SDL face/shoulder button mapping), plus **Famicom 2P Microphone** and **Bandai Karaoke Studio Microphone** (Mapper 188).
- **Light Guns, Paddles, Mice & Trackballs**: Covers **NES / Famicom / Dual Zapper**, **VS Zapper**, **City Patrolman Lightgun** (VT/OneBus), **NES / Famicom / Double Arkanoid Vaus Paddle**, **Subor Mouse** (8-bit & 24-bit 1P/2P), **SNES Mouse**, and **Hori Track** with rotation/flip-aware pointer mapping.
  - With automatic device selection, NES 2.0 IDs `$40` and `$46` connect the Subor and BBK keyboards with their PS/2 mice on port 2. `$48` selects the SNES mouse on port 2. `$43` and `$44` select the Yuxing mouse on port 1, with a Subor keyboard for `$44`. Mapper 169 has its own keyboard. Check **Settings > Input** for active devices and keyboard mode. Manual port and expansion selections override their respective defaults.
- **Keyboards, Tape Recorder & External Storage**: Supports **Family BASIC**, **Subor**, **PEC-586**, **Bit-79**, and **Golden/Keda** keyboards with `Scroll Lock` **Keyboard Mode** passthrough; **Famicom Data Recorder** & **Sharp C1 Cassette** (`.tap` / `.wav` playback & recording under `Emulation > Data Recorder (Tape)`); and persistent external storage for **ASCII Turbo File** (8 KiB `.tf`) and **IGS Battle Box** (512 B `.battlebox.sav`).
- **Yuxing computers (Mapper 169) and Bung MFC (Mapper 761)** use drive A. After opening the firmware, use **Emulation → Yuxing / Bung MFC Floppy Drive A** to swap disks, change write protection or export a copy. SB-2000 uses drive B. Yuxing also supports its built-in keyboard and mouse. In Libretro, opening a disk directly uses `YUXING.BIN` in the system directory. For Bung MFC, load the firmware first and insert a disk via Disk Control. Supply your own firmware and disk images.
- **Barcode Readers & Specialized Controllers**: Unified `Emulation > Barcode Reader...` dialog for **Bandai Datach** (Mapper 157) and **Sunsoft Barcode Battler**, alongside **NES Power Pad**, **Famicom Family Trainer**, **Oeka Kids Tablet**, **Bandai Hyper Shot**, **Konami Hyper Shot**, **Jissen Mahjong**, **Party Tap**, **Exciting Boxing**, **Coconuts Pachinko**, **Top Rider**, **Pokkun Moguraa**, and **Famicom Network System Controller** — auto-detected via NES 2.0 / embedded `nes20db` or manually configurable under `F12 > Input`.

### Native UI, Recording & Quality-of-Life Tools
- **Native Win32 and AppKit interfaces** with a multilingual menu bar, puNES-style segmented status bar, DPI-aware dialogs (6-tab Settings, Input Config, Cheats, Palette Editor, Stereo Setup, iNES / NES 2.0 Header Editor, modeless Log, NSF Tracklist), and per-game configuration overrides. Menus, dialogs, and status text are loaded from external JSON packs under `Locales/` (bundled with **English**, **Simplified Chinese**, and **Japanese**), with live no-restart switching via `Options > Language` or `Settings > General`.
- **Save States & Rewind**: 10 quick-save slots (plus Save/Load State As), hold-to-rewind, fast-forward (hold or toggle, 2×–16× or unlimited), frame advance, and automatic battery `.sav` persistence.
- **Patching & Cheats**: Automatic or manual **IPS / UPS / BPS** patching; **Game Genie** (including real Game Genie BIOS boot & passthrough), **Pro Action Replay**, RAM cheats, and `.cht` cheat files.
- **Offscreen Async Recording & Screenshots**: Capture presented or raw 1× PNG screenshots, record AVI video at native resolution or 2× nearest-neighbor (independent of presentation shaders), and record continuous mono/stereo WAV audio. AVI uses built-in lossless ZMBV by default. Select uncompressed RGB24 under `Settings > Video > AVI codec` if needed. Recording continues while minimized or switching fullscreen or skin modes. AVI files split at 3.8 GB or when the resolution changes.

---

## Compatibility

- **Supported Formats**:
  - Cartridges: `.nes` (iNES / NES 2.0), `.unf` / `.unif` (UNIF)
  - Disk System: `.fds` (headered or headerless Famicom Disk System images, with disk flipping, save persistence, and write-protection)
  - Music & Educational Media: `.nsf` / `.nsfe`, `.studybox` (Fukutake Study Box cassettes with mono PCM WAV audio)
  - Archives: The Rust desktop app loads the first supported media file in archive order from `.zip` and `.7z`
- **Mapper & Board Coverage**:
  - **655 iNES / NES 2.0 cartridge mapper IDs** (plus FDS at ID 20), covering official Nintendo MMC1–MMC5, Konami VRC1–VRC7, Namco 163, Sunsoft FME-7/5B, Bandai FCG, Tengen RAMBO-1, all 13 OneBus / VT01–VT369 SoC boards, Game Doctor, and extensive third-party/multicart boards.
  - **245 UNIF board names** include 236 entries mapped to numeric IDs and 9 UNIF-only implementations. This includes all 213 boards in the `libretro-fceumm` inventory.
  - Legacy IDs 740–753 and 755–767 load directly. Memory layout distinguishes FlameCyclone from MXM-1 on 800.0 and Ling Tong from the FDS conversion test board on 767. Private ID 3927.0 requires the seven-game layout with 512 KiB each of PRG and CHR ROM. Identification still needs confirmation with original dumps.

![Rust core mapper IDs. The main grid covers 0–640 including FDS at 20. Additional IDs are 682, 740–753, 755–767, 800, 801, 3870, 3872 and 3927.](docs/images/mapper-coverage.png)

---

## Usage

### Windows Desktop (`yukines-desktop-dx.exe` / `yukines-desktop-gl.exe`)

All Windows x64 builds (`yukines-desktop-dx.exe`, `yukines-desktop-gl.exe`, and `yukines_libretro.dll`) statically link the MSVC CRT/C++ runtime (`+crt-static`) and depend only on built-in Windows system DLLs — no separate Visual C++ Redistributable installation is required.

Launch `yukines-desktop-dx.exe` (DirectX 12) or `yukines-desktop-gl.exe` (OpenGL) and open a game via `File > Open ROM...`, or pass a ROM path on the command line:

```bash
yukines-desktop-dx.exe "path/to/game.nes"
# or OpenGL build:
yukines-desktop-gl.exe "path/to/game.nes"
```

Optional command-line flags:
- `--studybox <path/to/cassette.studybox>` — Insert a Study Box cassette at startup
- `--studybox-bios <path/to/bios.nes>` — Override the Study Box Mapper 186 BIOS ROM path

> YukiNES reads `config.json` beside the executable (`yukines-desktop-dx.exe` / `yukines-desktop-gl.exe`) and uses defaults if the file is missing. Configuration changes are saved atomically to that file.

#### Default Controls

| Action | Default Key |
|---|---|
| D-Pad | `↑` `↓` `←` `→` |
| A / B | `X` / `Z` |
| Turbo A / Turbo B | `C` / `V` |
| Start / Select | `Enter` / `Space` |
| Pause / Frame Advance | `P` / `.` |
| Fast-Forward (Hold / Toggle) | `Tab` / `` ` `` |
| Rewind (Hold) | `Backspace` |
| Soft Reset / Hard Reset | `R` / `T` |
| Save / Load State | `F5` / `F8` |
| Next / Previous State Slot | `PageUp` / `PageDown` |
| Screenshot | `F9` |
| Famicom Microphone | `M` |
| Toggle Keyboard Mode (Passthrough) | `Scroll Lock` |
| Window Scale (1×–6×) | `1` – `6` |
| Toggle Fullscreen | `Alt + Enter` |
| Open Settings | `F12` |
| NSF Previous / Next Track | `←` / `→` (while playing NSF) |

> All controller bindings and shortcuts can be customized in `Options > Input Settings` or via `F12`. When a Zapper or Arkanoid paddle is connected, use your mouse to aim/move and fire. For light guns, choose **Off**, **Crosshair** or **Dot** in `F12 > Video > Gun sight`. The sight is off by default and stays out of screenshots and recordings.

> In `F12 > Shortcuts`, click a gamepad field and press a button or trigger. Set **Hotkey Enable** to require a P1 modifier, for example Back + RB to save or Back + LT to rewind. By default both inputs are blocked in the game until released. Press Delete in the capture field to return to single-button shortcuts.

#### Optional BIOS Setup

YukiNES does not bundle any copyrighted BIOS files. To use the following hardware add-ons, configure your own BIOS paths under `F12 > General`:
- **Famicom Disk System (FDS)**: 8 KiB `disksys.rom` (also auto-detected in the ROM directory or application folder if left blank). Switch disk sides via `Emulation > FDS`.
- **Study Box**: Mapper 186 BIOS `.nes`. Once configured, `.studybox` cassettes can be opened directly; manage cassettes under `Emulation > StudyBox`.
- **Game Genie**: Original Game Genie BIOS `.nes`. When enabled, games boot through the Game Genie code entry screen before launching.
- **VT369**: Optional 4 KiB `VT369-00.BIN` firmware for VT369 ROMs that do not embed a 4 KiB firmware block. VT03 palette style, VT32 blueish-cast removal, and VT369 sound mode (LLE / firmware HLE) are also configurable under `F12 > General`.
- **EPSM (YMF288)**: Optional 8 KiB ADPCM-A rhythm ROM (`ymf288_adpcm_rom.bin` or `ym2608_adpcm_rom.bin`; if left blank, YukiNES checks the application BIOS folder and then the ROM directory, or falls back to zero-filled rhythm ROM while keeping FM and SSG active).

#### Interface Language

YukiNES defaults to **English** on first launch and saves the active language (`Language`) in `config.json` for subsequent launches. Switch languages live without restarting via `Options > Language` (or `F12 > General > Language`). Translations are stored as external UTF-8 JSON files in `Locales/` (`en.json`, `zh.json`, `ja.json`); dropping additional `*.json` files into `Locales/` makes them selectable automatically.

#### Desktop Skins

Open the `Skin` menu to switch between bundled skins (`famicom-girl`, `snow-girl`) or load a custom skin via `Custom...`. While using a skin, click the monitor's power button or right-click any draggable area of the skin to open the menu, and press `Alt + Enter` to temporarily enter fullscreen.

#### RetroArch Shader Presets

Extract a Slang shader pack under the application folder, keeping its directory structure intact, and choose a `.slangp` via `Options > Shader > Load RetroArch Preset (.slangp)...`. Presets inside the application folder use relative paths, so their recent entries and parameter overrides travel with the portable folder. `Shader Parameters...` previews changes and saves only values that differ from the resolved preset defaults in `config.json`.

If an older driver or an individual preset cannot run the Slang chain, YukiNES automatically keeps the last working shader or falls back to the built-in display. Prefer DX12 for complex multi-pass presets such as `crt-royale`.

---

### RetroArch (Libretro Core)

YukiNES ships as a standalone single-file Libretro core with no external DLL dependencies — and is the **first NES Libretro core with support for V.R. Technology VT (OneBus) ROMs**:

1. Copy `yukines_libretro.dll` into RetroArch's `cores/` directory.
2. Copy `yukines_libretro.info` into RetroArch's `info/` directory.
3. *(Optional)* For FDS, Study Box, Game Genie, or EPSM rhythm ROM support, place the corresponding files in RetroArch's `system/` directory:
   - `disksys.rom` (FDS BIOS)
   - `studybox.nes` (Study Box BIOS)
   - `gamegenie.nes` (Game Genie BIOS)
   - `ymf288_adpcm_rom.bin` or `ym2608_adpcm_rom.bin` (8 KiB EPSM ADPCM-A rhythm ROM)

When upgrading, replace both the core and its `.info` file so RetroArch can recognize memory maps and deterministic save states. The **Audio** category includes console profiles, DMC click reduction, high-frequency triangle suppression and N163 mixing. N163 controls appear only for matching content with expansion audio enabled.

---

## Building from Source

### Prerequisites

- **Windows** requires a DirectX 12 or OpenGL 3.3+ GPU, Visual Studio Build Tools with MSVC, and the Windows SDK.
- **macOS** requires a Metal-capable GPU and Xcode Command Line Tools.
- **Rust** 1.88.0 is pinned in `src/rust-toolchain.toml`.
- **CMake**: Required when building `yukines-desktop` (statically compiles SDL3 via `sdl3-sys`)

### 1. Build & Run the Pure Rust Desktop App (Recommended)

#### macOS (Metal)

```sh
cd src
cargo +1.88.0 build --release -p yukines-desktop --no-default-features --features metal --locked
./target/release/yukines-desktop-mac "path/to/rom.nes"
```

Use `⌘O` to open a ROM, `⌘,` for Settings and `⌃⌘F` for fullscreen. Keep `Shaders/`, `Skins/` and `Locales/` beside the executable. The Cargo build stores configuration there. An app bundle uses `~/Library/Application Support/YukiNES/`. See the [macOS guide (Chinese)](src/yukines-desktop/MACOS.md) for resource paths and diagnostic commands.

#### Windows (DirectX 12 / OpenGL)

```powershell
# Run from the repository root
Push-Location src
cargo build --release -p yukines-desktop --locked                                   # DirectX 12 -> yukines-desktop-dx.exe
cargo build --release -p yukines-desktop --no-default-features --features gl --locked # OpenGL     -> yukines-desktop-gl.exe
Pop-Location
```

When built separately with the two commands above, each target compiles only its own graphics backend (with SDL3 statically linked; note that `--all-features` or combined workspace builds unify features) and automatically copies the required external `Shaders/`, `Skins/`, and `Locales/` folders beside the binary in `src/target/release/`.

To assemble two clean standalone portable directories from the repository root (clearing any stale output first, copyable anywhere without `.NET` or `SDL3.dll`):

```powershell
Remove-Item "dist/yukines-desktop-dx", "dist/yukines-desktop-gl" -Recurse -Force -ErrorAction SilentlyContinue
foreach ($variant in @(
    @{ Dir = "dist/yukines-desktop-dx"; Exe = "yukines-desktop-dx.exe" },
    @{ Dir = "dist/yukines-desktop-gl"; Exe = "yukines-desktop-gl.exe" }
)) {
    New-Item -ItemType Directory -Force $variant.Dir | Out-Null
    Copy-Item "src/target/release/$($variant.Exe)" $variant.Dir -Force
    Copy-Item "src/target/release/Shaders" $variant.Dir -Recurse -Force
    Copy-Item "src/target/release/Skins" $variant.Dir -Recurse -Force
    Copy-Item "src/target/release/Locales" $variant.Dir -Recurse -Force
}
```

Run either build directly:

```bash
dist/yukines-desktop-dx/yukines-desktop-dx.exe "path/to/rom.nes"
dist/yukines-desktop-gl/yukines-desktop-gl.exe "path/to/rom.nes"
```

### 2. Build the Standalone Libretro Core

```bash
cd src
cargo build --release -p yukines-libretro --locked
```

The compiled core is output to `src/target/release/yukines_libretro.dll`, with its info file at `src/yukines-libretro/info/yukines_libretro.info`.

### 3. Run the Test Suite

```bash
cd src
cargo test -p yukines-tests --locked
```

---

## Reference Emulators & Acknowledgements

YukiNES is developed with reference to hardware documentation from the NESdev community as well as the following open-source emulators and projects:

- **[libretro-fceumm](https://github.com/libretro/libretro-fceumm)** & **[libretro-fceumm_next](https://github.com/negativeExponent/libretro-fceumm_next)** — Reference for iNES / NES 2.0 cartridge mappers, UNIF boards, peripherals, and hardware behavior
- **[puNES](https://github.com/punesemu/puNES)** — Reference for PPU open-bus decay, APU timing tables, peripherals (Four Score, Arkanoid Vaus, keyboards, data recorder, Datach barcode), palette presets, overscan defaults, and desktop UI inspiration
- **[Mesen](https://github.com/SourMesen/Mesen)** / **[MesenCE](https://github.com/nesdev-org/MesenCE)** — Reference for NES hardware timing, Study Box cassette protocol, EPSM bus/interface wiring, and expansion/input peripherals (keyboards, mice, data recorder, Turbo File, Battle Box, barcode readers, and specialized controllers)
- **[NintendulatorNRS](https://www.qmtpro.com/~nes/nintendulator/)** / **[Furbtendulator](https://github.com/FurblandChannel/Furbtendulator)** — Reference for V.R. Technology VT01–VT369 (OneBus) SoC hardware, extended mappers, and Famicom clone/specialty peripherals
- **[AprNes](https://github.com/erspicu/AprNes)** — Reference for cycle-accurate CPU/PPU/APU behavior
- **[ymfm](https://github.com/aaronsgiles/ymfm)** (Aaron Giles, BSD-3-Clause) — Yamaha YMF288 (OPN3L) FM / SSG / ADPCM-A sound synthesis algorithm (ported as a minimal pure-Rust subset for EPSM)
- **[emu2413](https://github.com/digital-sound-antiques/emu2413)** (Mitsutaka Okazaki) — YM2413 (OPLL) / VRC7 audio synthesis algorithm
- **[xBRZ](https://sourceforge.net/projects/xbrz/)** (Zenju) & **hq2x** (Maxim Stepin) — Pixel-art scaling filter algorithms
- **Phosphor Dot v3.2 (荧光点 v3.2)** (Roc-Y / 脑浆油条) — Built-in Slang shader presets (`Scanline`, `Scanline (Diffusion)`, `CRT`, `CRT (Diffusion)` under `Shaders/slangp/`) adapted from this project

---

## License

YukiNES is licensed under the **GNU General Public License v2.0 or later (GPL-2.0-or-later)** — see [LICENSE](LICENSE). Additional third-party attributions and test ROM notices are listed in [LICENSES.md](LICENSES.md).
