import type { ReactNode } from "react";
import { InstallCodeBlock } from "@/components/install-code-block";
import { DESKTOP_ARCH_NAME, aptInstallLines, groupFingerprint, type DesktopDownload, type LinuxDownloads, type WindowsDownload } from "@/lib/desktop-release";
import { windowsDesktopCopy } from "@/lib/content/windows-desktop";
import { fill, getChrome, getHome, pickTextLocale } from "@/lib/i18n/dictionaries";

function megabytes(locale: string, bytes: number) {
  return `${new Intl.NumberFormat(getChrome(locale).dateLocale, { maximumFractionDigits: 1 }).format(bytes / 1_000_000)} MB`;
}

function Checksum({ label, value }: { label: string; value: string }) {
  return (
    <details className="dl-verify">
      <summary>{label}</summary>
      <code>{value}</code>
    </details>
  );
}

export function DesktopDownloadBlock({ downloads, locale }: { downloads: DesktopDownload[]; locale: string }) {
  const chrome = getChrome(locale);
  const named = downloads.length > 1;
  return (
    <>
      {downloads.map((download) => (
        <div className="dl-row" key={download.url}>
          <div className="dl-what">
            <h3 className="dl-name">macOS{named && download.arch ? ` · ${DESKTOP_ARCH_NAME[download.arch]}` : null}</h3>
            <ul className="dl-facts">
              <li>{fill(chrome.downloadVersion, { version: download.version })}</li>
              <li>{fill(chrome.downloadSize, { size: megabytes(locale, download.size) })}</li>
              <li>{chrome.downloadSigned}</li>
            </ul>
          </div>
          <a
            href={download.url}
            className="btn btn-secondary btn-lg dl-get"
            rel="noopener"
            aria-label={`${chrome.downloadFile} · macOS${named && download.arch ? ` · ${DESKTOP_ARCH_NAME[download.arch]}` : ""}`}
          >
            {chrome.downloadFile}
          </a>
          <Checksum label={chrome.downloadChecksum} value={download.sha256} />
        </div>
      ))}
    </>
  );
}

export function LinuxDownloadBlock({ linux, locale }: { linux: LinuxDownloads; locale: string }) {
  const chrome = getChrome(locale);
  const home = getHome(locale);
  const { apt, appImage } = linux;
  return (
    <div className="dl-row dl-row-linux">
      <h3 className="dl-name">{chrome.downloadLinux} · x64</h3>
      {apt ? (
        <div className="dl-method">
          <p className="dl-method-name">{chrome.downloadAptTitle}</p>
          <InstallCodeBlock cmd={aptInstallLines(apt)} copyLabel={home.copy} copiedLabel={home.copied} copyLocale={locale} />
          <p className="dl-note">
            {chrome.downloadAptTrust}{" "}
            {chrome.downloadAptFingerprint.split("{fingerprint}").flatMap((part, index) =>
              index === 0 ? [part] : [<code key="fingerprint">{groupFingerprint(apt.keyFingerprint)}</code>, part],
            )}
          </p>
        </div>
      ) : null}
      {appImage ? (
        <div className="dl-method dl-method-file">
          <div className="dl-what">
            <p className="dl-method-name">AppImage</p>
            <ul className="dl-facts">
              <li>{fill(chrome.downloadVersion, { version: linux.version })}</li>
              <li>{fill(chrome.downloadSize, { size: megabytes(locale, appImage.size) })}</li>
            </ul>
          </div>
          <a href={appImage.url} className="btn btn-secondary btn-lg dl-get" rel="noopener" aria-label={`${chrome.downloadFile} · AppImage`}>
            {chrome.downloadFile}
          </a>
          <Checksum label={chrome.downloadChecksum} value={appImage.sha256} />
          <p className="dl-note">{chrome.downloadAppImageTrust}</p>
        </div>
      ) : null}
    </div>
  );
}

export function WindowsDownloadBlock({ windows, locale }: { windows: WindowsDownload; locale: string }) {
  const chrome = getChrome(locale);
  const copyLocale = pickTextLocale(locale);
  const copy = windowsDesktopCopy(copyLocale, windows);
  return (
    <div className="dl-row">
      <div className="dl-what">
        <h3 className="dl-name">{copy.name}</h3>
        <ul className="dl-facts">
          <li>{fill(chrome.downloadVersion, { version: windows.version })}</li>
          <li>{fill(chrome.downloadSize, { size: megabytes(locale, windows.size) })}</li>
          <li lang={copyLocale}>{copy.signed}</li>
        </ul>
      </div>
      <a href={windows.url} className="btn btn-secondary btn-lg dl-get" rel="noopener" aria-label={`${chrome.downloadFile} · ${copy.name}`}>
        {chrome.downloadFile}
      </a>
      <Checksum label={chrome.downloadChecksum} value={windows.sha256} />
      <div className="dl-method" lang={copyLocale}>
        <p className="dl-method-name">{copy.limitsTitle}</p>
        {copy.limits.map((limit) => (
          <p className="dl-note" key={limit}>{limit}</p>
        ))}
      </div>
    </div>
  );
}

export function DesktopDownloads({
  downloads,
  linux,
  windows,
  windowsId,
  locale,
  linuxId,
  footer,
}: {
  downloads: DesktopDownload[];
  linux: LinuxDownloads | null;
  windows: WindowsDownload | null;
  windowsId?: string;
  locale: string;
  linuxId?: string;
  footer?: ReactNode;
}) {
  return (
    <div className="dl-sheet">
      <DesktopDownloadBlock downloads={downloads} locale={locale} />
      {linux ? (
        <div id={linuxId} className="dl-anchor">
          <LinuxDownloadBlock linux={linux} locale={locale} />
        </div>
      ) : null}
      {windows ? (
        <div id={windowsId} className="dl-anchor">
          <WindowsDownloadBlock windows={windows} locale={locale} />
        </div>
      ) : null}
      {footer ? <div className="dl-row dl-footer">{footer}</div> : null}
    </div>
  );
}
