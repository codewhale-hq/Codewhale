use std::collections::BTreeMap;

use serde_json::Value;
use yaml_rust2::{Yaml, YamlLoader};

use super::plist::{self, Plist};
use super::{Rgb, TerminalScheme, ThemeImportFormat};

pub(super) fn parse_hex(value: &str) -> Option<Rgb> {
    let trimmed = value.trim();
    let hex = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .unwrap_or(trimmed);
    if !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => Some((
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        )),
        3 => {
            let channel = |index: usize| {
                u8::from_str_radix(&hex[index..=index], 16)
                    .ok()
                    .map(|value| value * 17)
            };
            Some((channel(0)?, channel(1)?, channel(2)?))
        }
        _ => None,
    }
}

fn required(value: Option<&str>, key: &str) -> Result<Rgb, String> {
    let value = value.ok_or_else(|| format!("missing color '{key}'"))?;
    parse_hex(value).ok_or_else(|| format!("color '{key}' must be #RRGGBB, got '{value}'"))
}

fn optional(value: Option<&str>, key: &str) -> Result<Option<Rgb>, String> {
    value.map(|value| required(Some(value), key)).transpose()
}

pub(super) fn base16(source: &str) -> Result<(ThemeImportFormat, TerminalScheme), String> {
    let documents = YamlLoader::load_from_str(source)
        .map_err(|error| format!("invalid Base16/Base24 YAML: {error}"))?;
    let root = documents
        .first()
        .and_then(Yaml::as_hash)
        .ok_or_else(|| "Base16/Base24 YAML must be a mapping".to_string())?;
    let lookup = |hash: &yaml_rust2::yaml::Hash, key: &str| -> Option<String> {
        match hash.get(&Yaml::String(key.to_string()))? {
            Yaml::String(value) | Yaml::Real(value) => Some(value.clone()),
            Yaml::Integer(value) if (0..=999_999).contains(value) => Some(format!("{value:06}")),
            _ => None,
        }
    };
    let palette = match root.get(&Yaml::String("palette".to_string())) {
        Some(Yaml::Hash(palette)) => palette,
        Some(_) => return Err("Base16/Base24 'palette' must be a mapping".to_string()),
        None => root,
    };
    let color = |key: &str| required(lookup(palette, key).as_deref(), key);
    let declared_base24 = lookup(root, "system").is_some_and(|system| system == "base24");
    let has_base24 =
        (0x10..=0x17).any(|index| lookup(palette, &format!("base{index:02X}")).is_some());
    let base24 = declared_base24 || has_base24;
    let base = |index: u8| color(&format!("base{index:02X}"));
    let (bright_red, bright_yellow, bright_green, bright_cyan, bright_blue, bright_magenta) =
        if base24 {
            (
                base(0x12)?,
                base(0x13)?,
                base(0x14)?,
                base(0x15)?,
                base(0x16)?,
                base(0x17)?,
            )
        } else {
            (
                base(0x08)?,
                base(0x0A)?,
                base(0x0B)?,
                base(0x0C)?,
                base(0x0D)?,
                base(0x0E)?,
            )
        };
    let ansi = [
        base(0x00)?,
        base(0x08)?,
        base(0x0B)?,
        base(0x0A)?,
        base(0x0D)?,
        base(0x0E)?,
        base(0x0C)?,
        base(0x05)?,
        base(0x03)?,
        bright_red,
        bright_green,
        bright_yellow,
        bright_blue,
        bright_magenta,
        bright_cyan,
        base(0x07)?,
    ];
    let name = lookup(root, "name").or_else(|| lookup(root, "scheme"));
    let format = if base24 {
        ThemeImportFormat::Base24
    } else {
        ThemeImportFormat::Base16
    };
    Ok((
        format,
        TerminalScheme {
            name,
            background: base(0x00)?,
            foreground: base(0x05)?,
            ansi,
            selection: Some(base(0x02)?),
        },
    ))
}

pub(super) fn ghostty(source: &str) -> Result<TerminalScheme, String> {
    let mut entries: BTreeMap<String, String> = BTreeMap::new();
    let mut palette: [Option<Rgb>; 16] = [None; 16];
    for (number, line) in source.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("line {}: expected 'key = value'", number + 1))?;
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        if key == "palette" {
            let (index, color) = value
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected 'palette = N=#RRGGBB'", number + 1))?;
            let index: usize = index.trim().parse().map_err(|_| {
                format!(
                    "line {}: invalid palette index '{}'",
                    number + 1,
                    index.trim()
                )
            })?;
            if index < 16 {
                palette[index] = Some(parse_hex(color).ok_or_else(|| {
                    format!(
                        "line {}: palette {index} must be #RRGGBB, got '{}'",
                        number + 1,
                        color.trim()
                    )
                })?);
            }
        } else {
            entries.insert(key.to_string(), value.to_string());
        }
    }
    let missing: Vec<String> = palette
        .iter()
        .enumerate()
        .filter(|(_, color)| color.is_none())
        .map(|(index, _)| index.to_string())
        .collect();
    if !missing.is_empty() {
        return Err(format!("missing palette entries {}", missing.join(", ")));
    }
    let ansi = palette.map(Option::unwrap_or_default);
    Ok(TerminalScheme {
        name: None,
        background: required(entries.get("background").map(String::as_str), "background")?,
        foreground: required(entries.get("foreground").map(String::as_str), "foreground")?,
        ansi,
        selection: optional(
            entries.get("selection-background").map(String::as_str),
            "selection-background",
        )?,
    })
}

const WINDOWS_TERMINAL_KEYS: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "purple",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightPurple",
    "brightCyan",
    "brightWhite",
];

pub(super) fn is_windows_terminal(value: &Value) -> bool {
    value.get("schemes").is_some_and(Value::is_array)
        || (value.get("background").is_some() && value.get("brightBlack").is_some())
}

pub(super) fn windows_terminal(value: &Value) -> Result<TerminalScheme, String> {
    let scheme = match value.get("schemes") {
        Some(Value::Array(schemes)) => schemes
            .first()
            .ok_or_else(|| "Windows Terminal 'schemes' is empty".to_string())?,
        _ => value,
    };
    let field = |key: &str| scheme.get(key).and_then(Value::as_str);
    let mut ansi = [(0, 0, 0); 16];
    for (slot, key) in ansi.iter_mut().zip(WINDOWS_TERMINAL_KEYS) {
        *slot = required(field(key), key)?;
    }
    Ok(TerminalScheme {
        name: field("name").map(str::to_string),
        background: required(field("background"), "background")?,
        foreground: required(field("foreground"), "foreground")?,
        ansi,
        selection: optional(field("selectionBackground"), "selectionBackground")?,
    })
}

pub(super) fn iterm2(source: &str) -> Result<TerminalScheme, String> {
    let root = plist::parse(source).map_err(|error| format!("invalid iTerm2 plist: {error}"))?;
    let entries = root
        .as_dict()
        .ok_or_else(|| "iTerm2 color preset must be a <dict>".to_string())?;
    let color = |key: &str| -> Result<Option<Rgb>, String> {
        let Some(entry) = entries.get(key) else {
            return Ok(None);
        };
        let components = entry
            .as_dict()
            .ok_or_else(|| format!("'{key}' must be a <dict> of color components"))?;
        let channel = |name: &str| -> Result<u8, String> {
            let value = components
                .get(name)
                .and_then(Plist::as_number)
                .ok_or_else(|| format!("'{key}' is missing '{name}'"))?;
            if !(0.0..=1.0).contains(&value) {
                return Err(format!(
                    "'{key}' {name} must be between 0 and 1, got {value}"
                ));
            }
            Ok((value * 255.0).round() as u8)
        };
        Ok(Some((
            channel("Red Component")?,
            channel("Green Component")?,
            channel("Blue Component")?,
        )))
    };
    let required_color = |key: &str| color(key)?.ok_or_else(|| format!("missing color '{key}'"));
    let mut ansi = [(0, 0, 0); 16];
    for (index, slot) in ansi.iter_mut().enumerate() {
        *slot = required_color(&format!("Ansi {index} Color"))?;
    }
    Ok(TerminalScheme {
        name: None,
        background: required_color("Background Color")?,
        foreground: required_color("Foreground Color")?,
        ansi,
        selection: color("Selection Color")?,
    })
}
