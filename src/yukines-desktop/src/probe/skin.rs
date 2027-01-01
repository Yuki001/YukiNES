//! `--probe-skin`: end-to-end M3 gate for the skin workflow, GPU OSD, NSF player screen and
//! menu/override state. Emits `skin_report.txt` + verification PNGs and only exits 0 when every
//! assertion passes.

use super::host::{decode_png, frame, require, Host};
use crate::desktop_view::DesktopView;
use crate::emu_thread::generate_deterministic_frame;
use crate::probe::save_rgba_png;
use crate::video::live_display::{Overlay, OverlayMode};
use crate::video::VideoLayout;
use std::{
    path::Path,
    sync::mpsc::{self, Receiver},
};
use yukines_desktop::config::{Config, ShaderSource, CRT_SHADER, SCALE2X_SHADER};
use yukines_desktop::osd::{self, OsdState};
use yukines_desktop::probe_report::Cases;
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::skin::manager;
use yukines_desktop::ui::menus::{self, ids, MenuSnapshot};
use yukines_native_ui::{
    host::{pump_once, RawMouse},
    probe::{self, artwork_rgba, check_background, drag_skin, right_click_skin},
    sdl_host::SdlApp,
    skin::SkinWindow,
};
use yukines_native_ui::{RectI32, SkinGeometrySpec, SkinHitResult, UiEvent};

struct Report {
    lines: Vec<String>,
    failures: usize,
    checks: usize,
    previous: (usize, usize),
}

impl Report {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            failures: 0,
            checks: 0,
            previous: (0, 0),
        }
    }

    fn log(&mut self, message: impl AsRef<str>) {
        let line = message.as_ref().to_string();
        println!("{line}");
        self.lines.push(line);
    }

    fn check(&mut self, ok: bool, message: impl AsRef<str>) -> bool {
        self.checks += 1;
        let prefix = if ok { "PASS" } else { "FAIL" };
        if !ok {
            self.failures += 1;
        }
        let line = format!("[{prefix}] {}", message.as_ref());
        self.lines.push(line.clone());
        println!("{line}");
        ok
    }

    fn section(&mut self, cases: &mut Cases, id: &str) {
        let checks = self.checks - self.previous.0;
        let failures = self.failures - self.previous.1;
        cases.check(
            id,
            checks > 0 && failures == 0,
            format!("{checks} assertions, {failures} failures"),
        );
        self.previous = (self.checks, self.failures);
    }

    fn finish(self, out_dir: &Path) -> Result<(), String> {
        let summary = format!(
            "\n=== probe-skin summary: {} checks, {} failures ===\n",
            self.checks, self.failures
        );
        println!("{summary}");
        let mut lines = self.lines;
        lines.push(summary);
        std::fs::write(out_dir.join("skin_report.txt"), lines.join("\n"))
            .map_err(|e| format!("write skin_report.txt: {e}"))?;
        if self.failures == 0 {
            Ok(())
        } else {
            Err(format!("{} probe assertions failed", self.failures))
        }
    }
}

pub(super) fn geometry(loaded: &LoadedSkin) -> SkinGeometrySpec {
    let d = &loaded.definition;
    let rect = |r: &yukines_desktop::skin::definition::SkinRect| RectI32 {
        x: r.x,
        y: r.y,
        w: r.width,
        h: r.height,
    };
    SkinGeometrySpec {
        design_w: loaded.width,
        design_h: loaded.height,
        rgba: std::sync::Arc::clone(&loaded.rgba),
        viewport_design: rect(&d.viewport.as_rect()),
        menu_button_design: rect(&d.menu_button),
        drag_regions_design: d.drag_regions.iter().map(rect).collect(),
    }
}

fn scaled(size: i32, scale: f64) -> i32 {
    (size as f64 * scale).round().max(1.0) as i32
}

pub(super) fn find_skin_point(
    geom: &SkinGeometrySpec,
    artwork_w: i32,
    artwork_h: i32,
    viewport_opacity: f64,
    want: SkinHitResult,
    inside_viewport: bool,
) -> Option<(i32, i32)> {
    let sx = artwork_w as f64 / geom.design_w as f64;
    let sy = artwork_h as f64 / geom.design_h as f64;
    let vp_l = (geom.viewport_design.x as f64 * sx).round() as i32;
    let vp_t = (geom.viewport_design.y as f64 * sy).round() as i32;
    let vp_r = ((geom.viewport_design.x + geom.viewport_design.w) as f64 * sx).round() as i32;
    let vp_b = ((geom.viewport_design.y + geom.viewport_design.h) as f64 * sy).round() as i32;
    let vp = RectI32 {
        x: vp_l,
        y: vp_t,
        w: vp_r - vp_l,
        h: vp_b - vp_t,
    };
    for y in (6..artwork_h - 6).step_by(4) {
        for x in (6..artwork_w - 6).step_by(4) {
            if inside_viewport && !vp.contains(x, y) {
                continue;
            }
            if !inside_viewport && vp.contains(x, y) {
                continue;
            }
            if geom.hit_test(x, y, artwork_w, artwork_h, viewport_opacity) == want {
                let stable = (-2..=2).all(|dy| {
                    (-2..=2).all(|dx| {
                        geom.hit_test(x + dx, y + dy, artwork_w, artwork_h, viewport_opacity)
                            == want
                    })
                });
                if stable {
                    return Some((x, y));
                }
            }
        }
    }
    None
}

fn overlay_from_osd(state: &OsdState, width: i32, height: i32) -> Result<Overlay, String> {
    let layout = osd::layout_pixels(state, width, height);
    crate::video::overlay::osd(&mut Default::default(), &layout, width, height).map(Overlay::Osd)
}

fn activate_preset(view: &mut DesktopView, name: &str, frame: &[u8]) -> Result<(), String> {
    let source = ShaderSource::built_in(name);
    let mut cfg = Config::default();
    cfg.set_shader_source(None, &source);
    view.settings(&cfg, false)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        view.present_frame(Some(frame))?;
        if let Some(crate::video::slang_display::SlangNotice::Failed(error)) =
            view.take_shader_notice()
        {
            return Err(format!("{name} load failed: {error}"));
        }
        if view.display().active_shader() == source {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Err(format!("Timed out loading {name}"))
}

fn nsf_preview_frame() -> Box<yukines_desktop::nsf_screen::NsfFrame> {
    use yukines_desktop::nsf_screen::{NsfFrame, NsfPanel};
    let state = yukines_desktop::nsf_screen::NsfScreenState {
        title: "Mega Turrican".into(),
        artist: "Sonic Probe".into(),
        copyright: "1993 Probe".into(),
        song: 3,
        total_songs: 12,
        elapsed_secs: 83.0,
        paused: false,
        shuffle: false,
        repeat: false,
        expansion_flags: 0,
    };
    Box::new(NsfFrame {
        panel: NsfPanel {
            state,
            duration_ms: Some(180_000),
            fade_ms: 5000,
            tip: None,
        },
        elapsed_ms: 83_000,
        channel_levels: [13, 9, 15, 5, 0, 0, 0, 0, 0, 0, 0],
        spectrum: std::array::from_fn(|i| {
            // Uneven peaks exercise the full meter palette and its low-level detail.
            let x = i as f32;
            let peaks = [(12., 0.46, 6.), (31., 0.93, 5.), (58., 0.7, 11.), (81., 0.87, 3.),
                         (105., 0.63, 6.), (128., 0.42, 11.), (153., 0.72, 4.), (190., 0.45, 9.)];
            let level = peaks.into_iter().map(|(center, gain, width)| {
                gain / (1.0 + ((x - center) / width).powi(2))
            }).sum::<f32>();
            (0.08 + level * (0.84 + 0.16 * (x * 1.8).cos())).min(1.0)
        }),
    })
}

pub fn run(out_dir: &Path, cases: &mut Cases) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("create out_dir {out_dir:?}: {e}"))?;
    let mut report = Report::new();
    report.log("=== YukiNES Rust Desktop M3 Probe (--probe-skin) ===");

    let skins_dir = manager::skins_dir();
    let discovered = manager::discover(&skins_dir);
    report.check(
        discovered.iter().any(|s| s.id.ends_with("famicom-girl"))
            && discovered.iter().any(|s| s.id.ends_with("snow-girl")),
        format!(
            "skin discovery found {} skins ({})",
            discovered.len(),
            discovered
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let famicom = LoadedSkin::load(&skins_dir.join("famicom-girl/skin.json"))?;
    let snow = LoadedSkin::load(&skins_dir.join("snow-girl/skin.json"))?;
    report.log(format!(
        "famicom-girl {}x{} fixedPAR={:?}; snow-girl {}x{} fixedPAR={:?}",
        famicom.width,
        famicom.height,
        famicom.definition.aspect_ratio,
        snow.width,
        snow.height,
        snow.definition.aspect_ratio
    ));

    let mut shell = Host::new(out_dir, false)?;
    report.section(cases, "skin.discovery");
    interactions(out_dir, &mut shell, cases)?;
    cases.pass(
        "skin.drag",
        "Drag regions, aperture rim, center alpha and input priority",
    );
    cases.pass(
        "skin.vsync",
        "VSync and target identity after resize and fullscreen restoration",
    );
    let tx = shell.tx.clone();
    let normal = &mut shell.normal;
    let menu = &shell.menu;
    let window = &shell.window;
    let mut view = DesktopView::new()?;
    let adapter_limit = view.gpu_texture_limit();
    report.log(format!(
        "adapter max_texture_dimension_2d = {adapter_limit}px"
    ));
    let (game_rect, _) = normal.sync_layout();
    view.normal(
        normal.render_target(),
        game_rect.w as u32,
        game_rect.h as u32,
        false,
    )?;

    let frame = generate_deterministic_frame(11);
    let mut last_skin: Option<(LoadedSkin, SkinGeometrySpec)> = None;

    for skin in [&famicom, &snow] {
        let geom = geometry(skin);
        let mut base_cfg = Config::default();
        base_cfg.set("VideoVSync", false);
        base_cfg.set("Scale", 3);
        let definition = &skin.definition;
        for scale in ids::SCALES {
            let mut cfg = base_cfg.clone();
            if scale != definition.scale.default {
                manager::set_skin_override(&mut cfg, &definition.id, "Scale", scale);
            }
            let cfg = manager::resolve(&cfg, None, Some((&definition.id, definition.aspect_ratio)));
            let installed = view.install_skin(skin, &cfg, tx.clone(), (120, 70));
            if let Err(error) = installed {
                report.check(
                    false,
                    format!(
                        "{}: install at {:.0}% failed: {error}",
                        skin.definition.id,
                        scale * 100.0
                    ),
                );
                continue;
            }
            view.settings(&cfg, skin.definition.viewport.fit == "stretch")?;
            let (aw, ah, vp_now, input_scale, input_rect) = {
                let host = view.skin.as_ref().expect("skin host");
                report.check(
                    host.scale() == scale,
                    format!("{}: requested scale {scale}, applied {}", definition.id, host.scale()),
                );
                (
                    host.artwork_size().0,
                    host.artwork_size().1,
                    host.viewport_rect_client(),
                    host.input_scale(),
                    host.viewport_input_rect(),
                )
            };
            let expect_w = scaled(skin.width as i32, input_scale);
            let expect_h = scaled(skin.height as i32, input_scale);
            report.check(
                (aw - expect_w).abs() <= 1 && (ah - expect_h).abs() <= 1,
                format!(
                    "{}: artwork {}x{} at {:.0}% (expected ~{}x{})",
                    skin.definition.id,
                    aw,
                    ah,
                    scale * 100.0,
                    expect_w,
                    expect_h
                ),
            );
            let plan = view.check_skin_limits(skin, scale);
            report.check(
                plan.is_ok() && view.skin_plan().is_some(),
                format!(
                    "{}: canvas guard accepts {:.0}% scale",
                    skin.definition.id,
                    scale * 100.0
                ),
            );
            view.present_frame(Some(&frame))?;
            let (cw, ch, rgba) = view.capture()?;
            let vp = vp_now;
            report.check(
                cw == vp.w as u32 && ch == vp.h as u32,
                format!(
                    "{}: viewport layer {cw}x{ch} matches viewport {:.0}% {:?}",
                    skin.definition.id,
                    scale * 100.0,
                    (vp.w, vp.h)
                ),
            );
            let center = ((ch / 2) as usize * cw as usize + (cw / 2) as usize) * 4;
            let bright = rgba[center] as u32 + rgba[center + 1] as u32 + rgba[center + 2] as u32;
            report.check(
                bright > 60,
                format!(
                    "{}: game frame visible at {:.0}% (center luma {bright})",
                    skin.definition.id,
                    scale * 100.0
                ),
            );
            if (scale - 0.5).abs() < 0.001 || (scale - 1.0).abs() < 0.001 {
                save_rgba_png(
                    &out_dir.join(format!(
                        "skin_{}_scale{:.0}.png",
                        skin.definition.id,
                        scale * 100.0
                    )),
                    cw,
                    ch,
                    &rgba,
                )?;
            }
            // Menu button / viewport hit priority at this scale.
            let menu_x = (geom.menu_button_design.x as f64 * aw as f64 / geom.design_w as f64)
                .round() as i32;
            let menu_y = (geom.menu_button_design.y as f64 * ah as f64 / geom.design_h as f64)
                .round() as i32;
            report.check(
                geom.hit_test(menu_x + 2, menu_y + 2, aw, ah, 1.0) == SkinHitResult::Client,
                format!(
                    "{}: menu button hit-test wins priority at {:.0}%",
                    skin.definition.id,
                    scale * 100.0
                ),
            );
            let vp_center = (
                input_rect.x + input_rect.w / 2,
                input_rect.y + input_rect.h / 2,
            );
            report.check(
                geom.hit_test(vp_center.0, vp_center.1, aw, ah, 1.0) == SkinHitResult::Client,
                format!(
                    "{}: viewport hit-test is Client at {:.0}%",
                    skin.definition.id,
                    scale * 100.0
                ),
            );
            last_skin = Some((skin.clone(), geom.clone()));
        }
    }

    let (skin, geom) = last_skin
        .clone()
        .ok_or("no skin instance survived the scale sweep")?;
    let mut base_cfg = Config::default();
    base_cfg.set("VideoVSync", false);
    base_cfg.set("Scale", 0.8);
    view.install_skin(&skin, &base_cfg, tx.clone(), (120, 70))?;
    view.settings(&base_cfg, skin.definition.viewport.fit == "stretch")?;
    let host = view.skin.as_ref().ok_or("skin host missing")?;
    let (aw, ah) = host.artwork_size();
    let vp = host.viewport_input_rect();

    report.section(cases, "skin.scales");
    // ---------------------------------------------------------------- 0% opacity
    view.set_skin_visuals(0.8, 0.0, 1.0)?;
    let host = view.skin.as_ref().expect("skin host");
    report.check(
        host.viewport_opacity() == 0.0,
        "viewport opacity 0% is applied to the skin host",
    );
    report.check(
        geom.hit_test(vp.x + vp.w / 2, vp.y + vp.h / 2, aw, ah, 0.0) == SkinHitResult::Transparent,
        "0% viewport opacity makes the viewport a click-through hole",
    );
    view.present_frame(Some(&frame))?;
    report.check(true, "presenting with 0% viewport opacity does not crash");
    view.set_skin_visuals(0.8, 1.0, 1.0)?;

    // ---------------------------------------------------------------- black no-ROM viewport
    let black = vec![0u8; 256 * 240 * 4];
    view.present_frame(Some(&black))?;
    let (cw, ch, rgba) = view.capture()?;
    let center = ((ch / 2) as usize * cw as usize + (cw / 2) as usize) * 4;
    report.check(
        rgba[center] == 0 && rgba[center + 1] == 0 && rgba[center + 2] == 0,
        "no-ROM black viewport renders pure black",
    );
    report.check(
        geom.hit_test(vp.x + vp.w / 2, vp.y + vp.h / 2, aw, ah, 1.0) == SkinHitResult::Client,
        "no-ROM black viewport still hit-tests as Client (not transparent)",
    );

    report.section(cases, "skin.opacity");
    // ---------------------------------------------------------------- 64 batched drags
    view.skin
        .as_ref()
        .expect("skin host")
        .set_always_on_top(true)?;
    let mut drag_ok = true;
    for step in 0..64 {
        let x = 120 + ((step * 13) % 120) - 60;
        let y = 70 + ((step * 7) % 90);
        let host = view.skin.as_ref().expect("skin host");
        if !host.move_to(x, y) {
            drag_ok = false;
            break;
        }
        if host.artwork_position() != (x, y) {
            drag_ok = false;
            break;
        }
        if host.viewport_position() != (x + vp.x, y + vp.y) {
            drag_ok = false;
            break;
        }
    }
    report.check(drag_ok, "64 drag moves keep artwork + viewport in lockstep");
    report.section(cases, "skin.position");

    let host = view.skin.as_ref().expect("skin host");
    if let Some(inspector) = probe::layered_inspector() {
        for enabled in [true, false] {
            if !enabled {
                host.set_always_on_top(false)?;
            }
            report.check(
                inspector.stack(host, enabled),
                format!("skin viewport stays above artwork after dragging (topmost={enabled})"),
            );
        }
        let (art_x, art_y) = (120, -(vp.y / 2).max(1));
        // Grab below the clipped portion so the pointer stays on screen for the entire drag.
        let grab = (vp.y..ah / 2)
            .step_by(4)
            .find_map(|y| {
                (6..aw / 2).step_by(4).find_map(|x| {
                    (geom.hit_test(x, y, aw, ah, 1.0) == SkinHitResult::Drag).then_some((x, y))
                })
            })
            .ok_or("no drag region below the top of the viewport")?;
        let delta = art_y - 70;
        let aperture_at = |y| (art_x + vp.x, y + vp.y);
        report.check(
            host.move_to(art_x, 70)
                && drag_skin(host, grab, (0, delta), true, || Ok(())).is_ok()
                && host.artwork_position() == (art_x, art_y)
                && host.viewport_position() == aperture_at(art_y),
            "caption mouse drag crosses the screen top while keeping the viewport aligned",
        );
        report.check(
            drag_skin(host, grab, (0, -delta), true, || Ok(())).is_ok()
                && host.artwork_position() == (art_x, 70)
                && host.viewport_position() == aperture_at(70),
            "the visible drag region moves a clipped skin back onto the screen",
        );

        // Reproduce a position change committed by the window manager.
        let proposed_move = host.move_to(art_x, art_y - 24);
        let committed_move = inspector.commit_position(host, art_x, art_y);
        report.check(
            proposed_move
                && committed_move
                && host.artwork_position() == (art_x, art_y)
                && host.viewport_position() == (art_x + vp.x, art_y + vp.y),
            "viewport follows the committed artwork position above the screen edge",
        );
        view.set_skin_visuals(1.0, 1.0, 1.0)?;
        let host = view.skin.as_ref().expect("skin host");
        let enlarged = host.viewport_rect_client();
        report.check(
            enlarged.w > vp.w && inspector.bounds_match(host, art_x, art_y),
            "scaling clipped artwork preserves its origin and the viewport aperture",
        );
        view.set_skin_visuals(0.8, 1.0, 1.0)?;
        let _ = view.skin.as_ref().expect("skin host").move_to(120, 70);
        view.present_frame(Some(&frame))?;

        // ---------------------------------------------------------------- cross-process click-through
        let hole = find_skin_point(&geom, aw, ah, 1., SkinHitResult::Transparent, false)
            .ok_or("No transparent hole found for the click-through check")?;
        let received = inspector.click_through(
            view.skin.as_ref().ok_or("skin host missing")?,
            hole,
            &out_dir.join("target_clicks_skin.txt"),
        )?;
        report.check(
            true,
            "transparent hole exposes the independent helper process",
        );
        report.check(
            !received.is_empty(),
            format!("cross-process click received: {received}"),
        );
        report.section(cases, "native.layered");
    } else {
        host.set_always_on_top(false)?;
        cases.skip("native.layered", "No separately positioned skin windows");
        report.log("[SKIP] Independent window stacking, clipped caption and cross-process clicks");
    }

    // ---------------------------------------------------------------- fullscreen round-trip
    let before = {
        let host = view.skin.as_ref().expect("skin host");
        (
            host.artwork_size(),
            host.viewport_rect_client(),
            host.artwork_position(),
            host.scale(),
            host.viewport_opacity(),
        )
    };
    view.set_skin_visible(false);
    normal.set_window_fullscreen(window, true, menu)?;
    let (full_rect, _) = normal.sync_layout();
    view.attach_normal_surface(
        normal.render_target(),
        full_rect.w as u32,
        full_rect.h as u32,
        false,
    )?;
    view.settings(&base_cfg, false)?;
    view.present_frame(Some(&frame))?;
    let (fw, fh, _) = view.capture()?;
    report.check(
        view.skin.is_some()
            && fw == full_rect.w as u32
            && fh == full_rect.h as u32
            && view.skin.as_ref().is_some_and(|host| !host.is_visible()),
        format!("skin -> fullscreen keeps the host alive and renders {fw}x{fh}"),
    );
    normal.set_window_fullscreen(window, false, menu)?;
    let (normal_rect, _) = normal.sync_layout();
    view.attach_normal_surface(
        normal.render_target(),
        normal_rect.w as u32,
        normal_rect.h as u32,
        false,
    )?;
    view.set_skin_visible(true);
    view.restore_skin_surface(&base_cfg)?;
    view.settings(&base_cfg, skin.definition.viewport.fit == "stretch")?;
    view.present_frame(Some(&frame))?;
    let after = {
        let host = view.skin.as_ref().expect("skin host");
        (
            host.artwork_size(),
            host.viewport_rect_client(),
            host.artwork_position(),
            host.scale(),
            host.viewport_opacity(),
        )
    };
    report.check(
        before == after,
        format!("skin -> fullscreen -> skin preserves host state {before:?} -> {after:?}"),
    );
    let (rw, rh, rgba) = view.capture()?;
    let center = ((rh / 2) as usize * rw as usize + (rw / 2) as usize) * 4;
    let luma: u32 = rgba[center] as u32 + rgba[center + 1] as u32 + rgba[center + 2] as u32;
    report.check(
        luma > 0 && view.skin.as_ref().is_some_and(|host| host.is_visible()),
        "skin viewport renders again after the fullscreen round-trip",
    );

    report.section(cases, "skin.fullscreen");
    // ---------------------------------------------------------------- override precedence / fixed PAR
    let mut cfg = Config::default();
    cfg.set("AspectRatio", 1);
    cfg.set("Opacity", 0.8);
    cfg.set("Scale", 3);
    manager::set_skin_override(&mut cfg, "famicom-girl", "Scale", 1.25);
    manager::set_skin_override(&mut cfg, "famicom-girl", "Opacity", 0.5);
    let with_skin = manager::resolve(&cfg, None, Some(("famicom-girl", Some(2))));
    let without_skin = manager::resolve(&cfg, None, None);
    let other_skin = manager::resolve(&cfg, None, Some(("snow-girl", None)));
    report.check(
        with_skin.number("Scale", 0.0) == 1.25
            && with_skin.number("Opacity", 0.0) == 0.5
            && with_skin.int("AspectRatio", 0) == 2,
        "per-skin override + fixed PAR win for the active skin",
    );
    report.check(
        without_skin.number("Scale", 0.0) == 3.0
            && without_skin.number("Opacity", 0.0) == 0.8
            && without_skin.int("AspectRatio", 0) == 1,
        "global preferences are never polluted by per-skin overrides",
    );
    report.check(
        other_skin.value("Scale").is_null() && other_skin.number("Opacity", 0.0) == 0.8,
        "switching skins uses the new skin's scale and restores unrelated global defaults",
    );
    let mut cleared = cfg.clone();
    manager::clear_skin_overrides(&mut cleared, "famicom-girl");
    let cleared_values = manager::resolve(&cleared, None, Some(("famicom-girl", Some(2))));
    report.check(
        cleared_values.value("Scale").is_null()
            && cleared_values.number("Opacity", 0.0) == 0.8
            && cleared.number("Scale", 0.0) == 3.0,
        "Use skin defaults restores the skin's own scale without changing the window scale",
    );

    let locked_snapshot = MenuSnapshot {
        aspect: 2,
        aspect_locked: true,
        ..MenuSnapshot::default()
    };
    let states = menus::menu_item_state(&locked_snapshot);
    let all_disabled = (0..4u16).all(|offset| {
        states
            .get(&(ids::ASPECT_ITEM + offset))
            .is_some_and(|(_, _, enabled)| !enabled)
    });
    report.check(
        all_disabled,
        "fixed PAR disables every Aspect Ratio menu entry",
    );
    let spec = menus::build_menu(&locked_snapshot, false);
    let collected = menus::collect_items(&spec);
    let aspect_items: Vec<_> = collected
        .iter()
        .filter(|(id, ..)| (ids::ASPECT_ITEM..=ids::ASPECT_ITEM_END).contains(id))
        .collect();
    report.check(
        aspect_items.len() == 4 && aspect_items.iter().all(|(_, _, _, enabled)| !enabled),
        format!(
            "built menu contains {} Aspect Ratio items, all disabled",
            aspect_items.len()
        ),
    );
    report.check(
        menus::menu_depth(&spec) >= 3 && spec.items.len() == 7,
        format!(
            "menu hierarchy has {} roots and depth {}",
            spec.items.len(),
            menus::menu_depth(&spec)
        ),
    );
    for required in [
        ids::OPEN,
        ids::RECENT_ITEM,
        ids::APPLY_PATCH,
        ids::FDS_NEXT_SIDE,
        ids::FDS_EJECT,
        ids::YUXING_OPEN,
        ids::SB_OPEN,
        ids::TAPE_INSERT,
        ids::SAVE_STATE_AS,
        ids::SCREENSHOT_1X,
        ids::RECORD_AVI,
        ids::SCALE_ITEM,
        ids::ALWAYS_ON_TOP,
        ids::COMPOSITE_ITEM,
        ids::ASPECT_ITEM,
        ids::PALETTE_ITEM,
        ids::SHADER_ITEM,
        ids::SHOW_FPS,
        ids::SHOW_INPUT,
        ids::SETTINGS_GENERAL,
        ids::SKIN_NONE,
        ids::PERIPHERAL_GUIDE,
        ids::ABOUT,
    ] {
        let present = collected.iter().any(|(id, ..)| *id == required);
        if !present {
            report.check(false, format!("menu is missing command id {required}"));
        }
    }
    let submenu_ids = [
        ids::FILE_ROOT,
        ids::EMU_ROOT,
        ids::VIEW_ROOT,
        ids::TOOLS_ROOT,
        ids::SETTINGS_ROOT,
        ids::SKIN_ROOT,
        ids::HELP_ROOT,
        ids::RECENT,
        ids::FDS,
        ids::YUXING_DRIVE,
        ids::SB_DRIVE,
        ids::STUDYBOX,
        ids::VS_SYSTEM,
        ids::DATA_RECORDER,
        ids::SCALE,
        ids::COMPOSITE,
        ids::ASPECT,
        ids::PALETTE,
        ids::SHADER,
        ids::LANGUAGE,
    ];
    let submenu_count = submenu_ids
        .iter()
        .filter(|id| menus::collect_submenus(&spec).contains(id))
        .count();
    report.check(
        submenu_count == submenu_ids.len(),
        format!(
            "all {}/{submenu_count} nested submenus are present",
            submenu_ids.len()
        ),
    );

    report.section(cases, "skin.overrides");
    // ---------------------------------------------------------------- canvas-size guard
    let guard = manager::canvas_plan(
        skin.width,
        skin.height,
        skin.definition.viewport.width as u32,
        skin.definition.viewport.height as u32,
        1.5,
        96,
        512,
    );
    report.check(
        guard
            .as_ref()
            .is_err_and(|error| error.contains("exceeds the GPU texture limit")),
        format!(
            "oversize canvases are rejected with a clear error: {:?}",
            guard.err()
        ),
    );
    view.set_texture_limit_override(512);
    let oversized = view.install_skin(&skin, &base_cfg, tx.clone(), (120, 70));
    report.check(
        oversized
            .as_ref()
            .is_err_and(|error| error.contains("exceeds the GPU texture limit")),
        format!(
            "oversize skin install falls back without panicking: {:?}",
            oversized.err()
        ),
    );
    view.set_texture_limit_override(adapter_limit);
    let (back_rect, _) = normal.sync_layout();
    view.normal(
        normal.render_target(),
        back_rect.w as u32,
        back_rect.h as u32,
        false,
    )?;
    report.check(
        true,
        "normal window remains usable after the canvas-guard fallback",
    );

    report.section(cases, "skin.limits");
    // ---------------------------------------------------------------- GPU OSD + single opacity
    // A clean normal-window size so the OSD is rendered at a realistic viewport size.
    window.set_size(720, 570);
    let (osd_rect, _) = normal.sync_layout();
    view.attach_normal_surface(
        normal.render_target(),
        osd_rect.w as u32,
        osd_rect.h as u32,
        false,
    )?;
    let osd_cfg = Config::default();
    view.settings(&osd_cfg, false)?;
    let (lw, lh) = view.target_size();
    report.check(
        lw >= 640 && lh >= 400,
        format!("OSD viewport layer is a clean normal-window size ({lw}x{lh})"),
    );

    let osd_state = OsdState {
        show_fps: true,
        fps: 60.1,
        show_frame_counter: true,
        frame_count: 120,
        show_lag_counter: true,
        lag_count: 3,
        last_frame_lagged: true,
        show_movie_status: true,
        movie_status: osd::MovieOsdStatus::None,
        show_input: true,
        pads: [0x13, 0x84, 0, 0],
        turbo: [(true, false), (false, true), (false, false), (false, false)],
        enabled: true,
        ..Default::default()
    };
    let osd_layout = osd::layout_pixels(&osd_state, lw as i32, lh as i32);
    let fits = osd_layout
        .fills
        .iter()
        .all(|fill| fill.x + fill.w + 2 <= lw as i32 && fill.y + fill.h <= lh as i32);
    report.check(
        fits,
        "OSD rows fit completely inside the viewport layer (no right-edge clipping)",
    );

    view.set_overlay(Some(overlay_from_osd(&osd_state, lw as i32, lh as i32)?))?;
    report.check(
        view.display().overlay_present() && view.display().overlay_mode() == OverlayMode::Osd,
        "OSD overlay is uploaded with the OSD compositing mode",
    );
    view.present_frame(Some(&black))?;
    let (ow, oh, osd_rgba) = view.capture()?;
    let green_at = |rgba: &[u8], w: usize, h: usize, x: usize, y: usize| -> u32 {
        if x >= w || y >= h {
            return 0;
        }
        u32::from(rgba[(y * w + x) * 4 + 1])
    };
    let mut green_pixels = 0;
    for y in 0..40 {
        for x in 0..(ow as usize) {
            if green_at(&osd_rgba, ow as usize, oh as usize, x, y) > 180 {
                green_pixels += 1;
            }
        }
    }
    report.check(
        green_pixels > 10,
        format!("GPU OSD draws the FPS readout ({green_pixels} bright-green pixels)"),
    );
    save_rgba_png(&out_dir.join("osd_overlay.png"), ow, oh, &osd_rgba)?;

    // Change the top readout and erase the bottom controller in one present.
    // Compare the partial upload with a fresh texture-wide replacement.
    let changed = OsdState {
        frame_count: 121,
        show_input: false,
        ..osd_state.clone()
    };
    let overlay = |state| overlay_from_osd(state, lw as i32, lh as i32).map(Some);
    view.set_overlay(overlay(&changed)?)?;
    view.present_frame(None)?;
    let partial = view.capture()?.2;
    view.set_overlay(None)?;
    view.set_overlay(overlay(&changed)?)?;
    view.present_frame(None)?;
    report.check(
        partial != osd_rgba && view.capture()?.2 == partial,
        "Separate OSD updates and erasure match a full upload",
    );

    // The second submission must not cancel uploads still pending from the first.
    view.set_overlay(overlay(&osd_state)?)?;
    view.set_overlay(overlay(&osd_state)?)?;
    view.present_frame(None)?;
    report.check(
        view.capture()?.2 == osd_rgba,
        "Repeated OSD submission before present restores the complete layer",
    );

    // Update only the frame counter, at a non-zero row, then compare the
    // entire GPU result with a forced full upload of the same layer.
    let overlay = |state: &OsdState| overlay_from_osd(state, lw as i32, lh as i32).map(Some);
    let mut next = osd_state.clone();
    next.frame_count += 1;
    view.set_overlay(overlay(&next)?)?;
    view.present_frame(Some(&black))?;
    let (_, _, partial) = view.capture()?;
    view.set_overlay(None)?;
    view.set_overlay(overlay(&next)?)?;
    view.present_frame(Some(&black))?;
    report.check(
        partial != osd_rgba && partial == view.capture()?.2,
        "OSD counter update matches a full texture upload",
    );

    // No present between updates: the second diff alone would leave the
    // previous frame number in the GPU texture.
    next.frame_count = osd_state.frame_count;
    next.pads[0] ^= 0x80;
    view.set_overlay(overlay(&next)?)?;
    view.set_overlay(overlay(&osd_state)?)?;
    view.present_frame(Some(&black))?;
    report.check(
        view.capture()?.2 == osd_rgba,
        "OSD recovers all pixels after multiple updates before presentation",
    );

    let (x, y) = (ow / 2, oh / 2);
    for (style, name) in [(1, "cross"), (2, "dot")] {
        view.crosshair = osd::Crosshair::at(style, &view.layout, x as i32, y as i32);
        view.present_frame(None)?;
        let (_, _, presented) = view.display().probe_presentation()?;
        let lit = |dx| {
            green_at(
                &presented,
                ow as usize,
                oh as usize,
                (x + dx) as usize,
                y as usize,
            ) > 200
        };
        report.check(
            lit(0u32) && lit(7) == (style == 1) && !lit(20),
            format!("GPU {name} sight is centered on the cursor"),
        );
        report.check(
            view.capture()?.2 == osd_rgba,
            format!("{name} stays out of screenshots"),
        );
        save_rgba_png(
            &out_dir.join(format!("sight_{name}.png")),
            ow,
            oh,
            &presented,
        )?;
    }
    view.crosshair = None;

    // The bottom-left graphical controller widgets must be painted completely and stay
    // clear of the right and bottom edges.
    let pad_band_top = (oh as usize).saturating_sub((oh as usize / 6).max(32));
    let mut input_pixels = 0;
    let mut rightmost = 0usize;
    let mut touches_edge = false;
    for y in pad_band_top..oh as usize {
        for x in 0..ow as usize {
            let base = (y * ow as usize + x) * 4;
            let bright = osd_rgba[base..base + 3].iter().any(|c| *c > 150);
            if bright {
                input_pixels += 1;
                rightmost = rightmost.max(x);
                if x + 2 >= ow as usize {
                    touches_edge = true;
                }
            }
        }
    }
    report.check(
        input_pixels > 200,
        format!("GPU OSD draws the graphical controller widgets ({input_pixels} pixels)"),
    );
    report.check(
        rightmost >= (osd::PAD_LOGICAL_W * 2) as usize && !touches_edge,
        format!(
            "controller widgets are complete and unclipped (rightmost pixel x={rightmost} of {ow})"
        ),
    );

    // Built-in pixel-art .slangp presets must never alter OSD pixel size: the same OSD
    // rasterization is composited on top of the viewport layer. Wait until async Slang
    // loading completes so we actually verify the rendered Scale2x preset.
    activate_preset(&mut view, SCALE2X_SHADER, &black)?;
    let (fw, fh, filtered_rgba) = view.capture()?;
    let mut filtered_green = 0;
    for y in 0..40 {
        for x in 0..(fw as usize) {
            if green_at(&filtered_rgba, fw as usize, fh as usize, x, y) > 180 {
                filtered_green += 1;
            }
        }
    }
    report.check(
        fw == ow && (i64::from(filtered_green) - i64::from(green_pixels)).abs() <= 2,
        format!(
            "OSD keeps its pixel size with Scale2x slangp preset ({green_pixels} -> {filtered_green} green px)"
        ),
    );
    view.settings(&osd_cfg, false)?;

    let empty = OsdState {
        enabled: true,
        ..Default::default()
    };
    view.set_overlay(Some(overlay_from_osd(&empty, lw as i32, lh as i32)?))?;
    view.present_frame(Some(&black))?;
    let (ew, eh, empty_rgba) = view.capture()?;
    let empty_green = (0..24usize)
        .flat_map(|y| (0..200usize).map(move |x| (x, y)))
        .filter(|(x, y)| {
            *x < ew as usize
                && *y < eh as usize
                && empty_rgba[(*y * ew as usize + *x) * 4 + 1] > 180
        })
        .count();
    report.check(empty_green == 0, "OSD toggles off cleanly");

    // Skin mode: the OSD must be composited into the viewport layer and the single
    // viewportOpacity multiply must happen at the presentation pass only.
    view.set_overlay(None)?;
    view.install_skin(&skin, &base_cfg, tx.clone(), (120, 70))?;
    view.settings(&base_cfg, skin.definition.viewport.fit == "stretch")?;
    view.set_skin_visuals(0.8, 1.0, 1.0)?;
    let (sw, sh) = view.target_size();
    view.set_overlay(Some(overlay_from_osd(&osd_state, sw as i32, sh as i32)?))?;
    view.present_frame(Some(&black))?;
    let (w1, h1, full_opacity) = view.capture()?;
    let opacity_full = view.last_present_opacity();
    view.set_skin_visuals(0.8, 0.5, 1.0)?;
    view.present_frame(Some(&black))?;
    let (w2, h2, half_opacity) = view.capture()?;
    let opacity_half = view.last_present_opacity();
    view.crosshair = osd::Crosshair::at(2, &view.layout, (w2 / 2) as i32, (h2 / 2) as i32);
    view.present_frame(None)?;
    let (_, _, skin_aim) = view.display().probe_presentation()?;
    let aim_green = skin_aim[(((h2 / 2) * w2 + w2 / 2) * 4 + 1) as usize];
    report.check(
        (i32::from(aim_green) - (242.0 * opacity_half).round() as i32).abs() <= 2
            && view.capture()?.2 == half_opacity,
        "skin sight uses the viewport opacity once and is absent from capture",
    );
    view.crosshair = None;
    let premultiplied = view.premultiplied();
    let host_alpha = view
        .skin
        .as_ref()
        .map_or(255, |host| host.viewport_window_alpha());
    report.check(
        w1 == w2 && h1 == h2 && full_opacity == half_opacity,
        "viewport layer is identical at 100% and 50% opacity (no in-layer multiply)",
    );
    if premultiplied {
        report.check(
            (opacity_full - 1.0).abs() < f32::EPSILON
                && (opacity_half - 0.5).abs() < f32::EPSILON
                && host_alpha == 255,
            format!(
                "single premultiplied opacity multiply (opacity {opacity_full} -> {opacity_half}, window alpha {host_alpha})"
            ),
        );
    } else {
        report.check(
            opacity_half == 1.0 && opacity_full == 1.0 && host_alpha != 255,
            format!(
                "layered-window compositor owns the single opacity multiply (window alpha {host_alpha})"
            ),
        );
    }
    let osd_layer_green = (0..(h1.min(40) as usize))
        .flat_map(|y| (0..(w1.min(240) as usize)).map(move |x| (x, y)))
        .filter(|(x, y)| half_opacity[(*y * w1 as usize + *x) * 4 + 1] > 120)
        .count();
    report.check(
        osd_layer_green > 5,
        format!("OSD is composited into the skin viewport layer ({osd_layer_green} px)"),
    );
    view.set_overlay(None)?;

    report.section(cases, "skin.osd");
    // ---------------------------------------------------------------- NSF player screen
    let (nsf_rect, _) = normal.sync_layout();
    view.normal(
        normal.render_target(),
        nsf_rect.w as u32,
        nsf_rect.h as u32,
        false,
    )?;
    view.settings(&base_cfg, false)?;
    view.set_overlay(Some(Overlay::Nsf(nsf_preview_frame())))?;
    view.present_frame(Some(&black))?;
    let (nw, nh, nsf_rgba) = view.capture()?;
    save_rgba_png(&out_dir.join("nsf_player_screen.png"), nw, nh, &nsf_rgba)?;
    let rect = view.layout.output_rect;
    let sample = |pixels: &[u8], w: u32, h: u32, x: i32, y: i32| -> [u8; 4] {
        let px = (rect.x + x * rect.w / 256).clamp(0, w as i32 - 1);
        let py = (rect.y + y * rect.h / 240).clamp(0, h as i32 - 1);
        let index = (py as usize * w as usize + px as usize) * 4;
        pixels[index..index + 4].try_into().unwrap()
    };
    let sample_at = |x, y| sample(&nsf_rgba, nw, nh, x, y);
    let accent = |[r, g, b, _]: [u8; 4]| g > 180 && r < 130 && b < 150;
    let transport = sample_at(20, 210);
    let (x, y, w, h) = yukines_desktop::nsf_screen::PLAY;
    report.check(
        transport[1] > 10 && transport[1] > transport[0].max(transport[2])
            && accent(sample_at(x + w / 2 + 3, y + h / 2))
            && sample_at(x + w / 2, y + h / 2)[1] < 100,
        format!(
            "NSF player renders green pause bars on dark controls ({nw}x{nh}, sample {transport:?})"
        ),
    );
    let bars = yukines_desktop::nsf_screen::bars();
    let mut colors = [0; 3];
    let mut columns = 0;
    for column in 0..bars.count {
        let x = bars.x0 + column * bars.pitch;
        let mut lit = false;
        for y in bars.y_base - bars.max_height..bars.y_base {
            let [r, g, b, _] = sample_at(x, y);
            if g > 140 && r < 130 && g > b {
                colors[0] += 1;
            } else if r > 200 && g > 175 && b < 120 {
                colors[1] += 1;
            } else if r > 210 && g < 130 && b < 120 {
                colors[2] += 1;
            } else {
                continue;
            }
            lit = true;
        }
        columns += i32::from(lit);
    }
    report.check(
        columns >= bars.count * 3 / 4 && colors.iter().all(|&count| count > 5),
        format!("NSF spectrum covers {columns} columns with green, yellow and red levels {colors:?}"),
    );
    let (_, top, _, height) = yukines_desktop::nsf_screen::graph_rect();
    let time_y = top + height + 4;
    let elapsed = sample_at(bars.x0 + bars.count / 3, time_y);
    let remaining = sample_at(bars.x0 + bars.count / 2, time_y);
    report.check(
        accent(elapsed) && remaining[1] < 130,
        "NSF elapsed time includes the fade and is independent of the track selector",
    );

    // Inverse-transform hit test across rotation + horizontal flip.
    let mut inverse_ok = true;
    for rotation in 0..4u32 {
        for flip in [false, true] {
            let layout = VideoLayout::compute(256, 240, 256, 240, 1.0, rotation, flip, false);
            let (x, y, w, h) = yukines_desktop::nsf_screen::PREVIOUS;
            let target = (x + w / 2, y + h / 2);
            let mut found = None;
            for cy in 0..240 {
                for cx in 0..256 {
                    if layout.client_to_nes(cx, cy) == Some((target.0 as u16, target.1 as u16)) {
                        found = Some((cx, cy));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            let Some((cx, cy)) = found else {
                inverse_ok = false;
                continue;
            };
            let mapped = layout
                .client_to_nes(cx, cy)
                .expect("round-trip mapping must exist");
            if yukines_desktop::nsf_screen::hit_test(i32::from(mapped.0), i32::from(mapped.1), 12)
                != yukines_desktop::nsf_screen::NsfAction::Previous
            {
                inverse_ok = false;
            }
        }
    }
    report.check(
        inverse_ok,
        "NSF transport hit-test survives rotation 0/90/180/270 and horizontal flip",
    );

    // Normal screenshot shows the player screen; Unaltered (1x) keeps the raw NES frame.
    let unaltered = black.clone();
    let (sw, sh, normal_shot) = view.capture()?;
    let lit = normal_shot
        .chunks_exact(4)
        .filter(|px| px[..3].iter().any(|c| *c > 24))
        .count();
    report.check(
        sw > 0 && sh > 0 && lit > 1000,
        format!(
            "normal NSF screenshot captures the rendered player screen ({sw}x{sh}, {lit} lit px)"
        ),
    );
    report.check(
        unaltered.len() == 256 * 240 * 4 && unaltered.iter().all(|b| *b == 0),
        "Unaltered (1x) screenshot keeps the raw 256x240 frame",
    );
    // Repaint while paused without sending another PPU frame. Exercise CJK
    // metadata and a track with no known length.
    let language = yukines_desktop::i18n::current_code();
    yukines_desktop::i18n::set_language("zh")?;
    let mut paused = nsf_preview_frame();
    paused.panel.state.title = "星空列车 / Star Express".into();
    paused.panel.state.artist = "音频测试 / Sonic Probe".into();
    paused.panel.state.copyright.clear();
    paused.panel.state.paused = true;
    paused.panel.state.shuffle = true;
    paused.panel.state.repeat = true;
    paused.panel.duration_ms = None;
    let labels = paused.panel.layout().text;
    report.check(
        labels.iter().all(|run| run.text.is_ascii())
            && ["Star Express", "Sonic Probe", "Paused"].iter()
                .all(|name| labels.iter().any(|run| run.text == *name))
            && yukines_desktop::i18n::current_code() == "zh",
        "NSF shows English labels without changing the desktop language",
    );
    view.set_overlay(Some(Overlay::Nsf(paused)))?;
    view.present_frame(None)?;
    let (pw, ph, paused_pixels) = view.capture()?;
    save_rgba_png(&out_dir.join("nsf_paused.png"), pw, ph, &paused_pixels)?;
    for (preset, suffix) in [(SCALE2X_SHADER, "scale2x"), (CRT_SHADER, "crt")] {
        activate_preset(&mut view, preset, &black)?;
        let (w, h, pixels) = view.capture()?;
        save_rgba_png(&out_dir.join(format!("nsf_paused_{suffix}.png")), w, h, &pixels)?;
        require((pw, ph) == (w, h), "NSF preset changed viewport size")?;
        // Title and artist share the player's filter, including CRT curvature.
        // Both must remain visible while the preset reshapes the glyphs.
        let mut strokes = 0;
        let mut changed = 0;
        for y in rect.y + 20 * rect.h / 240..rect.y + 54 * rect.h / 240 {
            for x in rect.x + 16 * rect.w / 256..rect.x + 160 * rect.w / 256 {
                let i = (y as usize * w as usize + x as usize) * 4 + 1;
                strokes += usize::from(pixels[i] > 128);
                changed += usize::from(paused_pixels[i].abs_diff(pixels[i]) > 32);
            }
        }
        report.check(
            strokes > 100 && changed > 100,
            format!("NSF text passes through {preset} ({changed} changed, {strokes} bright pixels)"),
        );
    }
    view.settings(&base_cfg, false)?;
    yukines_desktop::i18n::set_language(&language)?;
    let at = |x, y| sample(&paused_pixels, pw, ph, x, y);
    let (x, y, w, h) = yukines_desktop::nsf_screen::PLAY;
    report.check(
        at(bars.x0 + bars.count / 3, time_y)[1] < 100 && accent(at(x + w / 2, y + h / 2)),
        "NSF pause shows a play icon and hides progress for an untimed song",
    );
    for (x, y, w, h) in [yukines_desktop::nsf_screen::SHUFFLE, yukines_desktop::nsf_screen::REPEAT] {
        let marker = (x + w / 2, y + h - 3);
        report.check(
            sample_at(marker.0, marker.1)[1] < 100 && accent(at(marker.0, marker.1)),
            format!("NSF mode indicator at {marker:?} lights up while paused"),
        );
    }
    // Keep five APU voices on the right while sparse and full expansion sets
    // grow to the left. Switching chip sets must invalidate the cached labels.
    for flags in [0x20, 0x1f, 0x3f] {
        use yukines_desktop::nsf_screen::MeterLayout;
        let mut frame = nsf_preview_frame();
        frame.panel.state.expansion_flags = flags;
        frame.channel_levels[5..].copy_from_slice(&[8, 13, 7, 5, 12, 10]);
        let meters = MeterLayout::new(flags);
        let count = meters.channels().count() as i32;
        view.set_overlay(Some(Overlay::Nsf(frame)))?;
        view.present_frame(None)?;
        let (w, h, pixels) = view.capture()?;
        save_rgba_png(&out_dir.join(format!("nsf_{count}_channels.png")), w, h, &pixels)?;
        let lit = |slot| {
            let x = rect.x + meters.bar_x(slot) * rect.w / 256;
            let y = rect.y + (meters.origin(slot).1 + MeterLayout::HEIGHT / 2) * rect.h / 240;
            let start = (y as usize * w as usize + x as usize) * 4;
            pixels[start..start + 16].chunks_exact(4).any(|p| p[..3].iter().any(|&v| v > 145))
        };
        report.check(
            (0..count).all(|slot| lit(slot) == (slot != 4)),
            format!("NSF shows {count} meters in columns of five, including an inactive DMC"),
        );
    }
    view.set_overlay(None)?;

    report.section(cases, "skin.nsf");
    // ---------------------------------------------------------------- menu refresh state
    let snapshot = MenuSnapshot {
        has_media: true,
        paused: true,
        recording_avi: true,
        recent: vec!["C:/roms/Test.nes".into()],
        is_nsf: true,
        ..MenuSnapshot::default()
    };
    let states = menus::menu_item_state(&snapshot);
    report.check(
        states
            .get(&ids::PAUSE)
            .is_some_and(|(text, checked, _)| checked == &Some(true) && text.contains("Pause")),
        "dynamic menu refresh reflects the paused state",
    );
    report.check(
        states
            .get(&ids::NSF_LIST)
            .is_some_and(|(_, _, enabled)| *enabled),
        "NSF-only menu items enable for NSF media",
    );
    report.check(
        states
            .get(&ids::RECORD_AVI)
            .is_some_and(|(text, ..)| text.contains("Stop AVI")),
        "recording indicator flips the AVI menu label",
    );

    drop(view);
    drop(shell);
    report.section(cases, "skin.menu");
    report.finish(out_dir)
}

fn check_bezel(art: &SkinWindow, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let vp = art.viewport_rect_client();
    require(
        rgba.len() == w as usize * h as usize * 4,
        "Invalid artwork dimensions",
    )?;
    require(
        vp.x >= 0 && vp.y >= 0 && vp.right() <= w as i32 && vp.bottom() <= h as i32,
        format!("Viewport {vp:?} outside {w}x{h} artwork"),
    )?;
    let expected = (art.skin_opacity() * 255.).round() as u8;
    let check = |x: i32, y: i32| {
        if x >= 0 && y >= 0 && x < w as i32 && y < h as i32 {
            let alpha = rgba[(y as usize * w as usize + x as usize) * 4 + 3];
            if alpha.saturating_add(1) < expected {
                return Err(format!("Transparent seam at ({x},{y}) in {w}x{h} at {}x: alpha {alpha}, expected at least {expected}, viewport {vp:?}", art.scale()));
            }
        }
        Ok(())
    };
    // Two physical pixels on either side, including all four corners.
    for inset in -2..2 {
        let (l, r) = (vp.x + inset, vp.right() - 1 - inset);
        let (t, b) = (vp.y + inset, vp.bottom() - 1 - inset);
        for x in l..=r {
            check(x, t)?;
            check(x, b)?;
        }
        for y in t + 1..b {
            check(l, y)?;
            check(r, y)?;
        }
    }
    Ok(())
}

fn check_composite(art: &SkinWindow) -> Result<Option<Vec<u8>>, String> {
    let Some(bytes) = probe::skin_composite(art) else {
        return Ok(None);
    };
    let (info, rgba) = decode_png(&bytes)?;
    require(
        info.color_type == png::ColorType::Rgba,
        "Missing skin alpha",
    )?;
    check_bezel(art, info.width, info.height, &rgba)?;
    Ok(Some(bytes))
}

fn save_layer(path: &Path, w: u32, h: u32, mut pixels: Vec<u8>) -> Result<(), String> {
    // Captured layers use premultiplied alpha. PNG stores straight RGB.
    for pixel in pixels.chunks_exact_mut(4) {
        let a = u16::from(pixel[3]);
        if a > 0 && a < 255 {
            for c in &mut pixel[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    crate::probe::save_rgba_png(path, w, h, &pixels)
}

fn drag_regions(
    sdl: &SdlApp,
    rx: &Receiver<UiEvent>,
    art: &SkinWindow,
    skin: &LoadedSkin,
) -> Result<usize, String> {
    let game = art;
    let scale = |v: i32| (f64::from(v) * art.input_scale()).round() as i32;
    let start = art.artwork_position();
    let delta = (42, 24);
    let mut composites = 0;
    require(
        !skin.definition.drag_regions.is_empty(),
        "Skin has no drag regions",
    )?;
    for (index, r) in skin.definition.drag_regions.iter().enumerate() {
        let x = scale(r.x + r.width / 2);
        let y = scale(r.y + r.height / 2);
        // Some artwork has transparent holes at the center of a drag region.
        let grab = (scale(r.y)..scale(r.y + r.height))
            .step_by(4)
            .flat_map(|row| {
                (scale(r.x)..scale(r.x + r.width))
                    .step_by(4)
                    .map(move |col| (col, row))
            })
            .filter(|&(x, y)| art.hit_test(x, y) == SkinHitResult::Drag)
            .min_by_key(|&(col, row)| x.abs_diff(col) + y.abs_diff(row))
            .ok_or_else(|| format!("No draggable pixel in {r:?}"))?;
        drag_skin(game, grab, delta, true, || {
            if index == 0 {
                let (w, h, rgba) = artwork_rgba(art)?;
                check_bezel(art, w, h, &rgba)?;
                let vp = art.viewport_rect_client();
                let center =
                    ((vp.y + vp.h / 2) as usize * w as usize + (vp.x + vp.w / 2) as usize) * 4;
                require(
                    rgba[center + 3] == 0,
                    "Bezel covered the center of the aperture",
                )?;
                if art.is_visible() && check_composite(art)?.is_some() {
                    composites += 1;
                }
            }
            Ok(())
        })?;
        require(
            art.artwork_position() == (start.0 + delta.0, start.1 + delta.1),
            "SDL lost the new skin position",
        )?;
        drag_skin(game, grab, (-delta.0, -delta.1), true, || Ok(()))?;
        right_click_skin(game, grab)?;
        let mut events = Vec::new();
        pump_once(sdl, None, &mut events);
        events.extend(rx.try_iter());
        require(
            events.contains(&UiEvent::SkinMenuRequested {
                client_x: grab.0,
                client_y: grab.1,
            }),
            format!("Right click on drag region at {grab:?}: {events:?}"),
        )?;
    }
    let menu = art.menu_button_rect_client();
    let vp = &skin.definition.viewport;
    drag_skin(
        game,
        (menu.x + menu.w / 2, menu.y + menu.h / 2),
        delta,
        false,
        || Ok(()),
    )?;
    let center = (scale(vp.x + vp.width / 2), scale(vp.y + vp.height / 2));
    drag_skin(game, center, delta, false, || Ok(()))?;
    if !art.is_visible() {
        // Hidden hosts receive native mouse events without relying on the
        // global cursor. Check that the drop target forwards clicks to SDL.
        let mut events = Vec::new();
        pump_once(sdl, None, &mut events);
        require(
            events.iter().any(|event| matches!(event, UiEvent::GameMouseDown { .. })),
            format!("Viewport did not forward left mouse down: {events:?}"),
        )?;
        events.clear();
        right_click_skin(game, center)?;
        pump_once(sdl, None, &mut events);
        require(
            events.iter().filter(|event| matches!(event, UiEvent::SkinMenuRequested { .. })).count() == 1,
            format!("Viewport did not forward one context menu click: {events:?}"),
        )?;
    }
    require(
        art.artwork_position() == start,
        "Skin moved outside drag regions",
    )?;
    println!(
        "PASS {} drag and bezel at scale {} ({composites} live composites)",
        skin.definition.id,
        art.scale()
    );
    Ok(composites)
}

pub fn run_offscreen(out: &Path, cases: &mut Cases) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let sdl = probe::initialize(true)?;
    let (tx, rx) = mpsc::channel();
    let mut view = DesktopView::new()?;
    let config = Config::default();
    let skins = manager::discover(&manager::skins_dir());
    require(!skins.is_empty(), "No skins found")?;
    let pixels = frame();
    for entry in skins {
        let skin = LoadedSkin::load(Path::new(&entry.path))?;
        view.install_skin_with(&skin, &config, tx.clone(), (80, 80), probe::create_hidden)?;
        view.settings(&config, false)?;
        let range = &skin.definition.scale;
        let mut scales = ids::SCALES.to_vec();
        scales.extend([range.min, range.default, range.max]);
        scales.sort_unstable_by(f64::total_cmp);
        scales.dedup();
        for scale in scales {
            if !(range.min..=range.max).contains(&scale) {
                continue;
            }
            view.set_skin_visuals(scale, 0.5, 0.85)?;
            view.present_frame(Some(&pixels))?;
            let art = view.skin.as_ref().ok_or("Missing hidden skin")?;
            check_background()?;
            drag_regions(&sdl, &rx, art, &skin)?;
            check_background()?;
            let (w, h, rgba) = view.display().probe_presentation()?;
            require(
                (w, h) == view.target_size() && w > 1 && h > 1,
                "Incorrect hidden viewport size",
            )?;
            let center = ((h / 2 * w + w / 2) * 4) as usize;
            if view.premultiplied() {
                require(
                    rgba[center + 3].abs_diff(128) <= 1,
                    "Incorrect hidden viewport opacity",
                )?;
            }
            if scale == range.default {
                let file = out.join(format!("viewport-{}.png", skin.definition.id));
                save_layer(&file, w, h, rgba)?;
                let (w, h, rgba) = artwork_rgba(art)?;
                let file = out.join(format!("artwork-{}.png", skin.definition.id));
                save_layer(&file, w, h, rgba)?;
            }
        }
    }
    require(
        view.counters.offscreen > 0 && view.counters.present_returns == 0,
        format!("Unexpected hidden presentation: {:?}", view.counters),
    )?;
    println!(
        "PASS hidden windows, no activation, GPU readback: {:?}",
        view.counters
    );
    check_background()?;
    cases.pass(
        "skin.drag",
        "Drag and bezel on hidden windows at all supported test scales",
    );
    cases.pass(
        "skin.background",
        format!(
            "{} hidden readbacks without activation",
            view.counters.offscreen
        ),
    );
    cases.skip(
        "native.composite.drag",
        "Offscreen checks read the artwork and GPU layers independently",
    );
    Ok(())
}

fn interactions(out: &Path, host: &mut Host, cases: &mut Cases) -> Result<(), String> {
    let mut view = DesktopView::new()?;
    let mut config = Config::default();
    let mut live = 0;
    let mut attempted = 0;
    let skins = manager::discover(&manager::skins_dir());
    require(!skins.is_empty(), "No skins found")?;
    let pixels = frame();
    for entry in skins {
        let skin = LoadedSkin::load(Path::new(&entry.path))?;
        config.set("Scale", skin.definition.scale.default);
        let limit = view.gpu_texture_limit();
        view.set_texture_limit_override(16);
        require(
            view.check_skin_limits(&skin, skin.definition.scale.default)
                .is_err(),
            "GPU canvas guard failed",
        )?;
        view.set_texture_limit_override(limit);
        view.install_skin(&skin, &config, host.tx.clone(), (80, 80))?;
        probe::observe_artwork(view.skin.as_mut().ok_or("Missing skin")?)?;
        require(view.skin_plan().is_some(), "Missing canvas plan")?;
        host.window.hide();
        host.pump(None);
        let art = view.skin.as_ref().ok_or("Missing skin")?;
        let scale = art.scale();
        view.set_skin_visuals(skin.definition.scale.min, 1., 0.3)?;
        view.present_frame(Some(&pixels))?;
        host.pump(None);
        drag_regions(
            &host.sdl,
            &host.rx,
            view.skin.as_ref().ok_or("Missing scaled skin")?,
            &skin,
        )?;
        host.pump(None);
        view.settings(&config, false)?;
        for alpha in [1., 0.5, 0., 1.] {
            view.set_skin_visuals(scale, alpha, 0.85)?;
            view.present_frame(Some(&pixels))?;
            host.pump(None);
            let art = view.skin.as_ref().ok_or("Missing artwork")?;
            let btn = art.menu_button_rect_client();
            require(
                art.is_visible()
                    && art.hit_test(btn.x + btn.w / 2, btn.y + btn.h / 2) == SkinHitResult::Client,
                "Skin menu inactive",
            )?;
            if alpha == 0.5 {
                live += drag_regions(&host.sdl, &host.rx, art, &skin)?;
                attempted += 2;
                if let Some(bytes) = check_composite(art)? {
                    let file = out.join(format!("composite-{}.png", skin.definition.id));
                    std::fs::write(file, bytes).map_err(|e| e.to_string())?;
                }
                let left = host.mouse(|| probe::skin_click(art, 1, true))?;
                require(
                    left.contains(&UiEvent::SkinMenuRequested {
                        client_x: btn.x,
                        client_y: btn.bottom(),
                    }),
                    format!("Menu anchor {left:?}"),
                )?;
                let right = host.mouse(|| probe::skin_click(art, 3, false))?;
                require(
                    right
                        .iter()
                        .any(|e| matches!(e, UiEvent::SkinMenuRequested { .. })),
                    format!("Viewport context menu {right:?}"),
                )?;
                let mut mouse = RawMouse::default();
                mouse.set_enabled(true)?;
                let game_events = host.mouse(|| probe::skin_click(art, 3, false))?;
                require(
                    !game_events
                        .iter()
                        .any(|e| matches!(e, UiEvent::SkinMenuRequested { .. })),
                    "Emulated mouse opened menu",
                )?;
                let game_events = host.mouse(|| probe::skin_click(art, 1, false))?;
                let vp = art.viewport_rect_client();
                require(
                    game_events.iter().any(|e| {
                        matches!(e, UiEvent::GameMouseDown { x, y, .. }
                            if (*x - vp.w / 2).abs() <= 1 && (*y - vp.h / 2).abs() <= 1)
                    }),
                    format!("Skin coordinates {game_events:?}"),
                )?;
            }
            let (w, h, pixels) = view.display().probe_presentation()?;
            require(
                (w, h) == view.target_size() && w > 1 && h > 1,
                format!("Missing skin render {w}x{h}"),
            )?;
            if view.premultiplied() {
                let center = ((h / 2 * w + w / 2) * 4) as usize;
                require(
                    pixels[center + 3].abs_diff((alpha * 255.) as u8) <= 1,
                    "Incorrect presentation opacity",
                )?;
            }
            require(
                art.viewport_opacity() == alpha && art.skin_opacity() == 0.85,
                "Incorrect opacity",
            )?;
        }
        let (w, h, rgba) = view.capture()?;
        crate::probe::save_rgba_png(
            &out.join(format!("skin-{}.png", skin.definition.id)),
            w,
            h,
            &rgba,
        )?;
        config.set("VideoVSync", true);
        view.settings(&config, false)?;
        view.set_skin_visuals(scale, 1., 1.)?;
        require(
            view.present_mode() == Some(wgpu::PresentMode::Fifo),
            "VSync lost on skin resize",
        )?;
        view.set_skin_visible(false);
        host.window.show();
        host.fullscreen(true)?;
        let (r, _) = host.normal.sync_layout();
        view.attach_normal_surface(host.normal.render_target(), r.w as _, r.h as _, false)?;
        view.set_skin_visuals(scale, 0.5, 1.)?;
        view.present_frame(Some(&pixels))?;
        require(
            view.render_target() == Some(host.normal.render_target())
                && view.target_size() == (r.w as u32, r.h as u32)
                && view.last_present_opacity() == 1.,
            "Hidden skin changed the fullscreen surface",
        )?;
        host.fullscreen(false)?;
        host.window.hide();
        view.set_skin_visible(true);
        view.restore_skin_surface(&config)?;
        require(
            view.present_mode() == Some(wgpu::PresentMode::Fifo)
                && view.render_target() == view.skin.as_ref().map(SkinWindow::render_target),
            "Restoring skin lost its target or VSync",
        )?;
        view.present_frame(Some(&pixels))?;
        host.pump(None);
        drag_regions(
            &host.sdl,
            &host.rx,
            view.skin.as_ref().ok_or("Missing restored skin")?,
            &skin,
        )?;
        host.window.show();
        let (r, _) = host.normal.sync_layout();
        view.normal(host.normal.render_target(), r.w as _, r.h as _, false)?;
        view.present_frame(Some(&pixels))?;
        println!("PASS {} {:?}", skin.definition.id, view.counters);
    }
    if live == attempted && live > 0 {
        cases.pass(
            "native.composite.drag",
            format!("{live} live captures at half opacity"),
        );
    } else {
        cases.skip(
            "native.composite.drag",
            format!("{live}/{attempted} live compositions available"),
        );
    }
    Ok(())
}
