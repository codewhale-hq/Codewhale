"use client";

import Link from "next/link";
import type { HomePlatform } from "@/lib/home-platform";
import { useHomePlatform } from "./use-home-platform";

export interface DesktopHeroDownloadProps {
  mac: readonly { url: string; label: string }[];
  macNote: string;
  linux: { aptHref: string | null; aptLabel: string; appImageUrl: string | null; appImageLabel: string; note: string } | null;
  windows: { href: string; label: string; note: string; file?: boolean; lang?: string };
  all: { href: string; label: string; more: string; note: string };
}

export function DesktopHeroDownload(props: DesktopHeroDownloadProps) {
  return <DesktopHeroDownloadView {...props} platform={useHomePlatform()} />;
}

export function DesktopHeroDownloadView({ mac, macNote, linux, windows, all, platform }: DesktopHeroDownloadProps & { platform: HomePlatform | null }) {
  let actions = (
    <a href={all.href} className="btn btn-primary btn-lg">
      {all.label}
    </a>
  );
  let note = all.note;
  let more = false;

  if (platform === null || platform === "macos") {
    actions = (
      <>
        {mac.map((download, index) => (
          <a key={download.url} href={download.url} className={`btn btn-lg ${index === 0 ? "btn-primary" : "btn-secondary"}`} rel="noopener">
            {download.label}
          </a>
        ))}
      </>
    );
    note = macNote;
    more = true;
  } else if (platform === "linux-x64" && linux && (linux.aptHref || linux.appImageUrl)) {
    actions = (
      <>
        {linux.aptHref ? (
          <a href={linux.aptHref} className="btn btn-primary btn-lg">
            {linux.aptLabel}
          </a>
        ) : null}
        {linux.appImageUrl ? (
          <a href={linux.appImageUrl} className={`btn btn-lg ${linux.aptHref ? "btn-secondary" : "btn-primary"}`} rel="noopener">
            {linux.appImageLabel}
          </a>
        ) : null}
      </>
    );
    note = linux.note;
    more = true;
  } else if (platform === "windows") {
    actions = windows.file ? (
      <a href={windows.href} className="btn btn-primary btn-lg" rel="noopener" lang={windows.lang}>
        {windows.label}
      </a>
    ) : (
      <Link href={windows.href} className="btn btn-primary btn-lg">
        {windows.label}
      </Link>
    );
    note = windows.note;
    more = true;
  }

  return (
    <div className="dapp-get" data-platform={platform ?? "neutral"}>
      <p className="dapp-get-actions">{actions}</p>
      <p className="dapp-get-note">{note}</p>
      {more ? (
        <a href={all.href} className="dapp-more">
          {all.more}
        </a>
      ) : null}
    </div>
  );
}
