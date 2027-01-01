use super::MAX_GIT_VALUE_BYTES;

pub(super) fn normalize_repo_slug(origin: &str) -> Option<String> {
    let origin = origin.trim();
    if origin.is_empty()
        || origin.len() > MAX_GIT_VALUE_BYTES
        || origin.chars().any(char::is_control)
    {
        return None;
    }

    let (host, path) = if starts_with_ascii_case(origin, "https://") {
        split_url_origin(&origin["https://".len()..], UrlScheme::Https)?
    } else if starts_with_ascii_case(origin, "ssh://") {
        split_url_origin(&origin["ssh://".len()..], UrlScheme::Ssh)?
    } else {
        split_scp_origin(origin)?
    };
    if !matches!(
        host.to_ascii_lowercase().as_str(),
        "github.com" | "cnb.cool"
    ) {
        return None;
    }
    normalize_repo_path(path)
}

#[derive(Debug, Clone, Copy)]
enum UrlScheme {
    Https,
    Ssh,
}

fn starts_with_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
}

fn split_url_origin(origin: &str, scheme: UrlScheme) -> Option<(&str, &str)> {
    let (authority, path) = origin.split_once('/')?;
    if authority.is_empty() || path.is_empty() {
        return None;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host_port.rsplit_once(':') {
        Some((host, port))
            if !host.is_empty()
                && !port.is_empty()
                && port.bytes().all(|byte| byte.is_ascii_digit())
                && (matches!(scheme, UrlScheme::Ssh) || port == "443") =>
        {
            host
        }
        Some(_) => return None,
        None => host_port,
    };
    (!host.is_empty()).then_some((host, path))
}

fn split_scp_origin(origin: &str) -> Option<(&str, &str)> {
    let (authority, path) = origin.split_once(':')?;
    let (_, host) = authority.rsplit_once('@')?;
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some((host, path))
}

fn normalize_repo_path(path: &str) -> Option<String> {
    if path.chars().any(|ch| matches!(ch, '?' | '#' | '\\')) {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let namespace = parts.next()?;
    let repository = parts.next()?;
    if parts.next().is_some()
        || !valid_repo_component(namespace)
        || !valid_repo_component(repository)
    {
        return None;
    }
    Some(format!("{namespace}/{repository}"))
}

fn valid_repo_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}
