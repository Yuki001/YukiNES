//! External-resource localization (i18n) for the Rust desktop UI.
//!
//! Locale catalogs live in `Locales/<code>.json` beside the executable (e.g. `en.json`,
//! `zh.json`, `ja.json`). On first launch (when `Language` is absent from `config.json`),
//! the desktop defaults to English (`"en"`) and persists it; subsequent launches load
//! the configured language directly.

use crate::config::Config;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const DEFAULT_LANGUAGE: &str = "en";
pub const MAX_LANGUAGES: usize = 16;

const EMBEDDED_EN: &str = include_str!("../Locales/en.json");
const EMBEDDED_ZH: &str = include_str!("../Locales/zh.json");
const EMBEDDED_JA: &str = include_str!("../Locales/ja.json");

const PREFERRED_ORDER: [&str; 3] = ["en", "zh", "ja"];

pub type Catalog = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageInfo {
    pub code: String,
    pub name: String,
    pub path: Option<PathBuf>,
}

struct I18nState {
    override_dir: Option<PathBuf>,
    code: String,
    active: Catalog,
    fallback: Catalog,
    available: Vec<LanguageInfo>,
}

impl I18nState {
    fn new() -> Self {
        let dir = locate_locales_dir(None);
        let available = discover_languages_in(dir.as_deref());
        let fallback = load_catalog_from(dir.as_deref(), DEFAULT_LANGUAGE)
            .unwrap_or_else(|_| parse_catalog_str(EMBEDDED_EN).unwrap_or_default());
        let active = fallback.clone();
        Self {
            override_dir: None,
            code: DEFAULT_LANGUAGE.to_string(),
            active,
            fallback,
            available,
        }
    }

    fn effective_dir(&self) -> Option<PathBuf> {
        locate_locales_dir(self.override_dir.as_deref())
    }
}

static STATE: OnceLock<RwLock<I18nState>> = OnceLock::new();

fn state() -> &'static RwLock<I18nState> {
    STATE.get_or_init(|| RwLock::new(I18nState::new()))
}

/// Parses a UTF-8 JSON locale catalog (tolerating an optional UTF-8 BOM).
pub fn parse_catalog_str(raw: &str) -> Result<Catalog, String> {
    let clean = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    serde_json::from_str::<Catalog>(clean).map_err(|error| error.to_string())
}

/// Loads a JSON locale catalog from `path`.
pub fn load_catalog_file(path: &Path) -> Result<Catalog, String> {
    let raw = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    parse_catalog_str(&raw).map_err(|error| format!("{}: {error}", path.display()))
}

fn embedded_catalog(code: &str) -> Option<&'static str> {
    match code.to_ascii_lowercase().as_str() {
        "en" => Some(EMBEDDED_EN),
        "zh" => Some(EMBEDDED_ZH),
        "ja" => Some(EMBEDDED_JA),
        _ => None,
    }
}

/// Locates the external `Locales/` directory: explicit override -> beside executable -> CWD -> crate dir.
pub fn locate_locales_dir(override_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = override_dir {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
    }
    if let Ok(install) = crate::installation::Installation::current() {
        let beside = install.resources.join("Locales");
        if has_locale_files(&beside) {
            return Some(beside);
        }
    }
    let cwd = PathBuf::from("Locales");
    if has_locale_files(&cwd) {
        return Some(cwd);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Locales");
    if has_locale_files(&manifest) {
        return Some(manifest);
    }
    None
}

fn has_locale_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
}

// A user-installed translation supplements the signed app catalog. An
// explicit locale directory chosen by a probe or test stays self-contained.
fn catalog_dirs(dir: Option<&Path>) -> impl Iterator<Item = PathBuf> {
    let bundled = crate::installation::Installation::current().ok().and_then(|install| {
        let user = install.extra("Locales")?;
        (dir == Some(user.as_path())).then(|| install.resources.join("Locales"))
    });
    dir.map(Path::to_owned).into_iter().chain(bundled)
}

/// Discovers available language packs from `dir` (falling back to embedded packs when empty).
pub fn discover_languages_in(dir: Option<&Path>) -> Vec<LanguageInfo> {
    let mut found: Vec<LanguageInfo> = Vec::new();
    for dir in catalog_dirs(dir) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file()
                    || !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let code = normalize_tag(stem);
                if code.is_empty() || found.iter().any(|item| item.code == code) {
                    continue;
                }
                let name = load_catalog_file(&path)
                    .ok()
                    .and_then(|catalog| catalog.get("meta.name").cloned())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| stem.to_string());
                found.push(LanguageInfo {
                    code,
                    name,
                    path: Some(path),
                });
            }
        }
    }
    if found.is_empty() {
        for (code, raw) in [
            ("en", EMBEDDED_EN),
            ("zh", EMBEDDED_ZH),
            ("ja", EMBEDDED_JA),
        ] {
            let name = parse_catalog_str(raw)
                .ok()
                .and_then(|catalog| catalog.get("meta.name").cloned())
                .unwrap_or_else(|| code.to_string());
            found.push(LanguageInfo {
                code: code.to_string(),
                name,
                path: None,
            });
        }
    }
    found.sort_by(|a, b| {
        let rank = |code: &str| {
            PREFERRED_ORDER
                .iter()
                .position(|&pref| pref == code)
                .unwrap_or(PREFERRED_ORDER.len())
        };
        rank(&a.code)
            .cmp(&rank(&b.code))
            .then_with(|| a.code.cmp(&b.code))
    });
    found.truncate(MAX_LANGUAGES);
    found
}

/// Loads the catalog for `code`, reading the external JSON file first and falling back to embedded data.
pub fn load_catalog_from(dir: Option<&Path>, code: &str) -> Result<Catalog, String> {
    let normalized = normalize_tag(code);
    for dir in catalog_dirs(dir) {
        let direct = dir.join(format!("{normalized}.json"));
        if direct.is_file() {
            return load_catalog_file(&direct);
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                    && path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|stem| normalize_tag(stem) == normalized)
                {
                    return load_catalog_file(&path);
                }
            }
        }
    }
    if let Some(raw) = embedded_catalog(&normalized) {
        return parse_catalog_str(raw);
    }
    Err(format!("Language resource '{code}' not found"))
}

/// Normalizes a BCP-47 / POSIX locale tag (e.g. `"zh_CN.UTF-8"` -> `"zh-cn"`).
pub fn normalize_tag(tag: &str) -> String {
    let trimmed = tag.trim();
    let without_mod = trimmed.split('@').next().unwrap_or(trimmed);
    let without_enc = without_mod.split('.').next().unwrap_or(without_mod);
    without_enc.replace('_', "-").to_ascii_lowercase()
}

/// Matches a language code against the available language packs, falling back to English (`"en"`).
pub fn resolve_language_code(code: &str, available: &[LanguageInfo]) -> String {
    let norm = normalize_tag(code);
    if !norm.is_empty() {
        if let Some(lang) = available.iter().find(|item| item.code == norm) {
            return lang.code.clone();
        }
        let primary = norm.split('-').next().unwrap_or(&norm);
        if let Some(lang) = available.iter().find(|item| item.code == primary) {
            return lang.code.clone();
        }
        if let Some(lang) = available
            .iter()
            .find(|item| item.code.split('-').next() == Some(primary))
        {
            return lang.code.clone();
        }
    }
    if let Some(en) = available.iter().find(|item| item.code == DEFAULT_LANGUAGE) {
        en.code.clone()
    } else if let Some(first) = available.first() {
        first.code.clone()
    } else {
        DEFAULT_LANGUAGE.to_string()
    }
}

/// Resolves the language at application startup:
/// - If `config` already specifies `"Language"`, uses it directly (`changed == false`).
/// - Otherwise (first launch), defaults to English (`"en"`), stores it in `config`, and returns `changed == true`.
pub fn resolve_startup_language(
    config: &mut Config,
    available: &[LanguageInfo],
) -> (String, bool) {
    let configured = config.text("Language", "").trim().to_string();
    if !configured.is_empty() {
        let resolved = resolve_language_code(&configured, available);
        return (resolved, false);
    }
    let default = resolve_language_code(DEFAULT_LANGUAGE, available);
    config.set("Language", &default);
    (default, true)
}

/// Overrides the `Locales/` directory (used by startup with `exe_dir/Locales` and by tests).
pub fn set_locales_dir(dir: Option<PathBuf>) {
    if let Ok(mut guard) = state().write() {
        guard.override_dir = dir;
        let effective = guard.effective_dir();
        guard.available = discover_languages_in(effective.as_deref());
        guard.fallback = load_catalog_from(effective.as_deref(), DEFAULT_LANGUAGE)
            .unwrap_or_else(|_| parse_catalog_str(EMBEDDED_EN).unwrap_or_default());
        let code = guard.code.clone();
        if let Ok(catalog) = load_catalog_from(effective.as_deref(), &code) {
            guard.active = catalog;
        }
    }
    sync_native_control_labels();
}

/// Switches the active UI language, reloading its external resource file from disk.
pub fn set_language(code: &str) -> Result<String, String> {
    let resolved = {
        let mut guard = state()
            .write()
            .map_err(|_| "i18n state poisoned".to_string())?;
        let effective = guard.effective_dir();
        guard.available = discover_languages_in(effective.as_deref());
        guard.fallback = load_catalog_from(effective.as_deref(), DEFAULT_LANGUAGE)
            .unwrap_or_else(|_| parse_catalog_str(EMBEDDED_EN).unwrap_or_default());
        let target = resolve_language_code(code, &guard.available);
        let catalog = load_catalog_from(effective.as_deref(), &target)?;
        guard.code = target.clone();
        guard.active = catalog;
        target
    };
    sync_native_control_labels();
    Ok(resolved)
}

/// Returns the active language code (e.g. `"en"`, `"zh"`, `"ja"`).
pub fn current_code() -> String {
    state()
        .read()
        .map(|guard| guard.code.clone())
        .unwrap_or_else(|_| DEFAULT_LANGUAGE.to_string())
}

/// Snapshot of the most recent discovery. Background menu updates should
/// not scan and parse the language packs while a game is running.
pub fn cached_languages() -> Vec<LanguageInfo> {
    state()
        .read()
        .map(|guard| guard.available.clone())
        .unwrap_or_default()
}

/// Returns all discovered languages (refreshing from the `Locales/` directory).
pub fn available_languages() -> Vec<LanguageInfo> {
    if let Ok(mut guard) = state().write() {
        let effective = guard.effective_dir();
        guard.available = discover_languages_in(effective.as_deref());
        return guard.available.clone();
    }
    discover_languages_in(locate_locales_dir(None).as_deref())
}

/// Looks up a localized string by key (falling back to English, then the raw key).
pub fn t(key: &str) -> String {
    if let Ok(guard) = state().read() {
        if let Some(value) = guard.active.get(key) {
            return value.clone();
        }
        if let Some(value) = guard.fallback.get(key) {
            return value.clone();
        }
    }
    key.to_string()
}

/// Looks up a localized template string and replaces `{name}` placeholders.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    format_message(t(key), args)
}

/// The NSF player and its recordings use the English catalog independently of the UI.
pub fn english(key: &str) -> String {
    state().read().ok().and_then(|s| s.fallback.get(key).cloned())
        .unwrap_or_else(|| key.to_owned())
}

pub fn english_format(key: &str, args: &[(&str, &str)]) -> String {
    format_message(english(key), args)
}

fn format_message(mut text: String, args: &[(&str, &str)]) -> String {
    for (name, value) in args {
        let placeholder = format!("{{{name}}}");
        text = text.replace(&placeholder, value);
    }
    text
}

/// Syncs localized labels into custom controls inside `yukines-native-ui`.
pub fn sync_native_control_labels() {
    yukines_native_ui::system::set_control_labels(
        &t("common.ok"),
        &t("common.cancel"),
        &t("common.press_key"),
        &t("common.press_button"),
        &t("common.default"),
        &t("common.none_paren"),
    );
}
