"use client";

import Link from "next/link";
import type { ReactNode } from "react";
import type { DesktopArch, DesktopDownload, LinuxDownloads } from "@/lib/desktop-release";
import type { HomePlatform } from "@/lib/home-platform";
import { HeroInstall, type HeroInstallTab } from "./hero-install";
import { useHomePlatform } from "./use-home-platform";

export interface HeroTerminalBoxProps {
  locale: string;
  installAria: string;
  copy: string;
  copied: string;
  installNote: string | null;
  readTheCode: string;
  codeUrl: string;
  initialTab?: HeroInstallTab;
}

export function HeroTerminalBox({ locale, installAria, copy, copied, installNote, readTheCode, codeUrl, initialTab }: HeroTerminalBoxProps) {
  return (
    <div className="home-install">
      <HeroInstall locale={locale} ariaLabel={installAria} copyLabel={copy} copiedLabel={copied} initialTab={initialTab} />
      <p className="home-version">
        {installNote ? <span>{installNote}</span> : null}
        <a href={codeUrl} className="home-version-link">
          {readTheCode}
        </a>
      </p>
    </div>
  );
}

export interface HeroGetStartedText {
  downloadMacos: string;
  downloadAptTitle: string;
  downloadAppImage: string;
  macNote: string;
  linuxNote: string | null;
  windowsNote: string;
  windowsDownload?: { href: string; label: string; note: string; lang: string } | null;
  desktopLink: string;
  preferTerminal: string;
  archName: Record<DesktopArch, string>;
}

export interface HeroGetStartedProps {
  id: string;
  locale: string;
  downloads: readonly DesktopDownload[];
  linux: LinuxDownloads | null;
  text: HeroGetStartedText;
  terminal: Omit<HeroTerminalBoxProps, "initialTab" | "locale">;
}

export function HeroGetStarted(props: HeroGetStartedProps) {
  return <HeroGetStartedView {...props} platform={useHomePlatform()} />;
}

export function HeroGetStartedView({
  id,
  locale,
  downloads,
  linux,
  text,
  terminal,
  platform,
}: HeroGetStartedProps & { platform: HomePlatform | null }) {
  if (downloads.length === 0) return null;

  const named = downloads.length > 1;
  const aptHref = `/${locale}/install#desktop-linux`;
  const desktopHref = `/${locale}/install#desktop`;
  const linuxReady = linux && (linux.apt || linux.appImage) ? linux : null;
  const variant = platform === "linux-x64" && !linuxReady ? "other" : platform === "linux-arm64" ? "other" : platform;

  const terminalBox = (tab: HeroInstallTab = "shell") => <HeroTerminalBox key={tab} locale={locale} initialTab={tab} {...terminal} />;
  const archLabel = (download: DesktopDownload) => `${text.downloadMacos}${named && download.arch ? ` · ${text.archName[download.arch]}` : ""}`;
  const preferTerminal = (tab?: HeroInstallTab) => (
    <div className="home-get-terminal">
      <p className="home-get-prefer">{text.preferTerminal}</p>
      {terminalBox(tab)}
    </div>
  );

  let body: ReactNode;
  if (variant === "windows" && text.windowsDownload) {
    const { href, label, note, lang } = text.windowsDownload;
    body = (
      <>
        <div className="home-get-desktop" lang={lang}>
          <p className="home-get-actions">
            <a href={href} className="btn btn-lg btn-primary" rel="noopener">
              {label}
            </a>
          </p>
          <p className="home-version">{note}</p>
        </div>
        {preferTerminal("windows")}
      </>
    );
  } else if (variant === "windows") {
    body = (
      <>
        {terminalBox("windows")}
        <p className="home-version">{text.windowsNote}</p>
      </>
    );
  } else if (variant === "other") {
    body = (
      <>
        {terminalBox()}
        <p className="home-version">
          <Link href={desktopHref} className="home-version-link">
            {text.desktopLink}
          </Link>
        </p>
      </>
    );
  } else if (variant === "linux-x64" && linuxReady) {
    body = (
      <>
        <div className="home-get-desktop">
          <p className="home-get-actions">
            <Link href={aptHref} className="btn btn-lg btn-primary">
              {linuxReady.apt ? text.downloadAptTitle : text.desktopLink}
            </Link>
            {linuxReady.apt && linuxReady.appImage ? (
              <a href={linuxReady.appImage.url} className="btn btn-lg btn-secondary" rel="noopener">
                {text.downloadAppImage}
              </a>
            ) : null}
          </p>
          {linuxReady.apt && text.linuxNote ? (
            <p className="home-version">
              <span>{text.linuxNote}</span>
            </p>
          ) : null}
        </div>
        {preferTerminal()}
      </>
    );
  } else {
    body = (
      <>
        <div className="home-get-desktop">
          <p className="home-get-actions">
            {downloads.map((download, index) => (
              <a key={download.url} href={download.url} className={`btn btn-lg ${index === 0 ? "btn-primary" : "btn-secondary"}`} rel="noopener">
                {archLabel(download)}
              </a>
            ))}
          </p>
          <p className="home-version">
            <span>{text.macNote}</span>
          </p>
          {variant === null && linuxReady ? (
            <p className="home-version">
              <Link href={aptHref} className="home-version-link">
                {linuxReady.apt ? text.downloadAptTitle : text.downloadAppImage}
              </Link>
            </p>
          ) : null}
          {variant === null && text.windowsDownload ? (
            <p className="home-version" lang={text.windowsDownload.lang}>
              <a href={text.windowsDownload.href} className="home-version-link" rel="noopener">
                {text.windowsDownload.label}
              </a>
            </p>
          ) : null}
        </div>
        {preferTerminal()}
      </>
    );
  }

  return (
    <div id={id} className="home-get-started" data-platform={platform ?? "neutral"}>
      {body}
    </div>
  );
}
