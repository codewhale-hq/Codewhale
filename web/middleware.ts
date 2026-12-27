import { NextRequest, NextResponse } from "next/server";
import { detectLocaleFromHeaders } from "@/lib/i18n/detect";
import { pathLocale, replacePathLocale } from "@/lib/i18n/path";
import { routeRedirect } from "@/lib/route-redirects";
import {
  canonicalPublicAuthPath,
  publicAuthCallbackDestination,
} from "@/lib/public-auth-routes";
import {
  applySecurityHeadersToHeaders,
  canonicalOriginRedirectUrl,
} from "@/lib/security-headers";

const COOKIE = "NEXT_LOCALE";

function applySecurityHeaders(res: NextResponse): NextResponse {
  applySecurityHeadersToHeaders(res.headers);
  return res;
}

/**
 * The one host this site is indexed under. `www` is also bound to this worker
 * as a custom domain, so without this guard the entire site answers on two
 * hosts and every page has a duplicate URL a crawler can reach.
 *
 * This runs before the locale and static-asset branches on purpose: the
 * canonical host has to win for assets and API routes too, or a `www` page
 * keeps pulling subresources from `www` after the document moved.
 */
function canonicalOriginRedirect(req: NextRequest): NextResponse | null {
  const url = canonicalOriginRedirectUrl(new URL(req.nextUrl.href), req.headers);
  if (!url) return null;
  // 308, not 301: clients may turn a 301'd POST (the admin login and post
  // forms) into a GET and drop its body. 308 keeps the method and body and is
  // still a permanent move for crawlers.
  return NextResponse.redirect(url, 308);
}

function routeAliasRedirect(req: NextRequest): NextResponse | null {
  const segments = req.nextUrl.pathname.split("/").filter(Boolean);
  const existing = pathLocale(req.nextUrl.pathname);
  const rest = existing ? segments.slice(1) : segments;
  if (rest.length !== 1) return null;
  const target = routeRedirect(rest[0]);
  if (!target) return null;
  const locale =
    existing ??
    detectLocaleFromHeaders(req.cookies.get(COOKIE)?.value, req.headers.get("accept-language"));
  const [path, hash] = target.to.split("#");
  const url = req.nextUrl.clone();
  url.pathname = `/${locale}${path}`;
  url.hash = hash ? `#${hash}` : "";
  const res = NextResponse.redirect(url, target.status);
  res.cookies.set(COOKIE, locale, { path: "/", maxAge: 60 * 60 * 24 * 365 });
  return res;
}

export function middleware(req: NextRequest) {
  const { pathname } = req.nextUrl;

  const canonical = canonicalOriginRedirect(req);
  if (canonical) return applySecurityHeaders(canonical);

  // Skip API routes, static files, _next, and the dot-less metadata route
  // for the shared OG image (but still apply security headers).
  if (
    pathname.startsWith("/api/") ||
    pathname.startsWith("/_next/") ||
    pathname === "/opengraph-image" ||
    pathname.includes(".")
  ) {
    return applySecurityHeaders(NextResponse.next());
  }

  // Auth callbacks belong on the CWC app. Locale-prefixing them produced
  // `/en/auth/callback` 404s (#5767). Preserve the query string.
  const callback = publicAuthCallbackDestination(req.nextUrl);
  if (callback) {
    return applySecurityHeaders(NextResponse.redirect(callback, 307));
  }

  // `/login` and `/register` are aliases for the public sign-in page.
  // Fold them before locale detection so `/login` becomes `/en/signin`
  // instead of `/en/login` (which has no page).
  const canonicalAuth = canonicalPublicAuthPath(pathname);
  if (canonicalAuth && canonicalAuth !== pathname) {
    const url = req.nextUrl.clone();
    url.pathname = canonicalAuth;
    return applySecurityHeaders(NextResponse.redirect(url, 308));
  }

  const alias = routeAliasRedirect(req);
  if (alias) return applySecurityHeaders(alias);

  // Check if locale is already in path (`pt-BR` is one segment).
  const existing = pathLocale(pathname);
  if (existing) {
    // A miscased prefix names the same route, so fold `/pt-br/install` onto
    // `/pt-BR/install` instead of letting it reach the bare-path branch
    // below, which would redirect to `/en/pt-br/install` — a 404. One
    // canonical spelling also keeps a single URL in the index.
    const canonicalPath = replacePathLocale(pathname, existing);
    let res: NextResponse;
    if (canonicalPath === pathname) {
      res = NextResponse.next();
    } else {
      const url = req.nextUrl.clone();
      url.pathname = canonicalPath;
      res = NextResponse.redirect(url, 308);
    }
    res.cookies.set(COOKIE, existing, { path: "/", maxAge: 60 * 60 * 24 * 365 });
    return applySecurityHeaders(res);
  }

  // Redirect bare paths to the detected locale (deterministic: cookie, then
  // Accept-Language full-tag/primary-subtag matching, then the default).
  const locale = detectLocaleFromHeaders(
    req.cookies.get(COOKIE)?.value,
    req.headers.get("accept-language"),
  );
  const url = req.nextUrl.clone();
  url.pathname = `/${locale}${pathname}`;
  const res = NextResponse.redirect(url);
  res.cookies.set(COOKIE, locale, { path: "/", maxAge: 60 * 60 * 24 * 365 });
  return applySecurityHeaders(res);
}

export const config = {
  // Match everything so security headers apply globally; the function
  // bypasses redirect/locale logic for /_next, /api, and dotted paths.
  matcher: ["/:path*"],
};
