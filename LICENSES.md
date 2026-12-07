# LICENSES

YukiNES is licensed under the **GNU General Public License v2.0 or later (GPL-2.0-or-later)** (see [LICENSE](LICENSE)).

This repository also incorporates or references third-party algorithms and test suites under their respective licenses:

## Third-Party Algorithms & Components

- **emu2413 (MIT)** — YM2413 (OPLL) / VRC7 synthesis implementation (`src/yukines-core/src/audio/opll.rs`), based on emu2413 v1.5.9 by Mitsutaka Okazaki (<https://github.com/digital-sound-antiques/emu2413>).
- **hq2x (Boost Software License 1.0)** — Pixel scaling shader (`src/yukines-desktop/Shaders/hq2x.wgsl`), based on Maxim Stepin's classic hq2x algorithm.
- **xBRZ (GPL-3.0)** — Pixel scaling filter (`src/yukines-desktop/src/video/xbrz_cpu.rs`, `src/yukines-desktop/Shaders/xbrz.wgsl`), based on Zenju's xBRZ algorithm (<https://sourceforge.net/projects/xbrz/>). See `src/yukines-desktop/Shaders/xbrz-LICENSE.md`.
- **PIC16C54 MCU (BSD-3-Clause)** — Minimal PIC16C54 microcontroller core (`src/yukines-core/src/mappers/common/pic16c54.rs`), originally by Tony La Porta.

## Reference Emulators

Hardware behavior, cartridge mappers, UNIF boards, and peripherals were developed with reference to open-source NES emulators including **libretro-fceumm** (GPL-2.0), **libretro-fceumm_next** (GPL-2.0), **puNES** (GPL-2.0), **Mesen / MesenCE**, **NintendulatorNRS / Furbtendulator**, and **AprNes**.

## Test ROMs

The test ROMs under `src/yukines-tests/testroms/` are from the `christopherpow/nes-test-roms` archive (blargg's test suites, etc.) and public-domain homebrew test suites, included solely for automated verification. Copyrights belong to their respective authors.
