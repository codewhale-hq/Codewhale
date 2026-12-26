const CANONICAL_HOST = "codewhale.net";
const SITE_HOSTS = new Set([CANONICAL_HOST, `www.${CANONICAL_HOST}`]);

const BASELINE_CSP = "frame-ancestors 'none'; object-src 'none'; base-uri 'self'";

const SECURITY_HEADERS: Readonly<Record<string, string>> = {
  "X-Frame-Options": "DENY",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "strict-origin-when-cross-origin",
  "Permissions-Policy": "camera=(), microphone=(), geolocation=(), interest-cohort=()",
  "Strict-Transport-Security": "max-age=63072000; includeSubDomains; preload",
  "Content-Security-Policy": BASELINE_CSP,
};

export function applySecurityHeadersToHeaders(headers: Headers): Headers {
  for (const [k, v] of Object.entries(SECURITY_HEADERS)) headers.set(k, v);
  return headers;
}

export function canonicalOriginRedirectUrl(requestUrl: URL, headers: Headers): URL | null {
  const host = headers.get("host") || requestUrl.host;
  if (!host) return null;
  const bare = host.split(":")[0].toLowerCase();
  if (!SITE_HOSTS.has(bare)) return null;
  const forwardedProto = headers.get("x-forwarded-proto")?.split(",")[0].trim().toLowerCase();
  const insecure = requestUrl.protocol === "http:" || forwardedProto === "http";
  if (bare === CANONICAL_HOST && !insecure) return null;
  const url = new URL(requestUrl.href);
  url.protocol = "https:";
  url.host = CANONICAL_HOST;
  url.port = "";
  return url;
}
