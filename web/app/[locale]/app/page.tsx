import Link from "next/link";
import { DesktopDownloads } from "@/components/desktop-download";
import { DesktopFirstRun } from "@/components/desktop-first-run";
import { DesktopHeroDownload } from "@/components/desktop-hero-download";
import { DesktopShot, desktopShotPointWidth } from "@/components/desktop-shot";
import { LivingWhale } from "@/components/living-whale";
import { WhaleSteps } from "@/components/whale-steps";
import { FallbackRegion } from "@/components/fallback-region";
import { Icon } from "@/components/icon";
import { Status } from "@/components/status-badge";
import { AVAILABILITY_ROWS, describeRow } from "@/lib/content/availability";
import { APP_COPY, appFeatures, appHeaderCopy, appHero, appShotsScope } from "@/lib/content/app-page";
import { DESKTOP_ARCH_NAME } from "@/lib/desktop-release";
import { windowsDesktopCopy } from "@/lib/content/windows-desktop";
import { fill, getChrome, getHome, pickText, pickTextLocale } from "@/lib/i18n/dictionaries";
import { buildPageMetadata } from "@/lib/page-meta";
import { stateLabel, STATE_TONE, surfaceState } from "@/lib/surface-states";
import { APP_WHALE_SINCE, appWhaleVersion, whaleStepsText } from "@/lib/app-whale";

export const revalidate = 300;

export async function generateMetadata({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  return buildPageMetadata({
    path: "/app",
    locale,
    title: pickText(APP_COPY.metadata.title, locale),
    description: appHeaderCopy(locale).description,
  });
}

/**
 * /app — the desktop app's page. With a download in the release record it
 * leads with the app and the download for the reader's computer, then shows
 * what the app does, the downloads and the first task. Without one it says
 * where the app stands and points to the terminal. Copy lives in
 * lib/content/app-page.ts.
 */
export default async function AppPage({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const copyLocale = pickTextLocale(locale);
  const t = (text: { en: string; zh: string }) => pickText(text, locale);
  const chrome = getChrome(copyLocale);
  const home = getHome(copyLocale);
  const header = appHeaderCopy(locale);
  const hero = appHero();
  const desktopRow = AVAILABILITY_ROWS.find((row) => row.id === "desktop");
  const desktop = desktopRow ? describeRow(desktopRow, copyLocale) : null;
  const downloads = desktop?.downloads ?? [];
  const linux = desktop?.linux ?? null;
  const windows = desktop?.windows ?? null;
  const windowsCopy = windows ? windowsDesktopCopy(copyLocale, windows) : null;
  const released = downloads.length > 0;
  const appWhale = released ? appWhaleVersion() : null;
  const desktopState = surfaceState("desktop");
  const hostedState = surfaceState("hosted-web");
  const named = downloads.length > 1;
  const terminalHref = `/${locale}/install#terminal`;

  return (
    <FallbackRegion path="/app" locale={locale}>
      <div className="dapp">
        <header className="dapp-hero">
          <div className="dapp-hero-text">
            <h1 className="dapp-title">{header.title}</h1>
            <p className="dapp-lede">{header.lede}</p>
            {released ? (
              <DesktopHeroDownload
                mac={downloads.map((download) => ({
                  url: download.url,
                  label: `${chrome.downloadMacos}${named && download.arch ? ` · ${DESKTOP_ARCH_NAME[download.arch]}` : ""}`,
                }))}
                macNote={header.notes.mac}
                linux={
                  linux
                    ? {
                        aptHref: linux.apt ? "#download-linux" : null,
                        aptLabel: chrome.downloadAptTitle,
                        appImageUrl: linux.appImage?.url ?? null,
                        appImageLabel: chrome.downloadAppImage,
                        note: header.notes.linux,
                      }
                    : null
                }
                windows={
                  windows && windowsCopy
                    ? { href: windows.url, label: windowsCopy.download, note: windowsCopy.note, file: true, lang: copyLocale }
                    : { href: terminalHref, label: home.installTerminalTitle, note: home.heroWindowsNote }
                }
                all={{ href: "#download", label: t(APP_COPY.actions.downloads), more: t(APP_COPY.actions.allDownloads), note: header.notes.other }}
              />
            ) : (
              <>
                <p className="dapp-status">
                  <Status tone={STATE_TONE[desktopState]}>
                    {t(APP_COPY.surfaces.desktop)}: {stateLabel(desktopState, copyLocale)}
                  </Status>
                  <Status tone={STATE_TONE[hostedState]}>
                    {t(APP_COPY.surfaces.browser)}: {stateLabel(hostedState, copyLocale)}
                  </Status>
                </p>
                <div className="actions dapp-actions">
                  <Link href={`/${locale}/install`} className="btn btn-primary btn-lg">
                    {t(APP_COPY.actions.install)}
                  </Link>
                  <Link href={`/${locale}${APP_COPY.guidePath}`} className="btn btn-secondary btn-lg">
                    {t(APP_COPY.actions.guide)}
                  </Link>
                  <Link href={`/${locale}/docs/account`} className="btn btn-ghost btn-lg">
                    {t(APP_COPY.actions.signIn)}
                  </Link>
                </div>
              </>
            )}
          </div>
          {hero ? (
            <figure className="dapp-hero-shot">
              <div className="dapp-frame">
                <DesktopShot
                  id={hero.shot.file}
                  narrow={hero.shot.narrow}
                  alt={t(hero.shot.alt)}
                  sizes="(max-width: 80rem) 100vw, 1216px"
                  eager
                />
              </div>
              <figcaption className="dapp-caption">
                {t(hero.caption)} {appShotsScope(locale)}
              </figcaption>
            </figure>
          ) : null}
        </header>

        <div className="dapp-features">
          {appWhale ? (
            <section className="dapp-feature dapp-whale dapp-feature-wide dapp-feature-flip" aria-labelledby="app-whale">
              <div className="dapp-feature-text">
                <h2 className="dapp-h2" id="app-whale">{home.appWhaleHeading}</h2>
                <p className="dapp-body">{home.appWhaleBody}</p>
                <Link href={`/${locale}/changelog`} className="section-link">
                  {fill(home.appWhaleLink, { version: APP_WHALE_SINCE })}
                  <Icon name="arrow-right" className="icon icon-flip" />
                </Link>
              </div>
              <div className="dapp-stage">
                <LivingWhale />
                <WhaleSteps text={whaleStepsText(home)} />
              </div>
            </section>
          ) : null}
          {appFeatures().map((feature, index) => {
            const link = feature.link ?? null;
            const narrow = feature.shot.narrow;
            const width = desktopShotPointWidth(feature.shot.file);
            return (
              <section
                className={`dapp-feature${index % 2 ? " dapp-feature-flip" : ""}${feature.wide ? " dapp-feature-wide" : ""}`}
                aria-labelledby={`app-${feature.id}`}
                key={feature.id}
              >
                <div className="dapp-feature-text">
                  <h2 className="dapp-h2" id={`app-${feature.id}`}>
                    {t(feature.title)}
                  </h2>
                  <p className="dapp-body">{t(feature.body)}</p>
                  {link ? (
                    <Link href={`/${locale}${link.href}`} className="section-link">
                      {t(link.label)}
                      <Icon name="arrow-right" className="icon icon-flip" />
                    </Link>
                  ) : null}
                </div>
                <div className="dapp-stage" data-shot={feature.shot.file}>
                  <div className="dapp-frame dapp-frame-detail" style={width ? { maxWidth: `${width}px` } : undefined}>
                    <DesktopShot id={feature.shot.file} narrow={narrow} alt={t(feature.shot.alt)} sizes="(max-width: 64rem) 100vw, 620px" />
                  </div>
                </div>
              </section>
            );
          })}
        </div>

        {released ? (
          <>
            <section id="download" className="dapp-section" aria-labelledby="download-title">
              <div className="dapp-section-head">
                <h2 className="dapp-h2" id="download-title">
                  {t(APP_COPY.downloadHeading)}
                </h2>
              </div>
              <DesktopDownloads
                downloads={downloads}
                linux={linux}
                windows={windows}
                windowsId="download-windows"
                locale={copyLocale}
                linuxId="download-linux"
                footer={
                  <>
                    {windows ? null : <p>{home.heroWindowsNote} {desktopRow?.releaseNote ? t(desktopRow.releaseNote) : null}</p>}
                    <Link href={terminalHref} className="section-link">
                      {home.installTerminalTitle}
                      <Icon name="arrow-right" className="icon icon-flip" />
                    </Link>
                  </>
                }
              />
            </section>

            <section className="dapp-section" aria-labelledby="first-task">
              <DesktopFirstRun locale={locale} linux={linux !== null} windows={windows !== null} id="first-task" />
            </section>
          </>
        ) : null}

        <section className="dapp-section" aria-labelledby="app-account">
          <div className="dapp-section-head">
            <h2 className="dapp-h2" id="app-account">
              {t(APP_COPY.accountHeading)}
            </h2>
          </div>
          <dl className="dapp-ledger dapp-ledger-wide">
            {APP_COPY.with.map((row) => (
              <div key={row.title.en}>
                <dt>{t(row.title)}</dt>
                <dd>{t(row.body)}</dd>
              </div>
            ))}
          </dl>
          <p className="dapp-note">
            <Link href={`/${locale}/docs/account`} className="link">
              {t(APP_COPY.actions.signIn)}
            </Link>
          </p>
        </section>

        {released ? null : (
          <section className="dapp-section" aria-labelledby="app-start">
            <h2 className="dapp-h2" id="app-start">
              {t(APP_COPY.closingTitle)}
            </h2>
            <p className="dapp-body">{t(APP_COPY.closingBody)}</p>
          </section>
        )}
      </div>
    </FallbackRegion>
  );
}
