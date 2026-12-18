"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { usePathname } from "next/navigation";
import { readBoundedBody } from "@/lib/bounded-body";
import { Icon } from "./icon";

export function docsMarkdownSlug(
  pathname: string,
  locale: string,
  availableSlugs: readonly string[],
): string | null {
  const normalized = pathname.replace(/\/+$/, "");
  const prefix = `/${locale}/docs/`;
  if (!normalized.startsWith(prefix)) return null;
  const slug = normalized.slice(prefix.length);
  if (!slug || slug.includes("/")) return null;
  return availableSlugs.includes(slug) ? slug : null;
}

export function DocsCopyMarkdown({
  locale,
  availableSlugs,
  copiedLabel = "Copied",
}: {
  locale: string;
  availableSlugs: readonly string[];
  copiedLabel?: string;
}) {
  const pathname = usePathname();
  const slug = docsMarkdownSlug(pathname, locale, availableSlugs);
  const [copiedSlug, setCopiedSlug] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const cache = useRef<Map<string, string>>(new Map());
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const copied = slug !== null && copiedSlug === slug;

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );

  const copy = useCallback(async () => {
    if (!slug || busy || typeof navigator === "undefined" || !navigator.clipboard) return;
    setBusy(true);
    try {
      let markdown = cache.current.get(slug);
      if (markdown === undefined) {
        const response = await fetch(`/docs-markdown/${encodeURIComponent(slug)}.md`, {
          credentials: "omit",
          referrerPolicy: "no-referrer",
          signal: AbortSignal.timeout(8000),
        });
        if (!response.ok) return;
        const bytes = await readBoundedBody(response, 2 * 1024 * 1024);
        markdown = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
        cache.current.set(slug, markdown);
      }
      await navigator.clipboard.writeText(markdown);
      setCopiedSlug(slug);
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopiedSlug(null), 1400);
    } catch {
      setCopiedSlug(null);
    } finally {
      setBusy(false);
    }
  }, [slug, busy]);

  if (!slug) return null;

  const copyLabel = locale === "zh" ? "复制 Markdown" : "Copy Markdown";
  const copiedWord = copiedLabel.replace(/\s*✓\s*$/u, "");

  return (
    <div className="docs-copy-markdown">
      <button
        type="button"
        onClick={() => void copy()}
        disabled={busy}
        data-copied={copied}
        className="btn btn-sm docs-copy-markdown-btn"
      >
        <Icon name={copied ? "check" : "copy"} className="icon" />
        <span>{copied ? copiedWord : copyLabel}</span>
      </button>
      <span className="sr-only" aria-live="polite">
        {copied ? copiedWord : ""}
      </span>
    </div>
  );
}
