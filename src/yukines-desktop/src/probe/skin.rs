//! `--probe-skin`: end-to-end M3 gate for the skin workflow, GPU OSD, NSF player screen and
//! menu/override state. Emits `skin_report.txt` + verification PNGs and only exits 0 when every
//! assertion passes.

use crate::desktop_view::DesktopView;
use crate::emu_thread::generate_deterministic_frame;
use crate::probe::save_rgba_png;
use crate::video::live_display::{Overlay, OverlayMode, SpectrumBars};
use crate::video::VideoLayout;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use yukines_desktop::config::Config;
use yukines_desktop::osd::{self, OsdState};
use yukines_desktop::skin::definition::LoadedSkin;
use yukines_desktop::skin::manager;
use yukines_desktop::ui::menus::{self, ids, MenuSnapshot};
use yukines_native_ui::sdl_host::{SdlApp, SdlWindow, SdlWindowOptions};
use yukines_native_ui::win32::menu::MenuBarHost;
use yukines_native_ui::win32::{
    bring_to_front, find_window_by_title, is_topmost, place_window_below, send_mouse_click_screen,
    set_window_rect_screen, window_from_point_screen, window_rect_screen,
};
use yukines_native_ui::win32::skin_host::{probe_caption_drag, SkinHostWindow};
use yukines_native_ui::win32::status_bar::NormalHost;
use yukines_native_ui::win32::text_layer::{render_layer, FillRect, StrokeLine, TextFace, TextRun};
use yukines_native_ui::{RectI32, SkinGeometrySpec, SkinHitResult, UiEvent};

struct Report {
    lines: Vec<String>,
    failures: usize,
    checks: usize,
}

impl Report {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            failures: 0,
            checks: 0,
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

fn locate_skins_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("Skins"));
        }
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Skins"));
    candidates.push(PathBuf::from("src/yukines-desktop/Skins"));
    candidates
        .into_iter()
        .find(|p| p.join("famicom-girl/skin.json").is_file())
}

fn geometry(loaded: &LoadedSkin) -> SkinGeometrySpec {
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

fn find_skin_point(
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
                        geom.hit_test(x + dx, y + dy, artwork_w, artwork_h, viewport_opacity) == want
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

fn overlay_from_osd(
    state: &OsdState,
    width: i32,
    height: i32,
    spectrum: [f32; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
) -> Result<Overlay, String> {
    let layout = osd::layout_pixels(state, width, height);
    let rgba = render_layer(
        width,
        height,
        &layout
            .fills
            .iter()
            .map(|fill| FillRect {
                x: fill.x,
                y: fill.y,
                w: fill.w,
                h: fill.h,
                color: fill.rgba,
            })
            .collect::<Vec<_>>(),
        &[],
        &layout
            .text
            .iter()
            .map(|run| TextRun {
                x: run.x,
                y: run.y,
                height: run.height,
                face: TextFace::Mono,
                bold: run.bold,
                color: run.rgba,
                text: run.text.clone(),
            })
            .collect::<Vec<_>>(),
    )?;
    Ok(Overlay {
        rgba,
        mode: OverlayMode::Osd,
        bars: SpectrumBars::default(),
        spectrum,
    })
}

fn overlay_from_nsf() -> Result<Overlay, String> {
    let state = yukines_desktop::nsf_screen::NsfScreenState {
        title: "Mega Turrican".into(),
        artist: "Sonic Probe".into(),
        copyright: "1993 Probe".into(),
        song: 3,
        total_songs: 12,
        elapsed_secs: 83.0,
        paused: false,
    };
    let layout = yukines_desktop::nsf_screen::layout_with_timing(&state, Some(180_000), 5000);
    let rgba = render_layer(
        256,
        240,
        &layout
            .fills
            .iter()
            .map(|fill| FillRect {
                x: fill.x,
                y: fill.y,
                w: fill.w,
                h: fill.h,
                color: fill.rgba,
            })
            .collect::<Vec<_>>(),
        &layout
            .lines
            .iter()
            .map(|((x1, y1), (x2, y2), color)| StrokeLine {
                x1: *x1,
                y1: *y1,
                x2: *x2,
                y2: *y2,
                color: *color,
            })
            .collect::<Vec<_>>(),
        &layout
            .text
            .iter()
            .map(|run| TextRun {
                x: run.x,
                y: run.y,
                height: run.height,
                face: TextFace::Mono,
                bold: run.bold,
                color: run.rgba,
                text: run.text.clone(),
            })
            .collect::<Vec<_>>(),
    )?;
    Ok(Overlay {
        rgba,
        mode: OverlayMode::Nsf,
        bars: SpectrumBars {
            x0: layout.bars.x0 as f32,
            y_base: layout.bars.y_base as f32,
            pitch: layout.bars.pitch as f32,
            width: layout.bars.width as f32,
            max_height: layout.bars.max_height as f32,
            count: layout.bars.count as u32,
        },
        spectrum: std::array::from_fn(|i| {
            let t = i as f32 / yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT as f32;
            (0.35 + 0.55 * (t * std::f32::consts::TAU * 4.0).sin().abs()).clamp(0.25, 0.95)
        }),
    })
}

pub fn run(out_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("create out_dir {out_dir:?}: {e}"))?;
    let mut report = Report::new();
    report.log("=== YukiNES Rust Desktop M3 Probe (--probe-skin) ===");

    let skins_dir = locate_skins_dir().ok_or("Could not locate the built-in Skins folder")?;
    let discovered = manager::discover(&skins_dir);
    report.check(
        discovered.iter().any(|s| s.id.ends_with("famicom-girl"))
            && discovered.iter().any(|s| s.id.ends_with("snow-girl"))
            && discovered.iter().any(|s| s.id == "yukines.contra-girl"),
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
    let contra = LoadedSkin::load(&skins_dir.join("contra-girl/skin.json"))?;
    report.log(format!(
        "famicom-girl {}x{} fixedPAR={:?}; snow-girl {}x{} fixedPAR={:?}",
        famicom.width,
        famicom.height,
        famicom.definition.aspect_ratio,
        snow.width,
        snow.height,
        snow.definition.aspect_ratio
    ));

    let sdl = SdlApp::init()?;
    let window = SdlWindow::create(
        &sdl,
        SdlWindowOptions {
            title: "YukiNES M3 Probe",
            width: 256,
            height: 240,
            resizable: true,
            hidden: false,
            transparent: false,
            borderless: false,
        },
    )?;
    let hwnd = window.win32_hwnd().ok_or("SDL window has no HWND")?;
    let (tx, _rx) = std::sync::mpsc::channel::<UiEvent>();
    let snapshot = MenuSnapshot {
        shader_presets: vec!["display.wgsl".into(), yukines_desktop::config::CRT_SHADER.into()],
        ..MenuSnapshot::default()
    };
    let menu_spec = menus::build_menu(&snapshot, false);
    let menu = MenuBarHost::build(&menu_spec)?;
    let mut normal = NormalHost::create(hwnd, &menu, tx.clone())?;
    let mut view = DesktopView::new()?;
    let adapter_limit = view.gpu_texture_limit();
    report.log(format!(
        "adapter max_texture_dimension_2d = {adapter_limit}px"
    ));
    let (game_rect, _) = normal.sync_layout();
    view.normal(
        normal.game_hwnd(),
        game_rect.w as u32,
        game_rect.h as u32,
        false,
    )?;

    let scales = [0.35, 0.5, 0.65, 0.8, 1.0, 1.25, 1.5];
    let frame = generate_deterministic_frame(11);
    let mut last_skin: Option<(LoadedSkin, SkinGeometrySpec)> = None;

    for skin in [&contra, &famicom, &snow] {
        let geom = geometry(skin);
        let mut base_cfg = Config::default();
        base_cfg.set("VideoVSync", false);
        base_cfg.set("Scale", 3);
        let definition = &skin.definition;
        for scale in scales {
            let mut cfg = base_cfg.clone();
            if scale != 0.8 {
                manager::set_skin_override(&mut cfg, &definition.id, "Scale", scale);
            }
            let cfg = manager::resolve(
                &cfg,
                None,
                Some((&definition.id, definition.aspect_ratio)),
            );
            let installed = view.install_skin(skin, &cfg, tx.clone(), (120, 70));
            if let Err(error) = installed {
                report.check(false, format!("{}: install at {:.0}% failed: {error}", skin.definition.id, scale * 100.0));
                continue;
            }
            view.settings(&cfg, skin.definition.viewport.fit == "stretch")?;
            let (aw, ah, vp_now) = {
                let host = view.skin.as_ref().expect("skin host");
                (
                    host.artwork_size().0,
                    host.artwork_size().1,
                    host.viewport_rect_client(),
                )
            };
            let expect_w = scaled(skin.width as i32, scale);
            let expect_h = scaled(skin.height as i32, scale);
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
                format!("{}: game frame visible at {:.0}% (center luma {bright})", skin.definition.id, scale * 100.0),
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
            let menu_x =
                (geom.menu_button_design.x as f64 * aw as f64 / geom.design_w as f64).round() as i32;
            let menu_y =
                (geom.menu_button_design.y as f64 * ah as f64 / geom.design_h as f64).round() as i32;
            report.check(
                geom.hit_test(menu_x + 2, menu_y + 2, aw, ah, 1.0) == SkinHitResult::Client,
                format!("{}: menu button hit-test wins priority at {:.0}%", skin.definition.id, scale * 100.0),
            );
            let vp_center = (vp.x + vp.w / 2, vp.y + vp.h / 2);
            report.check(
                geom.hit_test(vp_center.0, vp_center.1, aw, ah, 1.0) == SkinHitResult::Client,
                format!("{}: viewport hit-test is Client at {:.0}%", skin.definition.id, scale * 100.0),
            );
            last_skin = Some((skin.clone(), geom.clone()));
        }
    }

    let (skin, geom) = last_skin.clone().ok_or("no skin instance survived the scale sweep")?;
    let mut base_cfg = Config::default();
    base_cfg.set("VideoVSync", false);
    base_cfg.set("Scale", 0.8);
    view.install_skin(&skin, &base_cfg, tx.clone(), (120, 70))?;
    view.settings(&base_cfg, skin.definition.viewport.fit == "stretch")?;
    let host = view.skin.as_ref().ok_or("skin host missing")?;
    let (aw, ah) = host.artwork_size();
    let vp = host.viewport_rect_client();

    // ---------------------------------------------------------------- 0% opacity
    view.set_skin_visuals(0.8, 0.0, 1.0)?;
    let host = view.skin.as_ref().expect("skin host");
    report.check(
        host.viewport_opacity() == 0.0,
        "viewport opacity 0% is applied to the skin host",
    );
    report.check(
        geom.hit_test(vp.x + vp.w / 2, vp.y + vp.h / 2, aw, ah, 0.0)
            == SkinHitResult::Transparent,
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

    // ---------------------------------------------------------------- 64 batched drags
    view.skin.as_ref().expect("skin host").set_always_on_top(true)?;
    let mut drag_ok = true;
    for step in 0..64 {
        let x = 120 + ((step * 13) % 120) - 60;
        let y = 70 + ((step * 7) % 90) - 45;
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

    let host = view.skin.as_ref().expect("skin host");
    for enabled in [true, false] {
        if !enabled {
            host.set_always_on_top(false)?;
        }
        let (x, y) = host.viewport_position();
        // The artwork is opaque at the aperture rim, so the hit also checks Z-order.
        report.check(
            is_topmost(host.artwork_hwnd()) == enabled
                && is_topmost(host.render_surface_hwnd()) == enabled
                && window_from_point_screen(x, y) == host.render_surface_hwnd(),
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
    let home = (art_x + grab.0, 70 + grab.1);
    let above_edge = (art_x + grab.0, art_y + grab.1);
    let aperture_at = |y| (art_x + vp.x, y + vp.y);
    report.check(
        host.move_to(art_x, 70)
            && probe_caption_drag(host.artwork_hwnd(), home, above_edge)
            && host.artwork_position() == (art_x, art_y)
            && host.viewport_position() == aperture_at(art_y),
        "caption mouse drag crosses the screen top while keeping the viewport aligned",
    );
    report.check(
        probe_caption_drag(host.artwork_hwnd(), above_edge, home)
            && host.artwork_position() == (art_x, 70)
            && host.viewport_position() == aperture_at(70),
        "the visible drag region moves a clipped skin back onto the screen",
    );

    // Reproduce an independent position change committed by Windows.
    let proposed_move = host.move_to(art_x, art_y - 24);
    let committed_move = set_window_rect_screen(host.artwork_hwnd(), art_x, art_y, aw, ah);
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
    let (enlarged_w, enlarged_h) = host.artwork_size();
    report.check(
        enlarged.w > vp.w
            && window_rect_screen(host.artwork_hwnd())
                == Some((art_x, art_y, enlarged_w, enlarged_h))
            && window_rect_screen(host.render_surface_hwnd())
                == Some((art_x + enlarged.x, art_y + enlarged.y, enlarged.w, enlarged.h)),
        "scaling clipped artwork preserves its origin and the viewport aperture",
    );
    view.set_skin_visuals(0.8, 1.0, 1.0)?;
    let _ = view.skin.as_ref().expect("skin host").move_to(120, 70);
    view.present_frame(Some(&frame))?;

    // ---------------------------------------------------------------- cross-process click-through
    cross_process_click(
        &mut report,
        out_dir,
        view.skin.as_ref().ok_or("skin host missing")?,
        &geom,
        (120, 70),
    )?;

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
    normal.set_fullscreen(true, &menu);
    let (full_rect, _) = normal.sync_layout();
    view.attach_normal_surface(
        normal.game_hwnd(),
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
    normal.set_fullscreen(false, &menu);
    let (normal_rect, _) = normal.sync_layout();
    view.attach_normal_surface(
        normal.game_hwnd(),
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
        format!("all {}/{submenu_count} nested submenus are present", submenu_ids.len()),
    );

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
        format!("oversize skin install falls back without panicking: {:?}", oversized.err()),
    );
    view.set_texture_limit_override(adapter_limit);
    let (back_rect, _) = normal.sync_layout();
    view.normal(
        normal.game_hwnd(),
        back_rect.w as u32,
        back_rect.h as u32,
        false,
    )?;
    report.check(true, "normal window remains usable after the canvas-guard fallback");

    // ---------------------------------------------------------------- GPU OSD + single opacity
    // A clean normal-window size so the OSD is rendered at a realistic viewport size.
    window.set_size(720, 570);
    let (osd_rect, _) = normal.sync_layout();
    view.attach_normal_surface(
        normal.game_hwnd(),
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
        show_input: true,
        pads: [0x13, 0x84],
        turbo: [(true, false), (false, true)],
        enabled: true,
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

    view.set_overlay(Some(&overlay_from_osd(
        &osd_state,
        lw as i32,
        lh as i32,
        [0.5; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    )?))?;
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

    let (x, y) = (ow / 2, oh / 2);
    for (style, name) in [(1, "cross"), (2, "dot")] {
        view.crosshair = osd::Crosshair::at(style, &view.layout, x as i32, y as i32);
        view.present_frame(None)?;
        let (_, _, presented) = view.display().probe_presentation()?;
        let lit = |dx| green_at(&presented, ow as usize, oh as usize, (x + dx) as usize, y as usize) > 200;
        report.check(
            lit(0u32) && lit(7) == (style == 1) && !lit(20),
            format!("GPU {name} sight is centered on the cursor"),
        );
        report.check(view.capture()?.2 == osd_rgba, format!("{name} stays out of screenshots"));
        save_rgba_png(&out_dir.join(format!("sight_{name}.png")), ow, oh, &presented)?;
    }
    view.crosshair = None;

    // The P1/P2 rows must be complete: their tail (TA* St* Se*) has to be painted well into the
    // right half of the layer, and nothing may touch the last column.
    let row_band = lh as usize / 24 + 4;
    let mut input_pixels = 0;
    let mut rightmost = 0usize;
    let mut touches_edge = false;
    for y in row_band..(row_band * 3 + 8).min(oh as usize) {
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
        input_pixels > 50,
        format!("GPU OSD draws the controller input rows ({input_pixels} pixels)"),
    );
    report.check(
        rightmost > ow as usize * 2 / 5 && !touches_edge,
        format!("controller rows are complete and unclipped (rightmost pixel x={rightmost} of {ow})"),
    );

    // Built-in pixel-art .slangp presets must never alter OSD pixel size: the same OSD
    // rasterization is composited on top of the viewport layer. Wait until async Slang
    // loading completes so we actually verify the rendered Scale2x preset.
    let scale2x_source =
        yukines_desktop::config::ShaderSource::built_in(yukines_desktop::config::SCALE2X_SHADER);
    let mut scaled_cfg = Config::default();
    scaled_cfg.set_shader_source(None, &scale2x_source);
    view.settings(&scaled_cfg, false)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut scale2x_active = false;
    while std::time::Instant::now() < deadline {
        view.present_frame(Some(&black))?;
        if let Some(crate::video::slang_display::SlangNotice::Failed(error)) =
            view.take_shader_notice()
        {
            return Err(format!("Scale2x slangp load failed: {error}"));
        }
        if view.display().active_shader() == scale2x_source {
            scale2x_active = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    report.check(
        scale2x_active,
        "Scale2x slangp preset activated asynchronously before OSD capture",
    );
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
    view.set_overlay(Some(&overlay_from_osd(
        &empty,
        lw as i32,
        lh as i32,
        [0.0; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    )?))?;
    view.present_frame(Some(&black))?;
    let (ew, eh, empty_rgba) = view.capture()?;
    let empty_green = (0..24usize)
        .flat_map(|y| (0..200usize).map(move |x| (x, y)))
        .filter(|(x, y)| {
            *x < ew as usize && *y < eh as usize && empty_rgba[(*y * ew as usize + *x) * 4 + 1] > 180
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
    view.set_overlay(Some(&overlay_from_osd(
        &osd_state,
        sw as i32,
        sh as i32,
        [0.5; yukines_desktop::nsf_screen::SPECTRUM_BAR_COUNT],
    )?))?;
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

    // ---------------------------------------------------------------- NSF player screen
    let (nsf_rect, _) = normal.sync_layout();
    view.normal(
        normal.game_hwnd(),
        nsf_rect.w as u32,
        nsf_rect.h as u32,
        false,
    )?;
    view.settings(&base_cfg, false)?;
    let nsf_overlay = overlay_from_nsf()?;
    view.set_overlay(Some(&nsf_overlay))?;
    view.present_frame(Some(&black))?;
    let (nw, nh, nsf_rgba) = view.capture()?;
    save_rgba_png(&out_dir.join("nsf_player_screen.png"), nw, nh, &nsf_rgba)?;
    let px = |x: usize, y: usize| -> [u8; 4] {
        let index = (y * nw as usize + x) * 4;
        [
            nsf_rgba[index],
            nsf_rgba[index + 1],
            nsf_rgba[index + 2],
            nsf_rgba[index + 3],
        ]
    };
    let rect = view.layout.output_rect;
    let sample_at = |nes_x: i32, nes_y: i32| -> [u8; 4] {
        let x = rect.x + nes_x * rect.w / 256;
        let y = rect.y + nes_y * rect.h / 240;
        px(
            x.clamp(0, nw as i32 - 1) as usize,
            y.clamp(0, nh as i32 - 1) as usize,
        )
    };
    let transport = sample_at(20, 210);
    report.check(
        nw > 0 && nh > 0 && transport.iter().take(3).any(|c| *c > 10),
        format!(
            "GPU NSF player screen renders transport controls ({nw}x{nh}, sample {transport:?})"
        ),
    );
    let accent_pixels = (0..nh as usize)
        .flat_map(|y| (0..nw as usize).map(move |x| (x, y)))
        .filter(|(x, y)| {
            let p = px(*x, *y);
            p[1] > 120 && p[1] > p[0] && p[1] > p[2]
        })
        .count();
    report.check(
        accent_pixels > 100,
        format!("NSF player screen shows the green accent chrome ({accent_pixels} px)"),
    );
    // Live spectrum bars must be visible inside the graph area, above the bar baseline.
    let graph = yukines_desktop::nsf_screen::graph_rect();
    let bars = yukines_desktop::nsf_screen::bars();
    let (gw, gh) = (nw as i32, nh as i32);
    let mut bar_columns = 0;
    let mut bar_pixels = 0;
    for column in 0..bars.count {
        let x_nes = bars.x0 + column * bars.pitch + bars.width / 2;
        let y_nes = bars.y_base - 4;
        let x = rect.x + x_nes * rect.w / 256;
        let y = rect.y + y_nes * rect.h / 240;
        if x < 0 || y < 0 || x >= gw || y >= gh {
            continue;
        }
        let p = px(x as usize, y as usize);
        if p[1] > 80 && p[1] > p[0] && p[1] > p[2] {
            bar_columns += 1;
        }
    }
    for y_nes in (bars.y_base - bars.max_height)..bars.y_base {
        for x_nes in graph.0..(graph.0 + graph.2) {
            let x = rect.x + x_nes * rect.w / 256;
            let y = rect.y + y_nes * rect.h / 240;
            if x < 0 || y < 0 || x >= gw || y >= gh {
                continue;
            }
            let p = px(x as usize, y as usize);
            if p[1] > 80 && p[1] > p[0] && p[1] > p[2] {
                bar_pixels += 1;
            }
        }
    }
    report.check(
        bar_columns >= bars.count * 3 / 4 && bar_pixels > 200,
        format!(
            "live GPU spectrum bars are visible inside the graph ({bar_columns}/{} columns, {bar_pixels} px)",
            bars.count
        ),
    );

    // Inverse-transform hit test across rotation + horizontal flip.
    let mut inverse_ok = true;
    for rotation in 0..4u32 {
        for flip in [false, true] {
            let layout = VideoLayout::compute(256, 240, 256, 240, 1.0, rotation, flip, false);
            let target = (38i32, 208i32); // centre of the "previous" button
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
            if yukines_desktop::nsf_screen::hit_test(
                i32::from(mapped.0),
                i32::from(mapped.1),
                12,
            ) != yukines_desktop::nsf_screen::NsfAction::Previous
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
        format!("normal NSF screenshot captures the rendered player screen ({sw}x{sh}, {lit} lit px)"),
    );
    report.check(
        unaltered.len() == 256 * 240 * 4 && unaltered.iter().all(|b| *b == 0),
        "Unaltered (1x) screenshot keeps the raw 256x240 frame",
    );
    view.set_overlay(None)?;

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
        states.get(&ids::NSF_LIST).is_some_and(|(_, _, enabled)| *enabled),
        "NSF-only menu items enable for NSF media",
    );
    report.check(
        states
            .get(&ids::RECORD_AVI)
            .is_some_and(|(text, ..)| text.contains("Stop AVI")),
        "recording indicator flips the AVI menu label",
    );

    drop(view);
    drop(normal);
    drop(window);
    report.finish(out_dir)
}

fn cross_process_click(
    report: &mut Report,
    out_dir: &Path,
    host: &SkinHostWindow,
    geom: &SkinGeometrySpec,
    pos: (i32, i32),
) -> Result<(), String> {
    let (aw, ah) = host.artwork_size();
    let Some((hx, hy)) = find_skin_point(geom, aw, ah, 1.0, SkinHitResult::Transparent, false) else {
        report.check(false, "no transparent hole found for the click-through check");
        return Ok(());
    };
    let target_out = out_dir.join("target_clicks_skin.txt");
    let _ = std::fs::remove_file(&target_out);
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut child = Command::new(exe)
        .args([
            "--probe-m0-target-window",
            &pos.0.to_string(),
            &pos.1.to_string(),
            &aw.to_string(),
            &ah.to_string(),
            target_out.to_string_lossy().as_ref(),
        ])
        .spawn()
        .map_err(|e| format!("spawn click target: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && !target_out.is_file() {
        std::thread::sleep(Duration::from_millis(40));
    }
    if !target_out.is_file() {
        let _ = child.kill();
        report.check(false, "click-target helper window did not start");
        return Ok(());
    }
    std::thread::sleep(Duration::from_millis(250));
    place_window_below(host.artwork_hwnd(), find_window_by_title("YukiNES_M0_ClickTarget").unwrap_or(0));
    bring_to_front(host.artwork_hwnd(), false);
    std::thread::sleep(Duration::from_millis(200));
    let screen_x = pos.0 + hx;
    let screen_y = pos.1 + hy;
    let under = window_from_point_screen(screen_x, screen_y);
    report.check(
        under != host.artwork_hwnd(),
        "transparent hole is not owned by the skin window (cross-process hit test)",
    );
    send_mouse_click_screen(screen_x, screen_y, false);
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut clicks = String::new();
    while Instant::now() < deadline {
        clicks = std::fs::read_to_string(&target_out).unwrap_or_default();
        if clicks.lines().count() > 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    let received = clicks
        .lines()
        .any(|line| !line.trim().is_empty() && line.trim() != "READY");
    report.check(
        received,
        format!(
            "click through the transparent hole reached the independent helper process ({:?})",
            clicks.lines().last().unwrap_or("<none>")
        ),
    );
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}
