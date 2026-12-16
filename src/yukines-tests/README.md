# YukiNES integration tests

Run these commands from the Rust workspace. Each suite links the dependencies once.
To run one module, pass its filename without `.rs` followed by `::` as the filter.

```sh
cargo +1.88.0 test -p yukines-tests --locked
cargo +1.88.0 test -p yukines-tests --locked -- --list
cargo +1.88.0 test -p yukines-tests --locked --test hardware peripherals_stage2::
cargo +1.88.0 test -p yukines-tests --locked --test sessions libretro_smoke::
cargo +1.88.0 test -p yukines-tests --locked --test cartridges --test emulation -- mappers_unif:: rom_loader::
```

| Suite | Coverage |
| --- | --- |
| [emulation](tests/emulation.rs) | CPU, PPU, audio, media, ROM loading, save states and accuracy |
| [cartridges](tests/cartridges.rs) | Mappers, boards, bank switching and persistence |
| [hardware](tests/hardware.rs) | Input, expansion devices and console variants |
| [desktop](tests/desktop.rs) | Settings, dialogs, rendering and recording |
| [sessions](tests/sessions.rs) | Host sessions and Libretro callbacks |
| [desktop_i18n](tests/desktop_i18n.rs) | Language and catalog changes in a separate process |

Cargo auto-discovery is disabled. When adding `tests/example.rs`, declare
`mod example;` in exactly one suite and check that `--list` shows the new tests.
Use `TempDirGuard` for temporary files. Tests in the same suite run concurrently,
so guard process-wide state and restore it on drop.
