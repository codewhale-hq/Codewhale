import Link from "next/link";
import { DesktopDownloads } from "@/components/desktop-download";
import { DesktopFirstRun } from "@/components/desktop-first-run";
import { DesktopHeroDownload } from "@/components/desktop-hero-download";
import { DesktopShot, desktopShotPointWidth } from "@/components/desktop-shot";
import { FallbackRegion } from "@/components/fallback-region";
import { Icon } from "@/components/icon";
import { InlineCode } from "@/components/route/inline-code";
import { Status } from "@/components/status-badge";
import { AVAILABILITY_ROWS, describeRow } from "@/lib/content/availability";
import { APP_COPY, appHeaderCopy } from "@/lib/content/app-page";
import { DESKTOP_ARCH_NAME } from "@/lib/desktop-release";
import { getChrome, getHome, pickText, pickTextLocale } from "@/lib/i18n/dictionaries";
import { buildPageMetadata } from "@/lib/page-meta";
import { stateLabel, STATE_TONE, surfaceState } from "@/lib/surface-states";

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
 * lib/content/app-page.ts and the surface table in lib/content/availability.ts,
 * which /product reads too.
 */
export default async function AppPage({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const copyLocale = pickTextLocale(locale);
  const t = (text: { en: string; zh: string }) => pickText(text, locale);
  const chrome = getChrome(copyLocale);
  const home = getHome(copyLocale);
  const header = appHeaderCopy(locale);
  const rows = AVAILABILITY_ROWS.filter((row) => row.pages.includes("app"));
  const desktopRow = rows.find((row) => row.id === "desktop");
  const desktop = desktopRow ? describeRow(desktopRow, copyLocale) : null;
  const downloads = desktop?.downloads ?? [];
  const linux = desktop?.linux ?? null;
  const released = downloads.length > 0;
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
                windows={{ href: terminalHref, label: home.installTerminalTitle, note: home.heroWindowsNote }}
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
          <figure className="dapp-hero-shot">
            <div className="dapp-frame">
              <DesktopShot
                id={APP_COPY.heroShot.file}
                narrow={APP_COPY.heroShot.narrow}
                alt={t(APP_COPY.heroShot.alt)}
                sizes="(max-width: 80rem) 100vw, 1216px"
                eager
              />
            </div>
            <figcaption className="dapp-caption">
              {t(APP_COPY.heroCaption)} {t(APP_COPY.shotsScope)}
            </figcaption>
          </figure>
        </header>

        <div className="dapp-features">
          {APP_COPY.features.map((feature, index) => {
            const link = "link" in feature ? feature.link : null;
            const narrow = "narrow" in feature.shot ? feature.shot.narrow : undefined;
            const width = desktopShotPointWidth(feature.shot.file);
            return (
              <section
                className={`dapp-feature${index % 2 ? " dapp-feature-flip" : ""}${"wide" in feature ? " dapp-feature-wide" : ""}`}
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
                <p className="dapp-body">{t(APP_COPY.downloadScope)}</p>
              </div>
              <DesktopDownloads
                downloads={downloads}
                linux={linux}
                locale={copyLocale}
                linuxId="download-linux"
                footer={
                  <>
                    <p>{home.heroWindowsNote}</p>
                    <Link href={terminalHref} className="section-link">
                      {home.installTerminalTitle}
                      <Icon name="arrow-right" className="icon icon-flip" />
                    </Link>
                  </>
                }
              />
            </section>

            <section className="dapp-section" aria-labelledby="first-task">
              <DesktopFirstRun locale={locale} linux={linux !== null} id="first-task" />
            </section>
          </>
        ) : null}

        <section className="dapp-section" aria-labelledby="app-account">
          <div className="dapp-section-head">
            <h2 className="dapp-h2" id="app-account">
              {t(APP_COPY.accountHeading)}
            </h2>
            <p className="dapp-body">{t(APP_COPY.accountScope)}</p>
          </div>
          <div className="dapp-ledgers">
            {(
              [
                [APP_COPY.withoutTitle, APP_COPY.without],
                [APP_COPY.withTitle, APP_COPY.with],
              ] as const
            ).map(([title, items]) => (
              <div key={title.en}>
                <h3 className="dapp-h3">{t(title)}</h3>
                <dl className="dapp-ledger">
                  {items.map((row) => (
                    <div key={row.title.en}>
                      <dt>{t(row.title)}</dt>
                      <dd>{t(row.body)}</dd>
                    </div>
                  ))}
                </dl>
              </div>
            ))}
          </div>
          <p className="dapp-note">
            {t(APP_COPY.signInNote)}{" "}
            <Link href={`/${locale}/docs/account`} className="link">
              {t(APP_COPY.actions.signIn)}
            </Link>
          </p>
        </section>

        <section className="dapp-section" aria-labelledby="app-runs">
          <div className="dapp-section-head">
            <h2 className="dapp-h2" id="app-runs">
              {t(APP_COPY.runsHeading)}
            </h2>
          </div>
          <div className="data-table-wrap">
            <table className="data-table app-table">
              <thead>
                <tr>
                  <th scope="col">{t(APP_COPY.runsSurface)}</th>
                  <th scope="col">{t(APP_COPY.runsState)}</th>
                  <th scope="col">{t(APP_COPY.runsDetail)}</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => {
                  const view = describeRow(row, copyLocale);
                  return (
                    <tr key={row.id}>
                      <th scope="row">{t(row.surface)}</th>
                      <td>
                        <Status tone={view.tone}>{view.status}</Status>
                      </td>
                      <td>
                        {view.detail}
                        {view.link && row.href && row.linkLabel ? (
                          <>
                            {" "}
                            <Link href={`/${locale}${row.href}`} className="link">
                              {t(row.linkLabel)}
                            </Link>
                          </>
                        ) : null}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </section>

        <section className="dapp-section dapp-close" aria-labelledby="app-start">
          <h2 className="dapp-h2" id="app-start">
            {t(released ? APP_COPY.closingDesktopTitle : APP_COPY.closingTitle)}
          </h2>
          <p className="dapp-body">
            <InlineCode text={t(released ? APP_COPY.closingDesktopBody : APP_COPY.closingBody)} />
          </p>
          <div className="actions dapp-actions">
            <Link href={released ? terminalHref : `/${locale}/install`} className={`btn btn-lg ${released ? "btn-secondary" : "btn-primary"}`}>
              {released ? home.installTerminalTitle : t(APP_COPY.actions.install)}
            </Link>
            <Link href={`/${locale}${APP_COPY.guidePath}`} className={released ? "dapp-more" : "btn btn-secondary btn-lg"}>
              {t(released ? APP_COPY.actions.web : APP_COPY.actions.guide)}
            </Link>
            {released ? (
              <Link href={`/${locale}/docs/account`} className="dapp-more">
                {t(APP_COPY.actions.signIn)}
              </Link>
            ) : null}
          </div>
        </section>
      </div>
    </FallbackRegion>
  );
}
