use super::*;
use crate::user_theme::resolve_user_theme;
use crate::user_theme::tests::{EnvVarGuard, lock_test_env};

const BASE16_LEGACY: &str = r#"
scheme: "Harbor Night"
author: "Codewhale tests"
base00: "1b2b34"
base01: "343d46"
base02: "4f5b66"
base03: "65737e"
base04: "a7adba"
base05: "c0c5ce"
base06: "cdd3de"
base07: "d8dee9"
base08: "ec5f67"
base09: "f99157"
base0A: "fac863"
base0B: "99c794"
base0C: "5fb3b3"
base0D: "6699cc"
base0E: "c594c5"
base0F: "ab7967"
"#;

const BASE24: &str = r##"
system: "base24"
name: "Tide Pool"
variant: "dark"
palette:
  base00: "#101820"
  base01: "#1c2833"
  base02: "#2e4053"
  base03: "#5d6d7e"
  base04: "#85929e"
  base05: "#d5d8dc"
  base06: "#e5e8e8"
  base07: "#f8f9f9"
  base08: "#e74c3c"
  base09: "#e67e22"
  base0A: "#f1c40f"
  base0B: "#2ecc71"
  base0C: "#1abc9c"
  base0D: "#3498db"
  base0E: "#9b59b6"
  base0F: "#a04000"
  base10: "#0b1116"
  base11: "#05080b"
  base12: "#ff6f61"
  base13: "#ffe066"
  base14: "#7dffaf"
  base15: "#66ffe0"
  base16: "#7fc8ff"
  base17: "#d7a4ff"
"##;

fn ghostty_source() -> String {
    let mut source = String::from(
        "# a Ghostty theme\nbackground = #fdf6e3\nforeground = 586e75\nselection-background = #eee8d5\ncursor-color = #586e75\n",
    );
    let palette = [
        "073642", "dc322f", "859900", "b58900", "268bd2", "d33682", "2aa198", "eee8d5", "002b36",
        "cb4b16", "586e75", "657b83", "839496", "6c71c4", "93a1a1", "fdf6e3",
    ];
    for (index, color) in palette.iter().enumerate() {
        source.push_str(&format!("palette = {index}=#{color}\n"));
    }
    source
}

const WINDOWS_TERMINAL: &str = r##"{
  "name": "Reef Glow",
  "background": "#0C0C0C",
  "foreground": "#CCCCCC",
  "selectionBackground": "#FFFFFF",
  "cursorColor": "#FFFFFF",
  "black": "#0C0C0C",
  "red": "#C50F1F",
  "green": "#13A10E",
  "yellow": "#C19C00",
  "blue": "#0037DA",
  "purple": "#881798",
  "cyan": "#3A96DD",
  "white": "#CCCCCC",
  "brightBlack": "#767676",
  "brightRed": "#E74856",
  "brightGreen": "#16C60C",
  "brightYellow": "#F9F1A5",
  "brightBlue": "#3B78FF",
  "brightPurple": "#B4009E",
  "brightCyan": "#61D6D6",
  "brightWhite": "#F2F2F2"
}"##;

fn iterm_color(key: &str, (r, g, b): (f64, f64, f64)) -> String {
    format!(
        "<key>{key}</key><dict><key>Alpha Component</key><real>1</real><key>Blue Component</key><real>{b}</real><key>Color Space</key><string>sRGB</string><key>Green Component</key><real>{g}</real><key>Red Component</key><real>{r}</real></dict>\n"
    )
}

fn iterm_source() -> String {
    let mut body = String::new();
    for index in 0..16 {
        let level = f64::from(index) / 15.0;
        body.push_str(&iterm_color(
            &format!("Ansi {index} Color"),
            (level, 0.5, 1.0 - level),
        ));
    }
    body.push_str(&iterm_color("Background Color", (0.0, 0.0, 0.0)));
    body.push_str(&iterm_color("Foreground Color", (1.0, 1.0, 1.0)));
    body.push_str(&iterm_color("Selection Color", (0.2, 0.3, 0.4)));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<!-- exported &amp; tested -->\n<plist version=\"1.0\">\n<dict>\n{body}</dict>\n</plist>\n"
    )
}

fn assert_readable(parsed: &ParsedThemeImport) {
    assert!(
        parsed.remaining.is_empty(),
        "contrast violations survived import: {:?}",
        parsed.remaining
    );
    assert!(theme_contrast_violations(&parsed.theme).is_empty());
}

#[test]
fn base16_legacy_maps_background_foreground_and_ansi() {
    let parsed = parse_theme_import("harbor.yaml", BASE16_LEGACY).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::Base16);
    assert_eq!(parsed.name.as_deref(), Some("Harbor Night"));
    assert_eq!(parsed.base, ThemeId::Whale);
    assert_eq!(parsed.theme.surface_bg, Color::Rgb(0x1b, 0x2b, 0x34));
    assert_eq!(parsed.theme.diff_deleted_fg, Color::Rgb(0xec, 0x5f, 0x67));
    assert_readable(&parsed);
}

#[test]
fn base16_accepts_unquoted_numeric_hex_values() {
    let source = BASE16_LEGACY.replace("\"1b2b34\"", "001122");
    let parsed = parse_theme_import("numeric.yml", &source).unwrap();
    assert_eq!(parsed.theme.surface_bg, Color::Rgb(0x00, 0x11, 0x22));
}

#[test]
fn base24_uses_bright_slots() {
    let parsed = parse_theme_import("tide.yaml", BASE24).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::Base24);
    assert_eq!(parsed.name.as_deref(), Some("Tide Pool"));
    assert_eq!(parsed.theme.accent_action, Color::Rgb(0x7f, 0xc8, 0xff));
    assert_eq!(parsed.theme.surface_bg, Color::Rgb(0x10, 0x18, 0x20));
    assert_readable(&parsed);
}

#[test]
fn ghostty_light_theme_selects_light_base() {
    let parsed = parse_theme_import("Solar Day", &ghostty_source()).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::Ghostty);
    assert_eq!(parsed.base, ThemeId::WhaleLight);
    assert_eq!(parsed.theme.surface_bg, Color::Rgb(0xfd, 0xf6, 0xe3));
    assert_readable(&parsed);
}

#[test]
fn ghostty_reports_missing_palette_entries() {
    let source = ghostty_source().replace("palette = 5=#d33682\n", "");
    let error = parse_theme_import("broken", &source).unwrap_err();
    assert!(error.contains("missing palette entries 5"), "{error}");
}

#[test]
fn windows_terminal_scheme_and_settings_file_parse() {
    let parsed = parse_theme_import("reef.json", WINDOWS_TERMINAL).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::WindowsTerminal);
    assert_eq!(parsed.name.as_deref(), Some("Reef Glow"));
    assert_eq!(parsed.theme.surface_bg, Color::Rgb(0x0c, 0x0c, 0x0c));
    assert_readable(&parsed);
    assert!(
        parsed
            .adjustments
            .iter()
            .any(|adjustment| adjustment.token == "selection_bg"),
        "a white selection under light text must be darkened: {:?}",
        parsed.adjustments
    );

    let settings = format!("{{\"schemes\": [{WINDOWS_TERMINAL}]}}");
    let parsed = parse_theme_import("settings.json", &settings).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::WindowsTerminal);
}

#[test]
fn iterm2_plist_parses_components() {
    let parsed = parse_theme_import("Deep.itermcolors", &iterm_source()).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::Iterm2);
    assert_eq!(parsed.theme.surface_bg, Color::Rgb(0, 0, 0));
    assert_eq!(parsed.theme.text_body, Color::Rgb(255, 255, 255));
    assert_eq!(parsed.theme.selection_bg, Color::Rgb(51, 77, 102));
    assert_readable(&parsed);
}

#[test]
fn native_theme_round_trips_and_low_contrast_is_lifted() {
    let source = r##"{"schema_version":1,"base":"dark","colors":{"surface_bg":"#202020","panel_bg":"#202020","composer_bg":"#202020","elevated_bg":"#202020","text_body":"#3a3a3a"}}"##;
    let parsed = parse_theme_import("mine.json", source).unwrap();
    assert_eq!(parsed.format, ThemeImportFormat::Native);
    let adjustment = parsed
        .adjustments
        .iter()
        .find(|adjustment| adjustment.token == "text_body")
        .expect("unreadable body text is adjusted");
    assert_eq!(adjustment.before, Color::Rgb(0x3a, 0x3a, 0x3a));
    assert!(contrast_ratio(parsed.theme.text_body, parsed.theme.surface_bg).unwrap() >= 4.5);
    assert_readable(&parsed);

    let rendered = render_user_theme_json(parsed.base, &parsed.theme);
    let (base, theme) = parse_user_theme_json(&rendered).unwrap();
    assert_eq!(base, parsed.base);
    assert_eq!(theme.text_body, parsed.theme.text_body);
    assert_eq!(theme.surface_bg, parsed.theme.surface_bg);
}

#[test]
fn malformed_inputs_return_errors_without_panicking() {
    let cases: &[(&str, &str)] = &[
        ("empty.yaml", ""),
        ("bad.yaml", "base00: [unterminated"),
        ("short.yaml", "base00: \"123\"\nbase05: \"zzzzzz\""),
        (
            "x.json",
            "{\"schema_version\": 2, \"base\": \"dark\", \"colors\": {}}",
        ),
        ("x.json", "{\"hello\": 1}"),
        ("x.json", "{not json"),
        ("x.itermcolors", "<plist><dict><key>Ansi 0 Color</key>"),
        ("x.itermcolors", "<plist><array></array></plist>"),
        (
            "x.itermcolors",
            "<plist><dict><key>a</key><real>&bogus;</real></dict></plist>",
        ),
        (
            "deep.itermcolors",
            &format!("<plist>{}</plist>", "<array>".repeat(100)),
        ),
        ("ghostty", "background = nope\nforeground = #ffffff"),
        ("ghostty", "palette = 99\n"),
        ("notes.txt", "just some prose"),
    ];
    for (name, source) in cases {
        assert!(
            parse_theme_import(name, source).is_err(),
            "{name}: {source}"
        );
    }
    let out_of_range = iterm_source().replacen(
        "<key>Red Component</key><real>0</real>",
        "<key>Red Component</key><real>7</real>",
        1,
    );
    assert!(parse_theme_import("x.itermcolors", &out_of_range).is_err());
}

#[test]
fn slugs_are_bounded_and_selector_safe() {
    assert_eq!(theme_slug("Harbor Night").as_deref(), Some("harbor-night"));
    assert_eq!(
        theme_slug("  ../etc/passwd ").as_deref(),
        Some("etc-passwd")
    );
    assert_eq!(theme_slug("!!!"), None);
    assert_eq!(
        theme_slug(&"a".repeat(200)).map(|slug| slug.len()),
        Some(64)
    );
}

#[test]
fn import_writes_a_loadable_custom_theme_and_refuses_silent_overwrite() {
    let _lock = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("CODEWHALE_HOME", temp.path());
    let source = temp.path().join("Reef.json");
    fs::write(&source, WINDOWS_TERMINAL).unwrap();

    let report = import_theme_file(&source, None, false).unwrap();
    assert_eq!(report.selector, "custom:reef-glow");
    assert_eq!(report.format, ThemeImportFormat::WindowsTerminal);
    let (base, theme) = resolve_user_theme("custom:reef-glow").unwrap().unwrap();
    assert_eq!(base, report.base);
    assert_eq!(theme.selection_bg, report.theme.selection_bg);

    let error = import_theme_file(&source, None, false).unwrap_err();
    assert!(error.contains("--replace"), "{error}");
    assert!(import_theme_file(&source, None, true).is_ok());

    let named = import_theme_file(&source, Some("Work"), false).unwrap();
    assert_eq!(named.selector, "custom:work");
    assert!(import_theme_file(&source, Some("../escape"), false).is_err());
    let leftovers: Vec<_> = fs::read_dir(temp.path().join("themes"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn import_rejects_oversized_sources() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("huge.yaml");
    fs::write(&source, vec![b'#'; (MAX_IMPORT_BYTES + 10) as usize]).unwrap();
    assert!(
        read_theme_source(&source)
            .unwrap_err()
            .contains("too large")
    );
}
