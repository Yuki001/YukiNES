//! One dispatcher for interactive, headless and hidden acceptance runs.
use super::{avi, m0, sampling, skin, slang, slang_poc, timing, ui};
use crate::video::wgpu_renderer::{active_gpu_backend, observed_adapter};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use yukines_desktop::probe_report::{Cases, Verdict};
use yukines_native_ui::{probe, system::atomic_write};

fn helper(args: &[String]) -> Result<(), String> {
    let [_, x, y, w, h, file] = args else {
        return Err("Click target requires x y width height file".into());
    };
    let number = |v: &String| v.parse::<i32>().map_err(|e| e.to_string());
    probe::click_target(
        number(x)?,
        number(y)?,
        number(w)?,
        number(h)?,
        Path::new(file),
    )
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    if args
        .first()
        .is_some_and(|a| a == "--probe-m0-target-window")
    {
        return helper(args);
    }
    if args == ["--probe-slang-poc", "--list-builtin"] {
        for name in super::slang_fixtures::PRESETS {
            println!("{name}");
        }
        return Ok(());
    }
    let mut name = None;
    let mut out = None;
    let mut hidden = false;
    let mut options = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--out-dir" if out.is_none() => {
                let dir = iter
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or("Missing --out-dir path")?;
                out = Some(PathBuf::from(dir));
            }
            "--offscreen" if !hidden => hidden = true,
            flag if flag.starts_with("--probe-") => {
                if name.replace(&flag["--probe-".len()..]).is_some() {
                    return Err("Run one probe at a time".into());
                }
            }
            _ => options.push(arg.clone()),
        }
    }
    let name = name.ok_or("Missing --probe-<name>")?;
    let (default, detail) = match name {
        "m0" => ("m0-probe", "m0_report.txt"),
        "filters" | "sampling" => ("m1-probe", "sampling_report.txt"),
        "avi" => ("m1-probe", "avi_report.txt"),
        "timing" => ("m2-probe", "timing_report.txt"),
        "skin" => ("m3-probe", "skin_report.txt"),
        "ui" => ("m4-probe", "ui_report.txt"),
        "slang" => ("slang-probe", "report.txt"),
        "slang-poc" => ("slang-poc", "report.json"),
        _ => return Err(format!("Unknown probe {name}")),
    };
    let out =
        out.unwrap_or_else(|| Path::new("target").join(if hidden { "offscreen" } else { default }));
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mode = if hidden {
        "offscreen"
    } else if matches!(name, "avi" | "sampling" | "filters" | "slang-poc") {
        "headless"
    } else {
        "visible"
    };
    let path = out.join(format!("{name}-{mode}.json"));
    let start = Instant::now();
    let mut summary = json!({
        "schema": 1,
        "probe": name,
        "mode": mode,
        "status": "running",
        "platform": probe::PLATFORM,
        "arch": probe::ARCHITECTURE,
        "version": env!("CARGO_PKG_VERSION"),
        "binary": env!("CARGO_BIN_NAME"),
        "revision": option_env!("YUKINES_REVISION"),
        "dirty": option_env!("YUKINES_DIRTY").and_then(|s| s.parse::<bool>().ok()),
        "profile": format!("{:?}", active_gpu_backend()),
        "started_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
    });
    let save = |value: &serde_json::Value| {
        let data = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
        atomic_write(&path, &data).map_err(|e| format!("{}: {e}", path.display()))
    };
    // Invalidate a previous success before opening windows. Even a terminated
    // run must never leave an old passing verdict at this invocation's path.
    save(&summary)?;
    let mut cases = Cases::default();
    let result = execute(name, hidden, &out, &options, &mut cases);
    if let Err(error) = &result {
        cases.check("execution", false, error);
    } else if !(hidden && name == "skin") {
        summary["detail_report"] = json!(detail);
    }
    if let Some(info) = observed_adapter() {
        summary["gpu"] = json!({"adapter":info.name,"backend":format!("{:?}",info.backend)});
    }
    let status = cases.verdict();
    summary["duration_ms"] = json!(start.elapsed().as_millis());
    summary["status"] = json!(status);
    summary["counts"] = json!({
        "pass":cases.count(Verdict::Pass), "fail":cases.count(Verdict::Fail), "skip":cases.count(Verdict::Skip),
    });
    summary["cases"] = json!(cases);
    save(&summary)?;
    println!("Probe summary: {}", path.display());
    result?;
    if status != Verdict::Pass {
        return Err(format!("No passing verdict for {name} ({status:?})"));
    }
    Ok(())
}

fn execute(
    name: &str,
    hidden: bool,
    out: &Path,
    options: &[String],
    cases: &mut Cases,
) -> Result<(), String> {
    if hidden && !probe::OFFSCREEN {
        return Err("Use a visible probe on an isolated desktop".into());
    }
    if hidden && !matches!(name, "skin" | "ui") {
        return Err("Use --offscreen with --probe-ui or --probe-skin".into());
    }
    match (name, options) {
        ("m0", []) => m0::run_m0_probe(out, cases),
        ("skin", []) if hidden => skin::run_offscreen(out, cases),
        ("skin", []) => skin::run(out, cases),
        ("ui", []) => ui::run(out, hidden, cases),
        ("slang", []) => slang::run(out, cases),
        ("slang-poc", _) => slang_poc::run(options, out, cases),
        ("timing", [rom]) if !rom.starts_with("--") => timing::run(Path::new(rom), out, cases),
        ("timing", _) => Err("Usage: --probe-timing <rom> [--out-dir <dir>]".into()),
        ("filters" | "sampling", []) => sampling::run_sampling_probe(out, cases),
        ("avi", []) => avi::run_avi_probe(out, cases),
        _ => Err(format!(
            "Unexpected options for --probe-{name}: {options:?}"
        )),
    }
}
