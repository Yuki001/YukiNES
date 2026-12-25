## Summary

<!-- Describe what this PR changes and why. Link related issues if any (e.g. Fixes #123). -->

## Scope

- [ ] Emulation core (`yukines-core`) / Mappers
- [ ] Bridge (`yukines-bridge`)
- [ ] Desktop frontend (`yukines-desktop`) / Native UI (`yukines-native-ui`)
- [ ] Libretro core (`yukines-libretro`)
- [ ] Tests / Documentation / CI

## Verification

<!-- List the exact commands you ran from `src/` and paste or summarize the results. For UI/rendering changes, attach screenshots or probe summaries. -->

- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` passed with 0 warnings
- [ ] `cargo test -p yukines-tests --locked` passed
- [ ] Alternate desktop backend clippy checked (`--features gl` on Windows / `--features metal` on macOS, if desktop/native-ui changed)
- [ ] Relevant desktop probes (`--probe-*`) or `yukines-libretro` release build verified (if applicable)

## Core Guidelines Checklist

Please confirm you have read [CONTRIBUTING.md](https://github.com/Yuki001/YukiNES/blob/master/CONTRIBUTING.md) ([简体中文](https://github.com/Yuki001/YukiNES/blob/master/CONTRIBUTING_CN.md)):

- [ ] No `unsafe` added to `yukines-core`, `yukines-bridge`, or `yukines-desktop`; no `Rc` / `RefCell` / `Arc<Mutex>` / `RwLock` / global mutable statics in `yukines-core`
- [ ] All new tests live in `src/yukines-tests/`, are registered in a suite entry, and appear in `cargo test -p yukines-tests --locked -- --list`
- [ ] Mapper/core changes include save-state round-trip coverage (if applicable)
- [ ] Desktop changes preserve platform isolation (`desktop_host` tests green) and update all three locale files (`en.json`, `zh.json`, `ja.json`, `desktop_i18n` green) (if applicable)
- [ ] No copyrighted ROMs, BIOS/firmware files, or runtime artifacts (`config.json`, `.sav`, `.state`) included
- [ ] Contribution is licensed under GPL-2.0-or-later (and `LICENSES.md` updated if third-party code/assets were added)
