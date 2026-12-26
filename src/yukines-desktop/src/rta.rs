//! RTA / speedrun mode policy shared by the desktop frontend and its tests.
//!
//! All data shown by the racing HUD comes from already-parsed media metadata;
//! nothing here polls input devices, recomputes ROM checksums, or touches the
//! emulation core and movie format.

pub mod history;
pub mod session;
pub mod splits;
pub mod timer;
pub mod timer_commands;
pub mod timer_config;
pub mod timer_display;

use crate::app_session::RtaMediaInfo;
use crate::config::Config;
use crate::i18n::{t, tf};
use crate::osd::{self, RtaInfo};

/// Normalizes known region labels while passing through any other real value.
pub fn exact_region_text(region: &str) -> &str {
    match region {
        "Pal" => "PAL",
        "Ntsc" => "NTSC",
        "Dendy" => "Dendy",
        other => other,
    }
}

pub fn mapper_text(mapper: u16, submapper: Option<u8>) -> String {
    match submapper {
        Some(sub) => tf(
            "rta.mapper_sub",
            &[("mapper", &mapper.to_string()), ("sub", &sub.to_string())],
        ),
        None => tf("rta.mapper", &[("mapper", &mapper.to_string())]),
    }
}

/// Persistent HUD header rows. Each toggle is independent, and absent metadata
/// never produces a placeholder value.
pub fn build_info(cfg: &Config, media: Option<&RtaMediaInfo>) -> RtaInfo {
    let mut out = RtaInfo::default();
    if cfg.flag("RtaShowLogo", true) {
        out.tag = Some(t("rta.tag"));
    }
    if cfg.flag("RtaShowVersion", true) {
        out.lines
            .push(tf("rta.version", &[("version", env!("CARGO_PKG_VERSION"))]));
    }
    if let Some(info) = media {
        if cfg.flag("RtaShowRomChecksum", true) {
            if let Some(crc) = info.crc32 {
                out.lines
                    .push(tf("rta.crc32", &[("crc", &format!("{crc:08X}"))]));
            }
        }
        if cfg.flag("RtaShowRegion", true) {
            if let Some(region) = info.region.as_deref() {
                out.lines
                    .push(tf("rta.region", &[("region", exact_region_text(region))]));
            }
        }
        if cfg.flag("RtaShowMapper", true) {
            if let Some(mapper) = info.mapper {
                out.lines.push(mapper_text(mapper, info.submapper));
            }
        }
    }
    out
}

/// Short-lived ROM identity banner shown on load and soft/hard reset.
/// `cheat_count` is only present when a cheat file was actually parsed.
pub fn build_banner(info: &RtaMediaInfo) -> osd::RtaBanner {
    let mut lines = Vec::new();
    if let Some(name) = info.rom_name.as_deref().filter(|name| !name.is_empty()) {
        lines.push(tf("rta.banner.rom", &[("name", name)]));
    }
    if let Some(crc) = info.crc32 {
        lines.push(tf("rta.crc32", &[("crc", &format!("{crc:08X}"))]));
    }
    if let Some(mapper) = info.mapper {
        lines.push(mapper_text(mapper, info.submapper));
    }
    if let Some(region) = info.region.as_deref() {
        lines.push(tf("rta.region", &[("region", exact_region_text(region))]));
    }
    lines.push(tf(
        "rta.version",
        &[("version", env!("CARGO_PKG_VERSION"))],
    ));
    if let Some(count) = info.cheat_count {
        lines.push(tf("rta.cheats", &[("count", &count.to_string())]));
    }
    osd::RtaBanner { lines }
}
