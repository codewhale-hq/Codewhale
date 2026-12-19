//! Shared DuckDuckGo / Bing HTML SERP scrapers and spam filter.
//!
//! Used by both `web_search` and `web_run` so parser behavior (including the
//! #964 evidence-based spam filter) cannot drift between the two paths.

use base64::{Engine as _, engine::general_purpose};
use regex::Regex;
use std::sync::OnceLock;

/// Shared browser-like user agent for public SERP scraping and image search.
/// Both `web_search` and `web_run` send this so scrape behavior (including
/// bot-challenge rates) stays identical between the two surfaces.
pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15";

/// One parsed search hit: title, absolute URL, optional snippet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrapedSearchResult {
    pub title: String,
    pub url: String,
    pub snippet: Option<String>,
}

// Cached regex patterns for HTML parsing
static TITLE_RE: OnceLock<Regex> = OnceLock::new();
static SNIPPET_RE: OnceLock<Regex> = OnceLock::new();
static TAG_RE: OnceLock<Regex> = OnceLock::new();
static BING_RESULT_RE: OnceLock<Regex> = OnceLock::new();
static BING_TITLE_RE: OnceLock<Regex> = OnceLock::new();
static BING_SNIPPET_RE: OnceLock<Regex> = OnceLock::new();
static BAIDU_BLOCK_RE: OnceLock<Regex> = OnceLock::new();
static BAIDU_H3_RE: OnceLock<Regex> = OnceLock::new();
static BAIDU_H3_ANCHOR_RE: OnceLock<Regex> = OnceLock::new();
static BAIDU_MU_RE: OnceLock<Regex> = OnceLock::new();
static BAIDU_NOISE_RE: OnceLock<Regex> = OnceLock::new();

fn get_title_re() -> &'static Regex {
    TITLE_RE.get_or_init(|| {
        Regex::new(r#"<a[^>]*class=\"result__a\"[^>]*href=\"([^\"]+)\"[^>]*>(.*?)</a>"#)
            .expect("title regex pattern is valid")
    })
}

fn get_snippet_re() -> &'static Regex {
    SNIPPET_RE.get_or_init(|| {
        Regex::new(
            r#"<a[^>]*class=\"result__snippet\"[^>]*>(.*?)</a>|<div[^>]*class=\"result__snippet\"[^>]*>(.*?)</div>"#,
        )
        .expect("snippet regex pattern is valid")
    })
}

fn get_tag_re() -> &'static Regex {
    TAG_RE.get_or_init(|| Regex::new(r"<[^>]+>").expect("tag regex pattern is valid"))
}

fn get_bing_result_re() -> &'static Regex {
    BING_RESULT_RE.get_or_init(|| {
        Regex::new(r#"(?is)<li[^>]*class=\"[^\"]*\bb_algo\b[^\"]*\"[^>]*>(.*?)</li>"#)
            .expect("bing result regex pattern is valid")
    })
}

fn get_bing_title_re() -> &'static Regex {
    BING_TITLE_RE.get_or_init(|| {
        Regex::new(r#"(?is)<h2[^>]*>.*?<a[^>]*href=\"([^\"]+)\"[^>]*>(.*?)</a>"#)
            .expect("bing title regex pattern is valid")
    })
}

fn get_bing_snippet_re() -> &'static Regex {
    BING_SNIPPET_RE.get_or_init(|| {
        Regex::new(r#"(?is)<div[^>]*class=\"[^\"]*\bb_caption\b[^\"]*\"[^>]*>.*?<p[^>]*>(.*?)</p>"#)
            .expect("bing snippet regex pattern is valid")
    })
}

/// Parse DuckDuckGo HTML SERP results. Known spam-domain hits are omitted.
pub fn parse_duckduckgo_results(html: &str, max_results: usize) -> Vec<ScrapedSearchResult> {
    let title_re = get_title_re();
    let snippet_re = get_snippet_re();
    let title_caps: Vec<_> = title_re.captures_iter(html).collect();

    let mut results = Vec::new();
    for (idx, cap) in title_caps.iter().enumerate() {
        if results.len() >= max_results {
            break;
        }
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let href = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let title_raw = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let title = normalize_text(title_raw);
        if title.is_empty() {
            continue;
        }
        let url = normalize_duckduckgo_url(href);
        if is_known_spam_url(&url) {
            continue;
        }
        let span_end = title_caps
            .get(idx + 1)
            .and_then(|next| next.get(0))
            .map_or(html.len(), |m| m.start());
        let span = &html[full_match.end()..span_end];
        let snippet = snippet_re
            .captures(span)
            .and_then(|snippet_cap| snippet_cap.get(1).or_else(|| snippet_cap.get(2)))
            .map(|m| normalize_text(m.as_str()))
            .filter(|s| !s.is_empty());

        results.push(ScrapedSearchResult {
            title,
            url,
            snippet,
        });
    }

    results
}

/// Parse Bing HTML SERP results. Known spam-domain hits are omitted.
pub fn parse_bing_results(html: &str, max_results: usize) -> Vec<ScrapedSearchResult> {
    let mut results = Vec::new();
    for cap in get_bing_result_re().captures_iter(html) {
        if results.len() >= max_results {
            break;
        }
        let Some(block) = cap.get(1).map(|m| m.as_str()) else {
            continue;
        };
        let Some(title_cap) = get_bing_title_re().captures(block) else {
            continue;
        };
        let href = title_cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let title_raw = title_cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let title = normalize_text(title_raw);
        if title.is_empty() {
            continue;
        }
        let snippet = get_bing_snippet_re()
            .captures(block)
            .and_then(|snippet_cap| snippet_cap.get(1))
            .map(|m| normalize_text(m.as_str()))
            .filter(|s| !s.is_empty());

        let url = normalize_bing_url(href);
        if is_known_spam_url(&url) {
            continue;
        }
        results.push(ScrapedSearchResult {
            title,
            url,
            snippet,
        });
    }
    results
}

/// Detect DuckDuckGo bot-challenge interstitial HTML.
pub fn is_duckduckgo_challenge(html: &str) -> bool {
    html.contains("anomaly-modal") || html.contains("Unfortunately, bots use DuckDuckGo too")
}

fn get_baidu_block_re() -> &'static Regex {
    BAIDU_BLOCK_RE.get_or_init(|| {
        Regex::new(r#"(?is)<div[^>]*\bclass="[^"]*\bc-container\b[^"]*"[^>]*>"#)
            .expect("baidu block regex pattern is valid")
    })
}

fn get_baidu_h3_re() -> &'static Regex {
    BAIDU_H3_RE.get_or_init(|| {
        Regex::new(r"(?is)<h3[^>]*>(.*?)</h3>").expect("baidu h3 regex pattern is valid")
    })
}

fn get_baidu_h3_anchor_re() -> &'static Regex {
    BAIDU_H3_ANCHOR_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a[^>]*href="([^"]*)"[^>]*>(.*?)</a>"#)
            .expect("baidu h3 anchor regex pattern is valid")
    })
}

fn get_baidu_mu_re() -> &'static Regex {
    BAIDU_MU_RE.get_or_init(|| {
        Regex::new(r#"(?i)\bmu="([^"]+)""#).expect("baidu mu regex pattern is valid")
    })
}

fn get_baidu_noise_re() -> &'static Regex {
    BAIDU_NOISE_RE.get_or_init(|| {
        Regex::new(r"(?is)<!--.*?-->|<script[^>]*>.*?</script>|<style[^>]*>.*?</style>")
            .expect("baidu noise regex pattern is valid")
    })
}

pub fn is_baidu_challenge(html: &str) -> bool {
    html.contains("wappass.baidu.com") || html.contains("百度安全验证") || html.contains("安全验证")
}

pub fn parse_baidu_html_results(html: &str, max_results: usize) -> Vec<ScrapedSearchResult> {
    let blocks: Vec<_> = get_baidu_block_re().find_iter(html).collect();
    let mut results = Vec::new();
    for (index, block_match) in blocks.iter().enumerate() {
        if results.len() >= max_results {
            break;
        }
        let end = blocks
            .get(index + 1)
            .map_or(html.len(), |next| next.start());
        let open_tag = block_match.as_str();
        let block = &html[block_match.start()..end];
        let Some(h3) = get_baidu_h3_re().captures(block) else {
            continue;
        };
        let h3_html = h3.get(1).map(|m| m.as_str()).unwrap_or("");
        let (href, title_html) = match get_baidu_h3_anchor_re().captures(h3_html) {
            Some(anchor) => (
                anchor.get(1).map(|m| m.as_str()).unwrap_or(""),
                anchor.get(2).map(|m| m.as_str()).unwrap_or(""),
            ),
            None => ("", h3_html),
        };
        let title = normalize_text(title_html);
        if title.is_empty() {
            continue;
        }
        let mu = get_baidu_mu_re()
            .captures(open_tag)
            .and_then(|cap| cap.get(1))
            .map(|m| m.as_str());
        let url = normalize_baidu_html_url(mu, href);
        if url.is_empty() || is_known_spam_url(&url) || is_baidu_ad_url(&url) {
            continue;
        }
        let after_h3 = &block[h3.get(0).map_or(0, |m| m.end())..];
        let snippet = baidu_snippet(after_h3).filter(|s| !s.is_empty());
        results.push(ScrapedSearchResult {
            title,
            url,
            snippet,
        });
    }
    results
}

const BAIDU_SNIPPET_MAX_CHARS: usize = 240;

fn baidu_snippet(fragment: &str) -> Option<String> {
    let marker = fragment.find("data-module=\"abstract\"")?;
    let open_end = fragment[marker..]
        .find('>')
        .map(|close| marker + close + 1)?;
    let rest = &fragment[open_end..];
    let region = &rest[..closing_div_offset(rest).unwrap_or(rest.len())];
    let cleaned = normalize_text(&get_baidu_noise_re().replace_all(region, " "));
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(BAIDU_SNIPPET_MAX_CHARS).collect())
}

fn closing_div_offset(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let tag_at = |at: usize, needle: &[u8]| {
        bytes
            .get(at..at + needle.len())
            .is_some_and(|slice| slice.eq_ignore_ascii_case(needle))
    };
    let mut depth = 1usize;
    let mut cursor = 0usize;
    while let Some(relative) = rest[cursor..].find('<') {
        let at = cursor + relative;
        let is_close = tag_at(at, b"</div")
            && bytes
                .get(at + 5)
                .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'>');
        let is_open = tag_at(at, b"<div")
            && bytes
                .get(at + 4)
                .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(*byte, b'>' | b'/'));
        if is_close || is_open {
            if is_close {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            } else {
                depth += 1;
            }
            cursor = rest[at..].find('>').map_or(rest.len(), |gt| at + gt + 1);
        } else {
            cursor = at + 1;
        }
    }
    None
}

fn is_http_or_https_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|parsed| matches!(parsed.scheme(), "http" | "https"))
}

fn normalize_baidu_html_url(mu: Option<&str>, href: &str) -> String {
    if let Some(mu) = mu {
        let decoded = decode_html_entities(mu.trim());
        if is_http_or_https_url(&decoded) {
            return decoded;
        }
    }
    let href = decode_html_entities(href.trim());
    if href.starts_with("//") {
        let candidate = format!("https:{href}");
        return if is_http_or_https_url(&candidate) {
            candidate
        } else {
            String::new()
        };
    }
    if href.starts_with('/') {
        return format!("https://www.baidu.com{href}");
    }
    if is_http_or_https_url(&href) {
        href
    } else {
        String::new()
    }
}

fn is_baidu_ad_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host.eq_ignore_ascii_case("www.baidu.com") && parsed.path().starts_with("/baidu.php")
}

/// Evidence-based filter for the domain family in #964. A broad same-domain
/// ratio is not a spam signal: site-scoped searches and documentation hosts
/// legitimately return many results from one registrable domain.
fn is_known_spam_url(url: &str) -> bool {
    const KNOWN_SPAM_DOMAINS: &[&str] = &["forumgratuit.org"];

    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    KNOWN_SPAM_DOMAINS
        .iter()
        .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

fn normalize_duckduckgo_url(href: &str) -> String {
    let href = decode_html_entities(href);
    let href = href.as_str();
    if let Some(uddg) = extract_query_param(href, "uddg") {
        let decoded = percent_decode(&uddg);
        if !decoded.is_empty() {
            return decoded;
        }
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    if href.starts_with('/') {
        return format!("https://duckduckgo.com{href}");
    }
    href.to_string()
}

/// Normalize a Bing SERP result href, unwrapping `/ck/a?...&u=<base64>` redirects.
pub fn normalize_bing_url(href: &str) -> String {
    // Bing wraps every SERP result URL in a `/ck/a?...&u=<base64>` click-tracking
    // redirect, and in the raw HTML the separators are `&amp;` entities. Without
    // decoding entities first, `extract_query_param` looks for `u` but the actual
    // key is `amp;u`, so the real URL is never recovered and callers receive Bing's
    // tracking URL instead of the cited source. Decode entities before parsing.
    let href = decode_html_entities(href);
    let href = href.as_str();
    if let Some(encoded) = extract_query_param(href, "u") {
        let decoded = percent_decode(&encoded);
        let token = decoded.strip_prefix("a1").unwrap_or(&decoded);
        let mut padded = token.replace('-', "+").replace('_', "/");
        while !padded.len().is_multiple_of(4) {
            padded.push('=');
        }
        if let Ok(bytes) = general_purpose::STANDARD.decode(padded)
            && let Ok(url) = String::from_utf8(bytes)
            && (url.starts_with("http://") || url.starts_with("https://"))
        {
            return url;
        }
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    if href.starts_with('/') {
        return format!("https://www.bing.com{href}");
    }
    href.to_string()
}

fn normalize_text(text: &str) -> String {
    let stripped = strip_html_tags(text);
    let decoded = decode_html_entities(&stripped);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_html_tags(text: &str) -> String {
    get_tag_re().replace_all(text, "").to_string()
}

/// Decode common HTML named and numeric character references.
pub fn decode_html_entities(text: &str) -> String {
    static ENTITY_RE: OnceLock<Regex> = OnceLock::new();
    let re = ENTITY_RE.get_or_init(|| {
        Regex::new(r"&(?:#(\d+)|#x([0-9A-Fa-f]+)|([a-zA-Z]+));").expect("HTML entity regex")
    });

    re.replace_all(text, |caps: &regex::Captures| {
        if let Some(dec) = caps.get(1) {
            return dec
                .as_str()
                .parse::<u32>()
                .ok()
                .and_then(std::char::from_u32)
                .unwrap_or('\u{FFFD}')
                .to_string();
        }
        if let Some(hex) = caps.get(2) {
            return u32::from_str_radix(hex.as_str(), 16)
                .ok()
                .and_then(std::char::from_u32)
                .unwrap_or('\u{FFFD}')
                .to_string();
        }
        let named = caps.get(3).map(|m| m.as_str());
        match named {
            Some("amp") => "&",
            Some("lt") => "<",
            Some("gt") => ">",
            Some("quot") => "\"",
            Some("apos") => "'",
            Some("nbsp") => " ",
            Some("copy") => "\u{00A9}",
            Some("reg") => "\u{00AE}",
            Some("mdash") => "\u{2014}",
            Some("ndash") => "\u{2013}",
            Some("lsquo") => "\u{2018}",
            Some("rsquo") => "\u{2019}",
            Some("ldquo") => "\u{201C}",
            Some("rdquo") => "\u{201D}",
            Some("hellip") => "\u{2026}",
            _ => return caps.get(0).map(|m| m.as_str()).unwrap_or("").to_string(),
        }
        .to_string()
    })
    .to_string()
}

/// Percent-decode a URL component. `+` becomes space (query-string convention).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
            }
            b'+' => out.push(b' '),
            _ => out.push(bytes[i]),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn extract_query_param(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    for part in query.split('&') {
        let mut iter = part.splitn(2, '=');
        let name = iter.next().unwrap_or("");
        if name == key {
            return iter.next().map(str::to_string);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duckduckgo_pairs_snippets_within_each_result_span() {
        let html = r#"
            <a class="result__snippet">Stray leading snippet</a>
            <a class="result__a" href="https://one.example/">One</a>
            <a class="result__a" href="https://two.example/">Two</a>
            <a class="result__snippet">Snippet that belongs to two</a>
            <div class="result__snippet">Extra snippet inside two</div>
        "#;
        let results = parse_duckduckgo_results(html, 5);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "One");
        assert_eq!(results[0].snippet, None);
        assert_eq!(results[1].title, "Two");
        assert_eq!(
            results[1].snippet.as_deref(),
            Some("Snippet that belongs to two")
        );
    }

    #[test]
    fn duckduckgo_uddg_redirect_decodes_html_entities() {
        let html = r#"
            <a class="result__a" href="//duckduckgo.com/l/?kh=-1&amp;uddg=https%3A%2F%2Fexample.com%2Fdocs%3Fa%3D1%26b%3D2">Docs</a>
            <a class="result__snippet">Reference docs</a>
        "#;
        let results = parse_duckduckgo_results(html, 5);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://example.com/docs?a=1&b=2");
        assert_eq!(results[0].snippet.as_deref(), Some("Reference docs"));
    }

    #[test]
    fn percent_decode_does_not_panic_on_multibyte_after_percent() {
        assert_eq!(percent_decode("%中文"), "%中文");
        assert_eq!(percent_decode("%aé"), "%aé");
        assert_eq!(percent_decode("100%中%20ok"), "100%中 ok");
    }

    // Regression guard: Bing /ck/a redirect hrefs are HTML-entity-encoded
    // (`&amp;`). normalize_bing_url must decode entities before extracting the
    // `u=` base64 payload, otherwise the real URL is never recovered and the
    // result remains a Bing tracking URL instead of the cited source.
    #[test]
    fn bing_ckurl_with_html_entities_decodes_real_url() {
        let href = "https://www.bing.com/ck/a?!&amp;&amp;p=abc&amp;u=a1aHR0cHM6Ly9ydXN0LWxhbmcub3JnLw&amp;ntb=1";
        assert_eq!(normalize_bing_url(href), "https://rust-lang.org/");
    }

    #[test]
    fn parses_bing_results_and_decodes_redirect_url() {
        let html = r#"
            <ol>
              <li class="b_algo">
                <h2><a href="https://www.bing.com/ck/a?u=a1aHR0cHM6Ly9leGFtcGxlLmNvbS9wYXRoP3E9MQ">Example &amp; Result</a></h2>
                <div class="b_caption"><p>A <strong>useful</strong> snippet.</p></div>
              </li>
            </ol>
        "#;

        let results = parse_bing_results(html, 5);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Example & Result");
        assert_eq!(results[0].url, "https://example.com/path?q=1");
        assert_eq!(results[0].snippet.as_deref(), Some("A useful snippet."));
    }

    #[test]
    fn parses_duckduckgo_results() {
        let html = r#"
            <a class="result__a" href="https://example.com/rust">Rust &amp; async</a>
            <a class="result__snippet">A <b>useful</b> snippet.</a>
            <a class="result__a" href="//docs.rs/tokio">Tokio</a>
            <div class="result__snippet">Runtime docs</div>
        "#;
        let results = parse_duckduckgo_results(html, 5);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Rust & async");
        assert_eq!(results[0].url, "https://example.com/rust");
        assert_eq!(results[0].snippet.as_deref(), Some("A useful snippet."));
        assert_eq!(results[1].url, "https://docs.rs/tokio");
    }

    #[test]
    fn known_spam_filter_is_domain_specific() {
        assert!(is_known_spam_url("https://astralia.forumgratuit.org/page1"));
        assert!(!is_known_spam_url("https://forumgratuit.org.example/a"));
        assert!(!is_known_spam_url("https://docs.example.com/a"));
    }

    #[test]
    fn legitimate_same_domain_results_are_preserved() {
        let html = r#"
            <a class="result__a" href="https://docs.example.com/a">A</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://docs.example.com/b">B</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://docs.example.com/c">C</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://docs.example.com/d">D</a>
            <a class="result__snippet">s</a>
        "#;
        assert_eq!(parse_duckduckgo_results(html, 10).len(), 4);
    }

    #[test]
    fn public_suffix_and_private_suffix_hosts_are_not_misgrouped() {
        let html = r#"
            <a class="result__a" href="https://alpha.example.co.uk/a">A</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://beta.example.co.uk/b">B</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://alice.github.io/c">C</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://bob.github.io/d">D</a>
            <a class="result__snippet">s</a>
        "#;
        assert_eq!(parse_duckduckgo_results(html, 10).len(), 4);
    }

    #[test]
    fn max_results_three_keeps_legitimate_same_domain_results() {
        let html = r#"
            <a class="result__a" href="https://docs.example.com/a">A</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://docs.example.com/b">B</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://docs.example.com/c">C</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://docs.example.com/d">D</a>
            <a class="result__snippet">s</a>
        "#;
        assert_eq!(parse_duckduckgo_results(html, 3).len(), 3);
    }

    #[test]
    fn parse_duckduckgo_filters_known_spam_domain() {
        // Shared path used by web_run and web_search: known spam → empty.
        let html = r#"
            <a class="result__a" href="https://astralia.forumgratuit.org/a">A</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://russia.forumgratuit.org/b">B</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://other.forumgratuit.org/c">C</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://hello.forumgratuit.org/d">D</a>
            <a class="result__snippet">s</a>
            <a class="result__a" href="https://world.forumgratuit.org/e">E</a>
            <a class="result__snippet">s</a>
        "#;
        assert!(parse_duckduckgo_results(html, 10).is_empty());
    }

    #[test]
    fn parse_bing_filters_known_spam_domain() {
        let html = r#"
            <ol>
              <li class="b_algo">
                <h2><a href="https://astralia.forumgratuit.org/a">A</a></h2>
                <div class="b_caption"><p>s</p></div>
              </li>
              <li class="b_algo">
                <h2><a href="https://russia.forumgratuit.org/b">B</a></h2>
                <div class="b_caption"><p>s</p></div>
              </li>
              <li class="b_algo">
                <h2><a href="https://other.forumgratuit.org/c">C</a></h2>
                <div class="b_caption"><p>s</p></div>
              </li>
              <li class="b_algo">
                <h2><a href="https://hello.forumgratuit.org/d">D</a></h2>
                <div class="b_caption"><p>s</p></div>
              </li>
              <li class="b_algo">
                <h2><a href="https://world.forumgratuit.org/e">E</a></h2>
                <div class="b_caption"><p>s</p></div>
              </li>
            </ol>
        "#;
        assert!(parse_bing_results(html, 10).is_empty());
    }

    #[test]
    fn decode_html_entities_handles_named_entities() {
        assert_eq!(decode_html_entities("&amp;"), "&");
        assert_eq!(decode_html_entities("&lt;"), "<");
        assert_eq!(decode_html_entities("&gt;"), ">");
        assert_eq!(decode_html_entities("&quot;"), "\"");
        assert_eq!(decode_html_entities("&apos;"), "'");
        assert_eq!(decode_html_entities("&nbsp;"), " ");
        assert_eq!(decode_html_entities("&copy;"), "\u{00A9}");
        assert_eq!(decode_html_entities("&mdash;"), "\u{2014}");
    }

    #[test]
    fn decode_html_entities_handles_decimal_numeric_references() {
        assert_eq!(decode_html_entities("&#65;"), "A");
        assert_eq!(decode_html_entities("&#60;"), "<");
        assert_eq!(decode_html_entities("&#8211;"), "\u{2013}");
    }

    #[test]
    fn decode_html_entities_handles_hex_numeric_references() {
        assert_eq!(decode_html_entities("&#x41;"), "A");
        assert_eq!(decode_html_entities("&#x3C;"), "<");
        assert_eq!(decode_html_entities("&#x2014;"), "\u{2014}");
    }

    #[test]
    fn decode_html_entities_passthrough_unknown() {
        assert_eq!(decode_html_entities("&unknown;"), "&unknown;");
    }

    #[test]
    fn decode_html_entities_mixed_content() {
        let input = "Hello &amp; welcome to &quot;Rust&apos;s world&quot; &mdash; enjoy!";
        let expected = "Hello & welcome to \"Rust's world\" \u{2014} enjoy!";
        assert_eq!(decode_html_entities(input), expected);
    }

    #[test]
    fn percent_decode_handles_utf8_multibyte_sequences() {
        // Percent-encoded CJK: %E4%B8%AA%E4%BA%BA = 个人 (each glyph is 3 UTF-8 bytes).
        assert_eq!(percent_decode("Hello %E4%B8%AA%E4%BA%BA"), "Hello 个人");
        assert_eq!(percent_decode("%E7%B4%A0%E6%9D%90"), "素材");
        // Percent-encoded UTF-8 inside a URL path (DuckDuckGo `uddg=` redirect shape).
        assert_eq!(
            percent_decode("https://example.com/%E9%A1%B5%E9%9D%A2"),
            "https://example.com/页面"
        );
        // Raw UTF-8 in the input passes through unchanged.
        assert_eq!(percent_decode("查询 keyword"), "查询 keyword");
        // Query-string convention: `+` becomes space; `%20` becomes space.
        assert_eq!(percent_decode("foo+bar%20baz"), "foo bar baz");
    }

    #[test]
    fn is_duckduckgo_challenge_detects_interstitial() {
        assert!(is_duckduckgo_challenge(
            "Unfortunately, bots use DuckDuckGo too."
        ));
        assert!(is_duckduckgo_challenge(
            r#"<div class="anomaly-modal">challenge</div>"#
        ));
        assert!(!is_duckduckgo_challenge(
            r#"<a class="result__a" href="https://example.com">ok</a>"#
        ));
    }

    #[test]
    fn parses_baidu_html_results_skips_cards_and_reads_mu() {
        let html = r#"
            <div class="result c-container xpath-log new-pmd" mu="https://docs.example.com/guide">
              <h3 class="cosc-title"><a href="http://www.baidu.com/link?url=abc">Example <em>Guide</em></a></h3>
              <div data-module="abstract" class="content-gap_3jlQr">
                A concise <b>summary</b> of the guide.
                <script>var track = 1;</script>
              </div>
              <div class="extra">Copied footer</div>
            </div>
            <div class="result-op c-container" mu="http://nourl.ubs.baidu.com/279">
              <div>Card without a heading</div>
            </div>
            <div class="result c-container" mu="https://no-abstract.example.com/page">
              <h3><a href="/link?url=xyz">No abstract</a></h3>
            </div>
        "#;
        let results = parse_baidu_html_results(html, 10);

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Example Guide");
        assert_eq!(results[0].url, "https://docs.example.com/guide");
        assert_eq!(
            results[0].snippet.as_deref(),
            Some("A concise summary of the guide.")
        );
        assert_eq!(results[1].title, "No abstract");
        assert_eq!(results[1].url, "https://no-abstract.example.com/page");
        assert_eq!(results[1].snippet, None);
    }

    #[test]
    fn baidu_html_url_falls_back_to_href_when_mu_is_missing() {
        let html = r#"
            <div class="c-container">
              <h3><a href="//example.com/from-href">Fallback</a></h3>
              <div data-module="abstract">Snippet.</div>
            </div>
        "#;
        let results = parse_baidu_html_results(html, 5);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://example.com/from-href");
    }

    #[test]
    fn parses_baidu_html_results_skips_promoted_baidu_redirects() {
        let html = r#"
            <div class="result c-container" mu="https://www.baidu.com/baidu.php?url=abc">
              <h3><a href="http://www.baidu.com/baidu.php?url=abc">Sponsored Card</a></h3>
            </div>
            <div class="result c-container">
              <h3><a href="https://www.baidu.com/baidu.php?url=def">Sponsored Without mu</a></h3>
            </div>
            <div class="result c-container xpath-log new-pmd" mu="https://docs.example.com/guide">
              <h3><a href="http://www.baidu.com/link?url=xyz">Organic Hit</a></h3>
              <div data-module="abstract">Real result.</div>
            </div>
        "#;
        let results = parse_baidu_html_results(html, 5);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Organic Hit");
        assert_eq!(results[0].url, "https://docs.example.com/guide");
    }

    #[test]
    fn baidu_html_url_rejects_non_http_schemes() {
        let html = r#"
            <div class="c-container">
              <h3><a href="javascript:alert(1)">JS Link</a></h3>
              <div data-module="abstract">Bad.</div>
            </div>
            <div class="c-container">
              <h3><a href="data:text/html,<h1>hi</h1>">Data Link</a></h3>
              <div data-module="abstract">Bad.</div>
            </div>
            <div class="c-container">
              <h3><a href="file:///etc/passwd">File Link</a></h3>
              <div data-module="abstract">Bad.</div>
            </div>
            <div class="c-container">
              <h3><a href="JAVASCRIPT:void(0)">Upper JS Link</a></h3>
              <div data-module="abstract">Bad.</div>
            </div>
            <div class="c-container">
              <h3><a href="https://safe.example/page">Safe Link</a></h3>
              <div data-module="abstract">Good.</div>
            </div>
        "#;
        let results = parse_baidu_html_results(html, 10);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].url, "https://safe.example/page");
    }

    #[test]
    fn is_baidu_challenge_detects_verification_interstitial() {
        assert!(is_baidu_challenge(
            r#"<html><body>百度安全验证</body></html>"#
        ));
        assert!(is_baidu_challenge(
            r#"<a href="https://wappass.baidu.com/static/captcha/tuxing.html">"#
        ));
        assert!(!is_baidu_challenge(
            r#"<div class="result c-container"><h3>正常结果</h3></div>"#
        ));
    }
}
