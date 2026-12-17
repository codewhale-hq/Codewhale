use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

/// Wall-clock bound for one pre-flight DNS resolution. The resolution runs
/// before the guarded request (and once per redirect), so a hung resolver
/// would otherwise stall the tool far beyond the documented request timeout
/// envelope of the calling fetch tool.
pub const DNS_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default)]
pub struct PublicAddressResolver;

impl reqwest::dns::Resolve for PublicAddressResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::time::timeout(
                DNS_PREFLIGHT_TIMEOUT,
                tokio::net::lookup_host((host.as_str(), 0u16)),
            )
            .await
            .map_err(|_| format!("timed out resolving {host}"))?
            .map_err(|error| format!("could not resolve {host}: {error}"))?
            .collect();
            if let Some(addr) = addrs.iter().find(|addr| is_restricted_ip(&addr.ip())) {
                return Err(format!(
                    "{host} resolved to restricted address {} (private/loopback/link-local/metadata); registry-admitted providers must resolve to public addresses",
                    addr.ip()
                )
                .into());
            }
            if addrs.is_empty() {
                return Err(format!("{host} resolved to no addresses").into());
            }
            let addrs: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(addrs)
        })
    }
}

const CLOUD_METADATA_V4: [Ipv4Addr; 4] = [
    Ipv4Addr::new(169, 254, 169, 254),
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(168, 63, 129, 16),
    Ipv4Addr::new(192, 0, 0, 192),
];

const CLOUD_METADATA_V6: [Ipv6Addr; 2] = [
    Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254),
    Ipv6Addr::new(0xfd20, 0x00ce, 0, 0, 0, 0, 0, 0x0254),
];

/// Check if an IP address is loopback, private, link-local, cloud-metadata,
/// multicast, or reserved — all addresses that should not be reachable via
/// an LLM-initiated fetch request (SSRF prevention).
pub fn is_restricted_ip(ip: &IpAddr) -> bool {
    if is_cloud_metadata_ip(ip) {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.octets()[0] == 0
                // 100.64.0.0/10 — Carrier-grade NAT (CGNAT / shared address space)
                || matches!(v4.octets(), [100, 64..=127, ..])
                // 198.18.0.0/15 — IETF benchmark testing
                || matches!(v4.octets(), [198, 18..=19, ..])
                // 240.0.0.0/4 — reserved (former Class E)
                || v4.octets()[0] >= 240
        }
        IpAddr::V6(v6) => {
            // IPv4-mapped IPv6 addresses (::ffff:a.b.c.d) are refused whole, so
            // ::ffff:127.0.0.1 and the like cannot bypass the IPv4 rules.
            if v6.is_unspecified() || matches!(v6.segments(), [0, 0, 0, 0, 0, 0xffff, ..]) {
                return true;
            }
            // A translator on the path reaches the embedded IPv4 target, so a
            // prefix must not hide a restricted address.
            if embedded_ipv4(*v6)
                .iter()
                .any(|v4| is_restricted_ip(&IpAddr::V4(*v4)))
            {
                return true;
            }
            v6.is_loopback()
                || v6.is_multicast()
                || matches!(v6.segments(), [0xfc00..=0xfdff, ..]) // ULA fc00::/7
                || matches!(v6.segments(), [0xfe80..=0xfebf, ..]) // Link-local fe80::/10
                || matches!(v6.segments(), [0xfec0..=0xfeff, ..]) // Site-local fec0::/10
                || matches!(v6.segments(), [0x2002, ..]) // 6to4 2002::/16
                || matches!(v6.segments(), [0x2001, 0x0000, ..]) // Teredo 2001::/32
                || matches!(v6.segments(), [0, 0, 0, 0, 0, 0, ..]) // IPv4-compatible ::a.b.c.d
                || matches!(v6.segments(), [0, 0, 0, 0, 0xffff, 0, ..])
        }
    }
}

fn local_use_nat64_ipv4_layouts(v6: Ipv6Addr) -> Option<[Ipv4Addr; 4]> {
    if !matches!(v6.segments(), [0x0064, 0xff9b, 0x0001, ..]) {
        return None;
    }
    let o = v6.octets();
    Some([
        Ipv4Addr::new(o[6], o[7], o[9], o[10]),
        Ipv4Addr::new(o[7], o[9], o[10], o[11]),
        Ipv4Addr::new(o[9], o[10], o[11], o[12]),
        Ipv4Addr::new(o[12], o[13], o[14], o[15]),
    ])
}

pub fn is_cloud_metadata_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local() || CLOUD_METADATA_V4.contains(v4),
        IpAddr::V6(v6) => {
            matches!(v6.segments(), [0xfe80..=0xfebf, ..])
                || CLOUD_METADATA_V6.contains(v6)
                || embedded_ipv4(*v6)
                    .iter()
                    .any(|v4| is_cloud_metadata_ip(&IpAddr::V4(*v4)))
                || local_use_nat64_ipv4_layouts(*v6)
                    .into_iter()
                    .flatten()
                    .any(|v4| is_cloud_metadata_ip(&IpAddr::V4(v4)))
        }
    }
}

pub fn embedded_ipv4_addrs(v6: Ipv6Addr) -> Vec<Ipv4Addr> {
    let mut addrs = embedded_ipv4(v6);
    if let Some(local_nat64) = local_use_nat64_ipv4_layouts(v6) {
        addrs.extend(local_nat64);
    }
    addrs
}

fn embedded_ipv4(v6: Ipv6Addr) -> Vec<Ipv4Addr> {
    let octets = v6.octets();
    let tail = Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]);
    let from_halves = |high: u16, low: u16| {
        Ipv4Addr::new((high >> 8) as u8, high as u8, (low >> 8) as u8, low as u8)
    };
    match v6.segments() {
        [0, 0, 0, 0, 0, 0xffff, ..] | [0, 0, 0, 0, 0xffff, 0, ..] | [0, 0, 0, 0, 0, 0, ..] => {
            vec![tail]
        }
        [0x0064, 0xff9b, 0, 0, 0, 0, ..] => vec![tail],
        [0x0064, 0xff9b, 0x0001, 0, 0, 0, ..] => vec![tail],
        [0x0064, 0xff9b, 0x0001, a, b, c, d, e] => {
            let layout_48 = Ipv4Addr::new((a >> 8) as u8, a as u8, b as u8, (c >> 8) as u8);
            if d | e == 0 {
                vec![layout_48]
            } else {
                vec![layout_48, tail]
            }
        }
        [0x2002, high, low, ..] => vec![from_halves(high, low)],
        [
            0x2001,
            0x0000,
            server_high,
            server_low,
            _,
            _,
            client_high,
            client_low,
        ] => {
            vec![
                from_halves(server_high, server_low),
                from_halves(!client_high, !client_low),
            ]
        }
        _ => Vec::new(),
    }
}

pub fn is_localhost_name(bare: &str) -> bool {
    bare == "localhost" || bare == "localhost.localdomain" || bare.ends_with(".localhost")
}

/// Normalize a host for matching: lowercase, trim whitespace, strip a single
/// trailing dot (FQDN form), and strip a leading `*.` or `.` for entries that
/// are written that way in config (we treat both as subdomain wildcards on
/// the *match* side, but on input normalization we keep the leading dot so
/// `host_matches` can detect the wildcard intent).
pub fn normalize_host(host: &str) -> String {
    let trimmed = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let (wildcard, name) = match trimmed.strip_prefix("*.") {
        Some(rest) => (".", rest),
        None => match trimmed.strip_prefix('.') {
            Some(rest) => (".", rest),
            None => ("", trimmed.as_str()),
        },
    };
    if wildcard.is_empty() {
        let unbracketed = name
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(name);
        if let Ok(v6) = unbracketed.parse::<std::net::Ipv6Addr>() {
            return v6.to_string();
        }
    }
    // Only a bare host goes through the URL parser: an entry with URL syntax
    // in it would otherwise turn into a different host (`例子.com@evil.com`
    // into `evil.com`), so it keeps matching nothing, as it did before.
    if name.is_ascii()
        || name.contains(['@', '/', '\\', '?', '#', ':'])
        || name.chars().any(char::is_whitespace)
    {
        return format!("{wildcard}{name}");
    }
    let ascii = reqwest::Url::parse(&format!("http://{name}/"))
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_end_matches('.').to_owned())
        })
        .unwrap_or_else(|| name.to_string());
    format!("{wildcard}{ascii}")
}

/// Match a single allow/deny entry against an already-normalized host.
pub fn host_matches(entry: &str, normalized_host: &str) -> bool {
    let entry_norm = normalize_host(entry);
    if let Some(suffix) = entry_norm.strip_prefix('.') {
        // Wildcard subdomain rule. Match any host ending in `.suffix`, but
        // *not* the bare `suffix` itself (per spec).
        if suffix.is_empty() || normalized_host.parse::<IpAddr>().is_ok() {
            return false;
        }
        normalized_host.ends_with(&format!(".{suffix}"))
    } else {
        entry_norm == normalized_host
    }
}
