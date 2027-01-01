use super::Locale;

pub fn normalize_configured_locale(input: &str) -> Option<&'static str> {
    let normalized = normalize_locale_input(input);
    if matches!(normalized.as_str(), "" | "auto" | "system") {
        return Some("auto");
    }
    parse_locale(&normalized).map(Locale::tag)
}

/// Whether a configured locale selects a shipped pack that intentionally
/// relies on English fallback for missing messages.
#[must_use]
pub fn configured_locale_is_partial_pack(input: &str) -> bool {
    let normalized = normalize_locale_input(input);
    if matches!(normalized.as_str(), "" | "auto" | "system") {
        return false;
    }
    parse_locale(&normalized).is_some_and(|locale| {
        Locale::shipped().contains(&locale)
            && locale.is_partial_pack()
            && !Locale::shipped_complete().contains(&locale)
    })
}

/// Human-facing list of accepted `locale` setting values, derived from the
/// shipped packs so config hints and error messages cannot go stale as new
/// locales land. `separator` is `", "` for prose and `" | "` for hints.
#[must_use]
pub fn configured_locale_values(separator: &str) -> String {
    let mut out = String::from("auto");
    for locale in Locale::shipped() {
        out.push_str(separator);
        out.push_str(locale.tag());
    }
    out
}

pub fn resolve_locale(setting: &str) -> Locale {
    resolve_locale_with_env(setting, |key| std::env::var(key).ok())
}

pub fn resolve_locale_with_env<F>(setting: &str, env: F) -> Locale
where
    F: Fn(&str) -> Option<String>,
{
    let normalized = normalize_locale_input(setting);
    if !matches!(normalized.as_str(), "" | "auto" | "system") {
        return parse_locale(&normalized).unwrap_or(Locale::En);
    }

    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(value) = env(key)
            && let Some(locale) = parse_locale(&normalize_locale_input(&value))
        {
            return locale;
        }
    }

    Locale::En
}

fn normalize_locale_input(input: &str) -> String {
    input
        .split('.')
        .next()
        .unwrap_or(input)
        .split('@')
        .next()
        .unwrap_or(input)
        .trim()
        .replace('_', "-")
        .to_lowercase()
}

fn parse_locale(value: &str) -> Option<Locale> {
    match value {
        "c" | "posix" => return Some(Locale::En),
        "br" => return Some(Locale::PtBr),
        _ => {}
    }
    let mut subtags = value.split('-');
    match subtags.next()? {
        "en" => Some(Locale::En),
        "ja" => Some(Locale::Ja),
        "zh" => subtags
            .find_map(|subtag| match subtag {
                "hans" => Some(Locale::ZhHans),
                "hant" | "tw" | "hk" | "mo" => Some(Locale::ZhHant),
                _ => None,
            })
            .or(Some(Locale::ZhHans)),
        "pt" => Some(Locale::PtBr),
        "es" => Some(Locale::Es419),
        "vi" => Some(Locale::Vi),
        "ko" => Some(Locale::Ko),
        "ca" => Some(Locale::Ca),
        "de" => Some(Locale::De),
        "fr" => Some(Locale::Fr),
        "id" => Some(Locale::Id),
        "hi" => Some(Locale::Hi),
        "ru" => Some(Locale::Ru),
        "uk" => Some(Locale::Uk),
        _ => None,
    }
}
