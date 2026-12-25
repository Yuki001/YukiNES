# AGENTS.md

Before making changes or opening a pull request in this repository, read and follow [`CONTRIBUTING.md`](CONTRIBUTING.md) ([简体中文](CONTRIBUTING_CN.md)).

## Quick Reference

- **Workspace root**: Run all `cargo` commands from `src/` using the pinned toolchain in [`src/rust-toolchain.toml`](src/rust-toolchain.toml) (`1.88.0`) with `--locked`.
- **Mandatory gates** (run from `src/`):
  - `cargo clippy --workspace --all-targets --locked -- -D warnings` (plus `--no-default-features --features gl` on Windows or `--features metal` on macOS when touching desktop crates)
  - `cargo test -p yukines-tests --locked`
  - Run relevant desktop probes (`--probe-*`) for UI/rendering changes and `cargo build --release -p yukines-libretro --locked` for Libretro/core changes.
- **Core rules**: Follow all architecture, ownership, platform-isolation, i18n, test-registration, and licensing rules documented in [`CONTRIBUTING.md`](CONTRIBUTING.md). Do not bypass or weaken architecture-guard tests (`rust_invariants`, `desktop_host`, `desktop_i18n`).
