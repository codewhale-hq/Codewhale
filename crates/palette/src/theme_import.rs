mod formats;
mod plist;
#[cfg(test)]
mod tests;

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use ratatui::style::Color;

use super::ThemeId;
use super::adapt::blend;
use super::contrast::{
    AA_BODY_CONTRAST, SECONDARY_CHROME_CONTRAST, ThemeContrastViolation, contrast_ratio,
    enforce_contrast, relative_luminance, theme_contrast_violations,
};
use super::ids::{USER_THEME_PREFIX, normalize_user_theme_selector};
use super::themes::UiTheme;
use super::user_theme::{parse_user_theme_json, render_user_theme_json, user_themes_dir};

type Rgb = (u8, u8, u8);

const MAX_IMPORT_BYTES: u64 = 1024 * 1024;
const MAX_ADJUSTMENT_PASSES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeImportFormat {
    Base16,
    Base24,
    Ghostty,
    WindowsTerminal,
    Iterm2,
    Native,
}

impl ThemeImportFormat {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Base16 => "Base16",
            Self::Base24 => "Base24",
            Self::Ghostty => "Ghostty",
            Self::WindowsTerminal => "Windows Terminal",
            Self::Iterm2 => "iTerm2",
            Self::Native => "Codewhale",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TerminalScheme {
    name: Option<String>,
    background: Rgb,
    foreground: Rgb,
    ansi: [Rgb; 16],
    selection: Option<Rgb>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContrastAdjustment {
    pub token: &'static str,
    pub surface: &'static str,
    pub before: Color,
    pub after: Color,
    pub floor: f32,
}

#[derive(Debug, Clone)]
pub struct ParsedThemeImport {
    pub format: ThemeImportFormat,
    pub name: Option<String>,
    pub base: ThemeId,
    pub theme: UiTheme,
    pub adjustments: Vec<ContrastAdjustment>,
    pub remaining: Vec<ThemeContrastViolation>,
}

#[derive(Debug, Clone)]
pub struct ThemeImportReport {
    pub selector: String,
    pub path: PathBuf,
    pub format: ThemeImportFormat,
    pub base: ThemeId,
    pub theme: UiTheme,
    pub adjustments: Vec<ContrastAdjustment>,
    pub remaining: Vec<ThemeContrastViolation>,
}

pub fn parse_theme_import(file_name: &str, source: &str) -> Result<ParsedThemeImport, String> {
    let extension = Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let trimmed = source.trim_start_matches('\u{feff}').trim_start();
    if trimmed.is_empty() {
        return Err("the theme file is empty".to_string());
    }
    if extension.as_deref() == Some("itermcolors") || trimmed.starts_with('<') {
        return formats::iterm2(source)
            .map(|scheme| from_scheme(ThemeImportFormat::Iterm2, scheme));
    }
    if trimmed.starts_with('{') || extension.as_deref() == Some("json") {
        let value: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|error| format!("invalid JSON theme: {error}"))?;
        if value.get("schema_version").is_some() {
            let (base, theme) = parse_user_theme_json(trimmed)?;
            return Ok(finish(ThemeImportFormat::Native, None, base, theme));
        }
        if formats::is_windows_terminal(&value) {
            return formats::windows_terminal(&value)
                .map(|scheme| from_scheme(ThemeImportFormat::WindowsTerminal, scheme));
        }
        return Err(
            "unrecognized JSON theme; expected a Codewhale theme (schema_version) or a Windows Terminal color scheme"
                .to_string(),
        );
    }
    if matches!(extension.as_deref(), Some("yaml" | "yml")) || looks_like_base16(trimmed) {
        return formats::base16(source).map(|(format, scheme)| from_scheme(format, scheme));
    }
    if looks_like_ghostty(trimmed) {
        return formats::ghostty(source)
            .map(|scheme| from_scheme(ThemeImportFormat::Ghostty, scheme));
    }
    Err("unrecognized theme format; supported formats are Base16/Base24 YAML, Ghostty, Windows Terminal JSON, iTerm2 .itermcolors and Codewhale JSON".to_string())
}

fn looks_like_base16(source: &str) -> bool {
    source.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("base00:") || line.starts_with("palette:") || line.starts_with("scheme:")
    })
}

fn looks_like_ghostty(source: &str) -> bool {
    source.lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(key, _)| matches!(key.trim(), "palette" | "background" | "foreground"))
    })
}

fn rgb(color: Rgb) -> Color {
    Color::Rgb(color.0, color.1, color.2)
}

fn from_scheme(format: ThemeImportFormat, scheme: TerminalScheme) -> ParsedThemeImport {
    let background = rgb(scheme.background);
    let foreground = rgb(scheme.foreground);
    let ansi = scheme.ansi.map(rgb);
    let light = relative_luminance(background).is_some_and(|luminance| luminance > 0.4);
    let base = if light {
        ThemeId::WhaleLight
    } else {
        ThemeId::Whale
    };
    let toward_fg = |alpha: f32| blend(foreground, background, alpha);
    let tint = |color: Color, alpha: f32| blend(color, background, alpha);
    let mut theme = base.ui_theme();
    theme.surface_bg = background;
    theme.panel_bg = toward_fg(0.05);
    theme.composer_bg = toward_fg(0.07);
    theme.elevated_bg = toward_fg(0.10);
    theme.header_bg = theme.panel_bg;
    theme.footer_bg = theme.panel_bg;
    theme.selection_bg = scheme.selection.map_or_else(|| tint(ansi[4], 0.30), rgb);
    theme.text_body = foreground;
    theme.text_soft = toward_fg(0.90);
    theme.text_muted = toward_fg(0.78);
    theme.text_hint = toward_fg(0.62);
    theme.text_dim = toward_fg(0.55);
    theme.border = toward_fg(0.25);
    theme.accent_primary = ansi[4];
    theme.accent_secondary = ansi[6];
    theme.accent_action = ansi[12];
    theme.error_fg = ansi[1];
    theme.error_hover = ansi[9];
    theme.error_surface = tint(ansi[1], 0.15);
    theme.error_border = ansi[1];
    theme.error_text = ansi[9];
    theme.warning = ansi[3];
    theme.success = ansi[2];
    theme.info = ansi[6];
    theme.mode_agent = ansi[14];
    theme.mode_yolo = ansi[9];
    theme.mode_plan = ansi[5];
    theme.mode_operate = ansi[13];
    theme.permission_ask = ansi[3];
    theme.permission_auto_review = ansi[11];
    theme.permission_full_access = ansi[1];
    theme.status_ready = ansi[2];
    theme.status_working = ansi[4];
    theme.status_warning = ansi[3];
    theme.diff_added_fg = ansi[2];
    theme.diff_deleted_fg = ansi[1];
    theme.diff_added_bg = tint(ansi[2], 0.15);
    theme.diff_deleted_bg = tint(ansi[1], 0.15);
    theme.tool_running = ansi[4];
    theme.tool_success = ansi[2];
    theme.tool_failed = ansi[1];
    finish(format, scheme.name, base, theme)
}

fn finish(
    format: ThemeImportFormat,
    name: Option<String>,
    base: ThemeId,
    mut theme: UiTheme,
) -> ParsedThemeImport {
    let adjustments = enforce_theme_contrast(&mut theme);
    let remaining = theme_contrast_violations(&theme);
    ParsedThemeImport {
        format,
        name,
        base,
        theme,
        adjustments,
        remaining,
    }
}

fn record(
    adjustments: &mut Vec<ContrastAdjustment>,
    token: &'static str,
    surface: &'static str,
    before: Color,
    after: Color,
    floor: f32,
) {
    if let Some(existing) = adjustments.iter_mut().find(|entry| entry.token == token) {
        existing.after = after;
        existing.surface = surface;
        existing.floor = existing.floor.max(floor);
    } else {
        adjustments.push(ContrastAdjustment {
            token,
            surface,
            before,
            after,
            floor,
        });
    }
}

#[must_use]
pub fn enforce_theme_contrast(theme: &mut UiTheme) -> Vec<ContrastAdjustment> {
    let mut adjustments = Vec::new();
    for _ in 0..MAX_ADJUSTMENT_PASSES {
        let mut changed = false;
        macro_rules! lift {
            ($floor:expr; $(($fg:ident, $bg:ident)),+ $(,)?) => {$({
                let before = theme.$fg;
                let after = enforce_contrast(before, theme.$bg, $floor);
                if after != before {
                    record(&mut adjustments, stringify!($fg), stringify!($bg), before, after, $floor);
                    theme.$fg = after;
                    changed = true;
                }
            })+};
        }
        lift!(AA_BODY_CONTRAST;
            (text_body, surface_bg),
            (text_body, panel_bg),
            (text_body, composer_bg),
            (text_body, elevated_bg),
            (text_soft, surface_bg),
            (text_soft, panel_bg),
            (text_soft, composer_bg),
            (text_soft, elevated_bg),
            (text_muted, surface_bg),
            (text_muted, panel_bg),
            (text_muted, composer_bg),
            (text_muted, elevated_bg),
            (error_text, error_surface),
        );
        let before = theme.selection_bg;
        if contrast_ratio(theme.text_body, before).is_some_and(|ratio| ratio < AA_BODY_CONTRAST) {
            let after = enforce_contrast(before, theme.text_body, AA_BODY_CONTRAST);
            if after != before {
                record(
                    &mut adjustments,
                    "selection_bg",
                    "text_body",
                    before,
                    after,
                    AA_BODY_CONTRAST,
                );
                theme.selection_bg = after;
                changed = true;
            }
        }
        lift!(SECONDARY_CHROME_CONTRAST;
            (text_hint, surface_bg),
            (text_hint, panel_bg),
            (text_hint, composer_bg),
            (text_hint, elevated_bg),
            (text_dim, surface_bg),
            (status_ready, surface_bg),
            (status_working, surface_bg),
            (status_warning, surface_bg),
            (warning, surface_bg),
            (success, surface_bg),
            (info, surface_bg),
            (diff_added_fg, diff_added_bg),
            (diff_deleted_fg, diff_deleted_bg),
        );
        if !changed {
            break;
        }
    }
    adjustments
}

pub fn theme_slug(candidate: &str) -> Option<String> {
    let mut slug = String::new();
    for ch in candidate.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_end_matches('-').chars().take(64).collect();
    let slug = slug.trim_end_matches('-').to_string();
    (!slug.is_empty()).then_some(slug)
}

pub fn read_theme_source(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("failed to open {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("failed to inspect {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        return Err(format!(
            "{} is too large to be a color theme (max {MAX_IMPORT_BYTES} bytes)",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text", path.display()))
}

pub fn import_theme_file(
    source: &Path,
    name: Option<&str>,
    replace: bool,
) -> Result<ThemeImportReport, String> {
    let contents = read_theme_source(source)?;
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let parsed = parse_theme_import(file_name, &contents)?;
    let slug = match name {
        Some(name) => {
            let selector =
                normalize_user_theme_selector(&format!("{USER_THEME_PREFIX}{}", name.trim()))?
                    .ok_or_else(|| "custom theme names must not be empty".to_string())?;
            selector.trim_start_matches(USER_THEME_PREFIX).to_string()
        }
        None => parsed
            .name
            .as_deref()
            .and_then(theme_slug)
            .or_else(|| {
                source
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(theme_slug)
            })
            .ok_or_else(|| "could not derive a theme name; pass --name <name>".to_string())?,
    };
    let themes_dir = user_themes_dir()?;
    ensure_themes_dir(&themes_dir)?;
    let path = themes_dir.join(format!("{slug}.json"));
    let selector = format!("{USER_THEME_PREFIX}{slug}");
    if !replace && fs::symlink_metadata(&path).is_ok() {
        return Err(format!(
            "{selector} already exists; pass --replace to overwrite it or --name <name> to keep both"
        ));
    }
    write_theme_atomically(
        &themes_dir,
        &path,
        &render_user_theme_json(parsed.base, &parsed.theme),
    )?;
    Ok(ThemeImportReport {
        selector,
        path,
        format: parsed.format,
        base: parsed.base,
        theme: parsed.theme,
        adjustments: parsed.adjustments,
        remaining: parsed.remaining,
    })
}

fn ensure_themes_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => Err(format!(
            "themes directory {} must be a real directory, not a symlink",
            path.display()
        )),
        Ok(_) => Ok(()),
        Err(_) => fs::create_dir_all(path).map_err(|error| {
            format!(
                "failed to create themes directory {}: {error}",
                path.display()
            )
        }),
    }
}

fn write_theme_atomically(dir: &Path, path: &Path, contents: &str) -> Result<(), String> {
    let temp = dir.join(format!(
        ".import-{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    let result = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, path));
    result.map_err(|error| {
        if let Err(cleanup) = fs::remove_file(&temp)
            && cleanup.kind() != std::io::ErrorKind::NotFound
        {
            return format!(
                "failed to write {}: {error} (temporary file {} was left behind: {cleanup})",
                path.display(),
                temp.display()
            );
        }
        format!("failed to write {}: {error}", path.display())
    })
}
