const ALLOWED_SITE_ORIGINS = new Set([
  "https://codewhale.net",
  "https://www.codewhale.net",
]);

function isLoopbackHost(hostname: string): boolean {
  return hostname === "localhost" || hostname === "127.0.0.1" || hostname === "[::1]";
}

export function isAllowedSiteOrigin(
  request: Request,
  development = process.env.NODE_ENV === "development",
): boolean {
  const secFetchSite = request.headers.get("sec-fetch-site");
  if (secFetchSite !== null && secFetchSite !== "same-origin") return false;

  const origin = request.headers.get("origin");
  if (!origin) return false;
  try {
    const requestUrl = new URL(request.url);
    const incoming = new URL(origin);
    if (incoming.origin !== origin) return false;
    if (development && isLoopbackHost(requestUrl.hostname) && origin === requestUrl.origin) {
      return incoming.protocol === "http:" || incoming.protocol === "https:";
    }
    return ALLOWED_SITE_ORIGINS.has(origin);
  } catch {
    return false;
  }
}

export function hasJsonContentType(headers: Pick<Headers, "get">): boolean {
  const raw = headers.get("content-type");
  if (!raw || raw.includes(",")) return false;
  const mediaType = raw.split(";", 1)[0]?.trim().toLowerCase();
  return mediaType === "application/json";
}
