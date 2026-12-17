//! The profile belongs to the unpacked ROM. Directories, firmware, host input
//! bindings and skin preferences always belong to the global configuration.
use super::{dip_game_key, Config, GameVideo};
use serde::{Deserialize, Serialize};
use std::path::Path;

const VIDEO_KEYS: &[&str] = &[
    "OverclockBeforeNmi",
    "OverclockScanlines",
    "OverscanCrop",
    "OverscanTop",
    "OverscanBottom",
    "OverscanLeft",
    "OverscanRight",
    "PaletteName",
    "UnlimitedSprites",
    "AdaptiveSpriteLimit",
];

const GAME_KEYS: &[&str] = &[
    "RegionMode",
    "ControllerMode",
    "Port1Device",
    "Port2Device",
    "ZapperConnected",
    "ExpansionDevice",
    "AudioProfile",
    "AudioStereo",
    "StereoDelayMs",
    "AudioCrossfeed",
    "AudioReverb",
    "EqBassDb",
    "EqMidDb",
    "EqTrebleDb",
    "EpsmEnabled",
    "EpsmVolume",
    "ChannelVolumes",
    "ChannelEnabled",
    "ChannelPans",
    "EnablePulse1",
    "EnablePulse2",
    "EnableTriangle",
    "EnableNoise",
    "EnableDmc",
    "EnableExpansionAudio",
    "SwapDutyCycles",
    "ReverseDmcBits",
    "ReduceDmcPopping",
    "SilenceTriangleHighFreq",
    "CleanN163",
    "PaletteFile",
    "ColorBrightness",
    "ColorContrast",
    "ColorHue",
    "ColorSaturation",
    "ColorGamma",
    "CompositeSharpness",
    "CompositeArtifacts",
    "CompositeBleed",
    "CompositeFringing",
    "CompositeResolution",
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct GameProfile {
    version: u8,
    pub video: Option<GameVideo>,
    // A DIP-only change must not pin unrelated audio or input preferences.
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<Config>,
    pub dip_switch: Option<u8>,
}

impl GameProfile {
    fn new(video: Option<GameVideo>, dip_switch: Option<u8>) -> Self {
        Self {
            version: 1,
            video,
            settings: None,
            dip_switch,
        }
    }

    pub fn legacy(config: &Config, path: &Path) -> Option<Self> {
        let video = config.legacy_game_video(path);
        let dip = config.legacy_dip(path);
        (video.is_some() || dip.is_some()).then(|| Self::new(video, dip))
    }

    pub fn decode(bytes: &[u8], config: &Config, rom: &Path) -> Result<Option<Self>, String> {
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if value.is_null() {
            return Ok(None);
        }
        if value.get("Version").is_none() {
            let video = serde_json::from_value(value).map_err(|e| e.to_string())?;
            return Ok(Some(Self::new(Some(video), config.legacy_dip(rom))));
        }
        let mut profile: Self = serde_json::from_value(value).map_err(|e| e.to_string())?;
        if profile.version != 1 {
            return Err(crate::i18n::t("status.profile_version"));
        }
        if let Some(settings) = &mut profile.settings {
            settings
                .0
                .retain(|key, _| GAME_KEYS.contains(&key.as_str()));
            let live = settings.live();
            settings.set(
                "ChannelVolumes",
                live.channel_volumes.map(|v| v.clamp(0, 200)),
            );
            settings.set("ChannelEnabled", live.channel_enabled);
            settings.set("ChannelPans", live.channel_pans.map(|v| v.clamp(-100, 100)));
            settings.set("EpsmVolume", settings.epsm_volume());
            for (key, value) in [
                ("ColorBrightness", live.color_settings.brightness),
                ("ColorContrast", live.color_settings.contrast),
                ("ColorHue", live.color_settings.hue),
                ("ColorSaturation", live.color_settings.saturation),
                ("ColorGamma", live.color_settings.gamma),
                ("CompositeSharpness", live.color_settings.sharpness),
                ("CompositeArtifacts", live.color_settings.artifacts),
                ("CompositeBleed", live.color_settings.bleed),
                ("CompositeFringing", live.color_settings.fringing),
                ("CompositeResolution", live.color_settings.resolution),
            ] {
                if settings.0.contains_key(key) {
                    settings.set(key, value);
                }
            }
        }
        Ok(Some(profile))
    }

    pub fn capture(config: &Config) -> Self {
        let mut settings = Config::default();
        settings.copy_keys(config, GAME_KEYS);
        Self {
            version: 1,
            video: Some(GameVideo::capture(config)),
            settings: Some(settings),
            dip_switch: config.value("DipSwitch").as_u64().map(|v| v.min(255) as u8),
        }
    }

    pub fn with_dip(current: Option<&Self>, dip: u8) -> Self {
        let mut profile = current.cloned().unwrap_or_else(|| Self::new(None, None));
        profile.dip_switch = Some(dip);
        profile
    }

    pub fn apply(&self, config: &mut Config) {
        if let Some(settings) = &self.settings {
            config.copy_keys(settings, GAME_KEYS);
            config.0.remove("DipSwitch");
        }
        if let Some(dip) = self.dip_switch {
            config.set("DipSwitch", dip);
        }
    }

    pub fn reset_palette(&mut self) {
        if let Some(video) = &mut self.video {
            video.palette = Some("Default".to_owned());
        }
    }

    pub fn settings(&self) -> Option<&Config> {
        self.settings.as_ref()
    }
}

impl Config {
    pub(crate) fn legacy_dip(&self, rom: &Path) -> Option<u8> {
        let map = self.value("PerGameDipSwitches");
        map[dip_game_key(rom)]
            .as_u64()
            .or_else(|| map[rom.file_stem()?.to_str()?].as_u64())
            .map(|v| v.min(255) as u8)
    }

    // Absence is meaningful. A saved default should not acquire the value of
    // a later global change, and saving it must not add a global property.
    fn copy_keys(&mut self, source: &Self, keys: &[&str]) {
        for &key in keys {
            if let Some(value) = source.0.get(key) {
                self.0.insert(key.into(), value.clone());
            } else {
                self.0.remove(key);
            }
        }
    }

    pub(crate) fn retain_global_dip(&mut self, global: &Self) {
        self.copy_keys(global, &["DipSwitch"]);
    }

    pub fn retain_global_game_settings(&mut self, global: &Self) {
        self.copy_keys(global, VIDEO_KEYS);
        self.copy_keys(global, GAME_KEYS);
        self.copy_keys(global, &["DipSwitch"]);
    }
}
