//! Shared presentation contracts. Exercise every profile on either host without a GPU.
use std::{
    fs,
    path::{Path, PathBuf},
};
use yukines_desktop::native_ui::{graphics::GpuBackend, skin::ViewportBlend};

// A UI token must never be moved into the worker, even on a host where
// its implementation happens to contain only integer handles.
mod thread_affinity {
    use static_assertions::{assert_impl_all, assert_not_impl_any};
    use yukines_desktop::native_ui::{
        graphics::RenderTarget,
        host::{Dialog, GameWindow, MenuBar, MenuHandle, Popup, RawMouse, WindowEvents, WindowId},
        sdl_host::{SdlApp, SdlWindow},
        skin::SkinWindow,
        PauseWakeHandle, UiEvent,
    };
    assert_not_impl_any!(SdlApp: Send, Sync);
    assert_not_impl_any!(SdlWindow: Send, Sync);
    assert_not_impl_any!(WindowId: Send, Sync);
    assert_not_impl_any!(WindowEvents: Send, Sync);
    assert_not_impl_any!(Dialog: Send, Sync);
    assert_not_impl_any!(GameWindow: Send, Sync);
    assert_not_impl_any!(SkinWindow: Send, Sync);
    assert_not_impl_any!(RenderTarget: Send, Sync);
    assert_not_impl_any!(MenuBar: Send, Sync);
    assert_not_impl_any!(MenuHandle: Send, Sync);
    assert_not_impl_any!(Popup: Send, Sync);
    assert_not_impl_any!(RawMouse: Send, Sync);
    assert_impl_all!(UiEvent: Send);
    assert_impl_all!(PauseWakeHandle: Send, Sync);
}

#[cfg(windows)]
#[test]
fn windows_file_drop_dispatches_one_unicode_file_and_skips_invalid_paths() {
    use yukines_desktop::native_ui::{
        host::{pump_once, GameWindow, MenuBar},
        probe::drop_on_viewport,
        sdl_host::{SdlApp, SdlWindow, SdlWindowOptions},
        MenuSpec, UiEvent,
    };

    let dir = yukines_tests::TempDirGuard::new("drop");
    let missing = dir.join("missing.nes");
    let first = dir.join("游戏 🎮 テスト.nes");
    let second = dir.join("another.zip");
    fs::write(&first, []).unwrap();
    fs::write(&second, []).unwrap();

    let sdl = SdlApp::init().unwrap();
    let window = SdlWindow::create(
        &sdl,
        SdlWindowOptions {
            title: "File drop test",
            width: 256,
            height: 240,
            hidden: true,
            resizable: false,
            transparent: false,
            borderless: false,
        },
    )
    .unwrap();
    let owner = window.window().unwrap();
    let menu = MenuBar::build(&MenuSpec { items: vec![] }).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let game = GameWindow::attach(owner, &menu, tx).unwrap();
    let opened = || {
        let mut events = Vec::new();
        pump_once(&sdl, None, &mut events);
        events.extend(rx.try_iter());
        events
            .into_iter()
            .filter_map(|event| match event {
                UiEvent::OpenFile(path) => Some(path),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    drop_on_viewport(game.render_target(), &[dir.path(), &missing]).unwrap();
    assert!(opened().is_empty());
    drop_on_viewport(game.render_target(), &[&missing, dir.path(), &first, &second]).unwrap();
    assert_eq!(opened(), [first]);
    drop_on_viewport(game.render_target(), &[&second]).unwrap();
    assert_eq!(opened(), [second]);
}

#[test]
fn viewport_opacity_is_applied_by_exactly_one_compositor() {
    for opacity in [0.0, 0.01, 0.25, 0.5, 0.77, 1.0] {
        let gpu = ViewportBlend::new(opacity, true);
        assert_eq!(gpu.shader_opacity, opacity);
        assert_eq!(gpu.window_alpha, 255);

        let native = ViewportBlend::new(opacity, false);
        assert_eq!(native.shader_opacity, 1.0);
        assert_eq!(
            native.window_alpha,
            (opacity.max(0.01) * 255.0).round() as u8
        );
    }
}

#[test]
fn distinct_launchers_select_supported_presenters() {
    let default = GpuBackend::for_host(false);
    let alternate = GpuBackend::for_host(true);
    #[cfg(windows)]
    assert_eq!((default, alternate), (GpuBackend::Dx12, GpuBackend::Gl));
    #[cfg(target_os = "macos")]
    assert_eq!((default, alternate), (GpuBackend::Metal, GpuBackend::Metal));
}

#[test]
fn backend_profiles_preserve_native_presentation_and_sampling_rules() {
    use GpuBackend::{Dx12, Gl, Metal};
    for backend in [Dx12, Gl, Metal] {
        let descriptor = backend.instance_descriptor(false).unwrap();
        assert_eq!(descriptor.backends.bits().count_ones(), 1);
        assert_eq!(backend.render_when_occluded(), backend == Metal);
        assert_eq!(backend.supports_multiple_samplers(), backend != Gl);
    }
    assert_eq!(
        Dx12.preferred_surface_format(),
        Metal.preferred_surface_format()
    );
    assert_ne!(
        Dx12.preferred_surface_format(),
        Gl.preferred_surface_format()
    );
    assert!(Gl.instance_descriptor(true).is_err());
    let direct = Dx12.instance_descriptor(false).unwrap();
    let visual = Dx12.instance_descriptor(true).unwrap();
    assert_ne!(
        direct.backend_options.dx12.presentation_system,
        visual.backend_options.dx12.presentation_system,
    );
}

// Inspect tokens before cfg expansion. A Mac runner must also see code hidden
// behind a Windows-only cfg (and vice versa). Comments and ordinary user-facing
// text, including translations and examples, aren't platform dependencies.
fn forbidden_desktop_tokens(source: &str) -> Vec<String> {
    use proc_macro2::{TokenStream, TokenTree};

    fn inspect(stream: TokenStream, errors: &mut Vec<String>) {
        let mut dot = false;
        let mut tokens = stream.into_iter().peekable();
        while let Some(token) = tokens.next() {
            match &token {
                TokenTree::Group(group) => inspect(group.stream(), errors),
                TokenTree::Ident(id) => {
                    let name = id.to_string();
                    let name = name.trim_start_matches("r#");
                    if matches!(
                        name,
                        "cfg_attr"
                            | "target_os"
                            | "target_env"
                            | "target_family"
                            | "target_vendor"
                            | "target_arch"
                            | "unix"
                            | "win32"
                            | "macos"
                            | "windows_sys"
                            | "windows_core"
                            | "winsafe"
                            | "cocoa"
                            | "core_graphics"
                            | "sdl3_sys"
                            | "raw_window_handle"
                            | "RawWindowHandle"
                            | "RawDisplayHandle"
                            | "HWND"
                            | "HMENU"
                            | "NSWindow"
                            | "NSView"
                            | "NSMenu"
                            | "hwnd"
                            | "raw_hmenu"
                            | "native_handle"
                            | "OS"
                            | "FAMILY"
                            | "ARCH"
                            | "Dx12"
                            | "Gl"
                            | "Metal"
                            | "DX12"
                            | "METAL"
                    ) || (name == "windows" && !dot)
                        || (name == "os"
                            && matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ':'))
                        || (name == "cfg"
                            && (matches!(tokens.peek(), Some(TokenTree::Punct(p)) if p.as_char() == '!')
                                || matches!(tokens.peek(), Some(TokenTree::Group(g)) if g.delimiter() == proc_macro2::Delimiter::Parenthesis)))
                        || name.starts_with("objc2")
                        || name.ends_with("_hwnd")
                    {
                        errors.push(name.to_owned());
                    }
                }
                TokenTree::Literal(value) => {
                    if matches!(
                        value.to_string().as_str(),
                        r#""CARGO_CFG_TARGET_OS""#
                            | r#""CARGO_CFG_TARGET_FAMILY""#
                            | r#""Dx12""#
                            | r#""macos""#
                            | r#""windows""#
                            | r#""linux""#
                            | r#""Metal""#
                            | r#""Gl""#
                    ) {
                        errors.push(value.to_string());
                    }
                }
                _ => {}
            }
            dot = matches!(token, TokenTree::Punct(p) if p.as_char() == '.');
        }
    }

    let tokens: TokenStream = source.parse().expect("Rust tokenization failed");
    let mut errors = Vec::new();
    inspect(tokens, &mut errors);
    errors
}

fn rust_sources(root: &Path) -> Vec<PathBuf> {
    let mut pending = vec![root.to_owned()];
    let mut sources = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                sources.push(path);
            }
        }
    }
    sources
}

#[test]
fn desktop_including_probes_is_platform_independent() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../yukines-desktop/src");
    let mut violations = Vec::new();
    for path in rust_sources(&src) {
        let source = fs::read_to_string(&path).unwrap();
        let relative = path.strip_prefix(&src).unwrap();
        let source = match relative.to_str() {
            Some("main.rs" | "main_gl.rs") => source
                .strip_prefix(
                    r#"#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]"#,
                )
                .unwrap_or(&source),
            _ => &source,
        };
        let tokens = forbidden_desktop_tokens(source);
        if !tokens.is_empty() {
            violations.push(format!("{}: {}", relative.display(), tokens.join(", ")));
        }
    }
    assert!(
        violations.is_empty(),
        "Move platform-specific code into native-ui:\n{}",
        violations.join("\n")
    );
}

#[test]
fn architecture_guard_reads_inactive_branches_but_ignores_comments() {
    for source in [
        "#[cfg(any(windows, unix))] fn f() {}",
        "if cfg!(target_os=\"macos\") {}",
        "use yukines_native_ui::{win32::probe, macos};",
        "let id = window.native_handle();",
        "let platform = std::env::consts::OS;",
        "use std::os::raw::c_void;",
        r#"if cfg!(feature = "gl") {}"#,
        r#"#[cfg(feature = "metal")] fn f() {}"#,
        r#"if probe::PLATFORM == "macos" {}"#,
        "let host = std::env::consts::ARCH;",
        "if driver == \"Dx12\" {}",
    ] {
        assert!(!forbidden_desktop_tokens(source).is_empty(), "{source}");
    }
    assert!(
        forbidden_desktop_tokens("let os = args.windows(2); // #[cfg(windows)] HWND").is_empty()
    );
}

// Backend types are re-exported under common names in host.rs and skin.rs.
// Compare both source trees, including the target Cargo did not compile. Parameter
// names, destructuring and trailing commas do not affect a caller's signature.
#[test]
fn backend_window_and_control_apis_match_on_both_hosts() {
    use quote::ToTokens;
    use std::collections::BTreeSet;
    use syn::{FnArg, ImplItem, Item, Visibility};

    const TYPES: &[&str] = &[
        "PseudoModalDialog",
        "MenuBarHost",
        "MenuHandle",
        "RawMouse",
        "NormalHost",
        "SkinHostWindow",
    ];

    fn api(platform: &str) -> BTreeSet<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../yukines-native-ui/src");
        let mut methods = BTreeSet::new();
        for path in rust_sources(&root.join(platform)) {
            let src = fs::read_to_string(&path).unwrap();
            let file = syn::parse_file(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for item in file.items {
                let Item::Impl(block) = item else { continue };
                let owner = block.self_ty.to_token_stream().to_string();
                if block.trait_.is_some() || !TYPES.contains(&owner.as_str()) {
                    continue;
                }
                for item in block.items {
                    let ImplItem::Fn(method) = item else { continue };
                    if !matches!(method.vis, Visibility::Public(_)) {
                        continue;
                    }
                    let mut sig = method.sig;
                    for arg in &mut sig.inputs {
                        if let FnArg::Typed(arg) = arg {
                            *arg.pat = syn::parse_quote!(_);
                        }
                    }
                    sig.inputs.pop_punct();
                    methods.insert(format!("{owner}::{}", sig.to_token_stream()));
                }
            }
        }
        for name in TYPES {
            assert!(
                methods.iter().any(|s| s.starts_with(&format!("{name}::"))),
                "{platform}: no public methods found for {name}"
            );
        }
        methods
    }

    let win = api("win32");
    let mac = api("macos");
    assert_eq!(
        win.difference(&mac).collect::<Vec<_>>(),
        mac.difference(&win).collect::<Vec<_>>(),
        "Public methods must match. Put backend diagnostics behind native_ui::probe.",
    );
}

#[test]
fn platform_dependencies_are_one_way() {
    let native = include_str!("../../yukines-native-ui/Cargo.toml");
    let desktop = include_str!("../../yukines-desktop/Cargo.toml");
    let manifest = |text: &str| {
        text.lines()
            .map(|line| line.split('#').next().unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let native = manifest(native);
    let desktop = manifest(desktop);
    for package in ["yukines-desktop", "yukines-core", "yukines-bridge"] {
        assert!(
            !native.contains(package),
            "Business dependency in native UI: {package}"
        );
    }
    for package in [
        "windows-sys",
        "winsafe",
        "objc2",
        "raw-window-handle",
        "sdl3-sys",
        "cocoa",
    ] {
        assert!(
            !desktop.contains(package),
            "Native dependency in desktop: {package}"
        );
    }
    assert!(desktop.contains("yukines-native-ui"));
    for entry in ["lib.rs", "main.rs", "main_gl.rs", "main_mac.rs"] {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../yukines-desktop/src")
            .join(entry);
        assert!(
            std::fs::read_to_string(file)
                .unwrap()
                .contains("#![forbid(unsafe_code)]"),
            "Missing unsafe-code prohibition in {entry}"
        );
    }
    assert!(native.contains("build-from-source-static"));
}

#[test]
fn probe_verdict_distinguishes_untested_capabilities_and_failures() {
    use yukines_desktop::probe_report::{Cases, Verdict};
    let mut cases = Cases::default();
    assert_eq!(cases.verdict(), Verdict::Skip);
    cases.skip("native", "unavailable");
    assert_eq!(cases.verdict(), Verdict::Skip);
    assert_eq!(cases.count(Verdict::Pass), 0);
    cases.pass("frame", "live");
    assert_eq!(cases.verdict(), Verdict::Pass);
    assert_eq!(cases.count(Verdict::Skip), 1);
    cases.check("size", false, "wrong size");
    cases.pass("later", "done");
    assert_eq!(cases.verdict(), Verdict::Fail);
    let mut duplicate = Cases::default();
    duplicate.pass("sample", "first");
    duplicate.pass("sample", "second");
    assert_eq!(duplicate.verdict(), Verdict::Fail);
}
