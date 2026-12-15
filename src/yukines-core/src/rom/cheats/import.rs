//! Text imports use CPU addresses. Never interpret PRG offsets as CPU addresses.
use super::{Cheat, CheatFile, GameGenie, ProActionRocky};
use std::collections::BTreeMap;
use xml::reader::{EventReader, XmlEvent};

#[derive(Default, Debug)]
pub struct CheatImport {
    pub cheats: Vec<Cheat>,
    pub skipped: usize,
}

impl CheatImport {
    fn push(&mut self, entry: Option<Cheat>) {
        match entry {
            Some(c) => self.cheats.push(c),
            None => self.skipped += 1,
        }
    }

    // Treat compound codes as one record: a partial patch may break the game.
    fn group<'a>(
        &mut self,
        codes: impl Iterator<Item = &'a str>,
        enabled: bool,
        name: &str,
        decode: fn(&str) -> Option<Cheat>,
    ) {
        let start = self.cheats.len();
        for token in codes.map(str::trim).filter(|s| !s.is_empty()) {
            let Some(mut c) = decode(token) else {
                self.cheats.truncate(start);
                break;
            };
            c.enabled = enabled;
            c.description = name.replace(['\r', '\n'], " ");
            self.cheats.push(c);
        }
        if self.cheats.len() == start {
            self.skipped += 1;
        }
    }
}

impl CheatFile {
    /// Parse a single native record, FCEUX line or standalone NES code.
    /// Use `parse` for formats whose fields span multiple lines.
    pub fn parse_line(line: &str) -> Option<Cheat> {
        let line = line.trim_start_matches('\u{feff}').trim();
        Self::parse_native(line)
            .or_else(|| fceux(line))
            .or_else(|| code(line))
    }

    /// Detect the format from the content, independently of the extension.
    pub fn parse(text: &str) -> CheatImport {
        let text = text.trim_start_matches('\u{feff}').trim();
        if text.starts_with('<') {
            return mesen_xml(text).unwrap_or_else(invalid_file);
        }
        if text.starts_with('{') {
            return mesen_json(text).unwrap_or_else(invalid_file);
        }
        let mut result = CheatImport::default();
        let mut groups = BTreeMap::<usize, BTreeMap<&str, &str>>::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(['#', ';']) || line.starts_with("//") {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let key = key.trim();
                if key == "cheats" {
                    continue;
                }
                if let Some((index, field)) = key
                    .strip_prefix("cheat")
                    .and_then(|k| k.split_once('_'))
                    .and_then(|(i, k)| Some((i.parse::<usize>().ok()?, k)))
                {
                    let v = value.trim();
                    groups.entry(index).or_default().insert(
                        field,
                        v.strip_prefix('"')
                            .and_then(|s| s.strip_suffix('"'))
                            .unwrap_or(v),
                    );
                    continue;
                }
            }
            result.push(Self::parse_line(line));
        }
        for fields in groups.into_values() {
            let enabled = fields.get("enable").is_some_and(|s| flag(s));
            let name = fields.get("desc").copied().unwrap_or("");
            if fields.get("handler") == Some(&"1") {
                result.push(retroarch_byte(&fields, enabled, name));
            } else if let Some(codes) = fields.get("code").filter(|s| !s.is_empty()) {
                result.group(codes.split(['+', ',', ' ', ';']), enabled, name, code);
            } else {
                result.push(retroarch_byte(&fields, enabled, name));
            }
        }
        result
    }
}

fn invalid_file() -> CheatImport {
    CheatImport {
        cheats: vec![],
        skipped: 1,
    }
}

fn flag(v: &str) -> bool {
    v == "1" || v.eq_ignore_ascii_case("true")
}

fn hex(v: &str) -> &str {
    v.strip_prefix("0x")
        .or_else(|| v.strip_prefix("0X"))
        .or_else(|| v.strip_prefix('$'))
        .unwrap_or(v)
}

fn raw(address: &str, value: &str, compare: Option<&str>) -> Option<Cheat> {
    let addr = u16::from_str_radix(hex(address), 16).ok()?;
    let address = match addr {
        0..=0x1fff => addr & 0x7ff,
        0x6000.. => addr,
        _ => return None,
    };
    let mut c = Cheat::new(address, u8::from_str_radix(hex(value), 16).ok()?);
    if let Some(v) = compare {
        c.compare = u8::from_str_radix(hex(v), 16).ok()?;
        c.has_compare = true;
    }
    Some(c)
}

fn genie(text: &str) -> Option<Cheat> {
    let code = text.replace('-', "").to_ascii_uppercase();
    if !code.bytes().all(|b| super::GG_LETTERS.contains(&b)) {
        return None;
    }
    GameGenie::decode(&code)
}

fn custom(text: &str) -> Option<Cheat> {
    let (addr, rest) = text.split_once(':')?;
    if let Some((addr, cmp)) = addr.split_once('?') {
        return raw(addr, rest, Some(cmp));
    }
    match rest.split_once(':') {
        Some((value, cmp)) => raw(addr, value, Some(cmp)),
        None => raw(addr, rest, None),
    }
}

fn code(text: &str) -> Option<Cheat> {
    custom(text)
        .or_else(|| genie(text))
        .or_else(|| ProActionRocky::decode(text))
}

// [S][C][:]AAAA:VV:[CC:]description. A leading colon disables the entry.
// A C in the first position of a four-digit address is a hex digit.
fn fceux(line: &str) -> Option<Cheat> {
    let s = line.strip_prefix('S').unwrap_or(line);
    let compare = s.starts_with('C') && s.find(':') != Some(4);
    let s = if compare { &s[1..] } else { s };
    let enabled = !s.starts_with(':');
    let s = s.strip_prefix(':').unwrap_or(s);
    let (addr, rest) = s.split_once(':')?;
    let (value, name) = rest.split_once(':')?;
    if addr.len() != 4 || value.len() != 2 {
        return None;
    }
    let (cmp, name) = if compare {
        let (cmp, name) = name.split_once(':')?;
        (Some(cmp), name)
    } else {
        (None, name)
    };
    let mut c = raw(addr, value, cmp)?;
    c.enabled = enabled;
    c.description = name.trim().to_owned();
    Some(c)
}

// RetroArch's memory handler uses decimal offsets. Only constant, single-byte
// writes in the system RAM block have an unambiguous CPU address.
fn retroarch_byte(fields: &BTreeMap<&str, &str>, enabled: bool, name: &str) -> Option<Cheat> {
    for (key, value) in [
        ("handler", "1"),
        ("memory_search_size", "3"),
        ("cheat_type", "1"),
        ("repeat_count", "1"),
    ] {
        if fields.get(key).is_some_and(|&v| v != value) {
            return None;
        }
    }
    let address = fields.get("address")?.parse().ok()?;
    if address >= 0x800 {
        return None;
    }
    let mut c = Cheat::new(address, fields.get("value")?.parse().ok()?);
    c.description = name.to_owned();
    c.enabled = enabled;
    Some(c)
}

fn mesen_json(text: &str) -> Option<CheatImport> {
    let root: serde_json::Value = serde_json::from_str(text).ok()?;
    let mut result = CheatImport::default();
    for item in root.get("Cheats")?.as_array()? {
        let decode: fn(&str) -> Option<Cheat> = match item.get("Type") {
            Some(t) if t == 0 || t == "NesGameGenie" => genie,
            Some(t) if t == 1 || t == "NesProActionRocky" => ProActionRocky::decode,
            Some(t) if t == 2 || t == "NesCustom" => custom,
            None => code,
            _ => {
                result.skipped += 1;
                continue;
            }
        };
        result.group(
            item["Codes"].as_str().unwrap_or("").lines(),
            item["Enabled"].as_bool().unwrap_or(true),
            item["Description"].as_str().unwrap_or(""),
            decode,
        );
    }
    Some(result)
}

fn mesen_xml(text: &str) -> Option<CheatImport> {
    let mut result = CheatImport::default();
    let mut fields = BTreeMap::<String, String>::new();
    let mut enabled = true;
    let mut key = String::new();
    let mut game = None;
    for event in EventReader::from_str(text) {
        match event.ok()? {
            XmlEvent::StartElement {
                name, attributes, ..
            } => {
                key = name.local_name;
                if key == "cheat" {
                    fields.clear();
                    // A database export may contain unrelated games. Do not
                    // activate an entire collection against a single image.
                    if let Some(id) = attributes.iter().find(|a| a.name.local_name == "game") {
                        if game.get_or_insert_with(|| id.value.clone()) != &id.value {
                            return None;
                        }
                    }
                    enabled = attributes
                        .iter()
                        .find(|a| a.name.local_name == "enabled")
                        .is_none_or(|a| flag(&a.value));
                }
            }
            XmlEvent::Characters(v) | XmlEvent::CData(v) if !key.is_empty() => {
                fields.entry(key.clone()).or_default().push_str(&v);
            }
            XmlEvent::EndElement { name } => {
                if name.local_name == "cheat" {
                    let get = |k: &str| fields.get(k).map(|v| v.trim());
                    let entry = if get("isPrgOffset").is_some_and(flag) {
                        None
                    } else if let Some(v) = get("genie") {
                        genie(v)
                    } else if let Some(v) = get("rocky") {
                        ProActionRocky::decode(v)
                    } else {
                        raw(
                            get("address").unwrap_or(""),
                            get("value").unwrap_or(""),
                            get("compare"),
                        )
                    };
                    result.push(entry.map(|mut c| {
                        c.enabled = enabled;
                        c.description = get("description").unwrap_or("").replace(['\r', '\n'], " ");
                        c
                    }));
                }
                key.clear();
            }
            _ => {}
        }
    }
    Some(result)
}
