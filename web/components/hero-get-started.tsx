"use client";

import Link from "next/link";
import { useSyncExternalStore, type ReactNode } from "react";
import type { DesktopArch, DesktopDownload, LinuxDownloads } from "@/lib/desktop-release";
import { classifyHomePlatform, type HomePlatform, type HomePlatformHints } from "@/lib/home-platform";
import { HeroInstall, type HeroInstallTab } from "./hero-install";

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

interface UserAgentData {
  platform?: string;
  mobile?: boolean;
  getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string; bitness?: string }>;
}

const listeners = new Set<() => void>();
let architecture: Pick<HomePlatformHints, "architecture" | "bitness"> = {};
let architectureRequested = false;
let architectureSettled = false;

function userAgentData(): UserAgentData | undefined {
  return (navigator as Navigator & { userAgentData?: UserAgentData }).userAgentData;
}

function subscribe(notify: () => void) {
  listeners.add(notify);
  const data = userAgentData();
  if (!architectureRequested && data?.getHighEntropyValues) {
    architectureRequested = true;
    data
      .getHighEntropyValues(["architecture", "bitness"])
      .then((values) => {
        architecture = { architecture: values.architecture, bitness: values.bitness };
      })
      .catch(() => {})
      .finally(() => {
        architectureSettled = true;
        listeners.forEach((listener) => listener());
      });
  }
  return () => {
    listeners.delete(notify);
  };
}

function readPlatform(): HomePlatform | null {
  const data = userAgentData();
  const platform = classifyHomePlatform(navigator.userAgent, {
    platform: data?.platform,
    mobile: data?.mobile,
    maxTouchPoints: navigator.maxTouchPoints,
    ...architecture,
  });
  if (platform === "linux-x64" && data?.getHighEntropyValues && !architectureSettled) return null;
  return platform;
}

const serverPlatform = () => null;

export function HeroGetStarted(props: HeroGetStartedProps) {
  const platform = useSyncExternalStore(subscribe, readPlatform, serverPlatform);
  return <HeroGetStartedView {...props} platform={platform} />;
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
  const prefer = <p className="home-version">{text.preferTerminal}</p>;

  let body: ReactNode;
  if (variant === "windows") {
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
          {linuxReady.apt && text.linuxNote ? <p className="home-version">{text.linuxNote}</p> : null}
        </div>
        {prefer}
        {terminalBox()}
      </>
    );
  } else {
    body = (
      <>
        <div className="home-get-desktop">
          <p className="home-get-actions">
            {downloads.map((download, index) => (
              <a key={download.url} href={download.url} className={`btn btn-lg ${index === 0 ? "btn-primary" : "btn-secondary"}`} rel="noopener">
                {text.downloadMacos}
                {named && download.arch ? ` · ${text.archName[download.arch]}` : null}
              </a>
            ))}
          </p>
          <p className="home-version">{text.macNote}</p>
          {variant === null && linuxReady ? (
            <p className="home-version">
              <Link href={aptHref} className="home-version-link">
                {linuxReady.apt ? text.downloadAptTitle : text.downloadAppImage}
              </Link>
            </p>
          ) : null}
        </div>
        {prefer}
        {terminalBox()}
      </>
    );
  }

  return (
    <div id={id} className="home-get-started" data-platform={platform ?? "neutral"}>
      {body}
    </div>
  );
}
