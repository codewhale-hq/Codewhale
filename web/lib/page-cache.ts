const PAGE_TYPE = /^(?:text\/html|text\/x-component)\b/i;

/**
 * OpenNext marks timed pages `stale-while-revalidate` for a month. Browsers can
 * follow that too and, after a deploy, reuse a saved page or preload from the old
 * build, whose scripts and styles are gone. Make them check with the site first.
 */
export function revalidatePageInBrowser(response: Response): Response {
  const cacheControl = response.headers.get("cache-control") ?? "";
  const contentType = response.headers.get("content-type") ?? "";
  const isPage = response.status === 304 || PAGE_TYPE.test(contentType);
  if (!isPage || !/\bstale-while-revalidate\b/i.test(cacheControl)) return response;
  const revalidated = new Response(response.body, response);
  revalidated.headers.set("cache-control", "public, max-age=0, must-revalidate");
  return revalidated;
}
