import { Fragment, type ReactNode } from "react";
import Image from "next/image";
import Link from "next/link";
import { DesktopShot } from "@/components/desktop-shot";
import { DotWhale } from "@/components/dot-whale";
import { GuideStage, type GuideTopic } from "@/components/guide-stage";
import { HoldStill } from "@/components/hold-still";
import { LivingWhale } from "@/components/living-whale";
import { HeroGetStarted, HeroTerminalBox } from "@/components/hero-get-started";
import { HeroSurfacePreview } from "@/components/hero-surface-preview";
import { Icon } from "@/components/icon";
import { readAsOf } from "@/components/project-pulse";
import { InlineCode } from "@/components/route/inline-code";
import { SessionFrames, type SessionFrame } from "@/components/route/session-frames";
import { TerminalCapture } from "@/components/terminal-capture";
import { Status } from "@/components/status-badge";
import { releaseView } from "@/lib/capabilities";
import { STATE_TONE, stateLabel, surfaceState } from "@/lib/surface-states";
import { captureCaption, frameNote } from "@/lib/capture-caption";
import { PARTNER_PROMO } from "@/lib/content/partner-promo";
import { PROJECT_COPY } from "@/lib/content/project";
import { DESKTOP_ARCH_NAME, DESKTOP_RELEASE, desktopDownloads, linuxDownloads, windowsDownload } from "@/lib/desktop-release";
import { windowsDesktopCopy } from "@/lib/content/windows-desktop";
import { hasDesktopShot } from "@/lib/desktop-media";
import { getFacts } from "@/lib/facts";
import { fill, getChrome, getContribute, getHome, pickText, pickTextLocale, splitToken } from "@/lib/i18n/dictionaries";
import type { HomeDict } from "@/lib/i18n/dictionaries/types";
import { REPO_URL } from "@/lib/i18n/links";
import { pluralText } from "@/lib/i18n/plural";
import { serializeJsonLd } from "@/lib/json-ld";
import { RELEASED_CAPTURE_FRAMES, type ReleasedCaptureFrameId } from "@/lib/released-capture.generated";
import { parseExclusions, repoActivityView, type ActivityPull } from "@/lib/repo-activity";
import { freshRepoActivity, getRepoSnapshot } from "@/lib/repo-snapshot";
import { buildSoftwareApplicationJsonLd } from "@/lib/software-application-schema";
import { appWhaleVersion, whaleStepsText } from "@/lib/app-whale";

export const revalidate = 300;

const SESSION_STEPS = [
  { key: "02-task-prompt", name: "frameLabelPrompt", summary: "frameSummaryPrompt" },
  { key: "05-task-result", name: "frameLabelResult", summary: "frameSummaryResult" },
] as const satisfies readonly { key: string; name: keyof HomeDict; summary: keyof HomeDict }[];
const SESSION_OPENS_ON = 1;
const MERGED_ROWS = 4;
const CONTROL_COMMANDS = [
  { name: "/undo", text: "controlUndo" },
  { name: "/undo select", text: "controlUndoSelect" },
  { name: "/receipts", text: "controlReceipts" },
] as const satisfies readonly { name: string; text: keyof HomeDict }[];
const AGENT_ROLES = [
  { name: "explore", icon: "search", text: "agentRoleExplore" },
  { name: "implement", icon: "plus", text: "agentRoleImplement" },
  { name: "reviewer", icon: "check", text: "agentRoleReviewer" },
] as const satisfies readonly { name: string; icon: string; text: keyof HomeDict }[];

const avatar = (url: string, size: number) => `${url}${url.includes("?") ? "&" : "?"}s=${size}`;

function latestPerAccount(pulls: readonly ActivityPull[], limit: number): ActivityPull[] {
  const seen = new Set<string>();
  const rows: ActivityPull[] = [];
  for (const pull of pulls) {
    if (seen.has(pull.login)) continue;
    seen.add(pull.login);
    rows.push(pull);
    if (rows.length === limit) break;
  }
  return rows;
}

function splitCount(text: string, count: string): [string, string] {
  const at = text.indexOf(count);
  return at < 0 ? [text, ""] : [text.slice(0, at), text.slice(at + count.length)];
}

function GuideStep({ id, topic, heading, children }: { id: string; topic: GuideTopic; heading: ReactNode; children: ReactNode }) {
  return (
    <section className="guide-step" data-guide={topic} aria-labelledby={id}>
      <div className="guide-slot" data-perch={topic === "mode" ? "reading" : topic} aria-hidden="true" />
      <div className="guide-text">
        <h2 id={id} className="home-h2">{heading}</h2>
        {children}
      </div>
    </section>
  );
}

export default async function HomePage({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const d = getHome(locale);
  const chrome = getChrome(locale);
  const contribute = getContribute(locale);
  const facts = await getFacts();
  const release = facts.latestPublishedRelease;
  const jsonLd = buildSoftwareApplicationJsonLd(release, locale);
  const numbers = new Intl.NumberFormat(chrome.dateLocale);
  const promoLeft = Date.parse(PARTNER_PROMO.endsAt) - Date.now();
  const promoDays = Math.max(1, Math.ceil(promoLeft / 86_400_000));
  const showPromo = promoLeft > 0 && PARTNER_PROMO.locales.includes(locale);

  const frame = (id: ReleasedCaptureFrameId, summary: string, rows?: readonly [number, number]) => (
    <TerminalCapture data={RELEASED_CAPTURE_FRAMES[id]} label={summary} regionLabel={d.shotPreview} rows={rows} />
  );
  const sessionWide = SESSION_STEPS.map((step) => RELEASED_CAPTURE_FRAMES[`cols100/${step.key}`]);
  const sessionCaption = captureCaption(sessionWide).caption;
  const session: SessionFrame[] = SESSION_STEPS.map((step, index) => ({
    key: step.key,
    name: d[step.name],
    wide: frame(`cols100/${step.key}`, d[step.summary]),
    narrow: frame(`cols48/${step.key}`, d[step.summary]),
    note: frameNote(sessionWide[index]).needsPostureNote,
  }));

  const desktopState = surfaceState("desktop");
  const computerState = surfaceState("computer-use");
  const { counts } = releaseView(facts);
  const catalog = counts
    ? [pluralText(d.factProviders, counts.providerRoutes, locale, chrome.dateLocale), pluralText(d.factModels, counts.models, locale, chrome.dateLocale)]
    : [];

  const activity = repoActivityView(freshRepoActivity(await getRepoSnapshot()));
  const merged = latestPerAccount(activity?.pulls ?? [], MERGED_ROWS);
  const accountForms = parseExclusions().confirmed ? contribute.mergedPeopleCount : contribute.mergedAccountsCount;
  const accounts = activity?.count != null ? pluralText(accountForms, activity.count, locale, chrome.dateLocale) : null;
  const accountsAsOf = readAsOf(activity?.readAt, locale);
  const contributors = numbers.format(facts.contributorCount);
  const [contributorsBefore, contributorsAfter] = splitCount(pluralText(d.contributorsCount, facts.contributorCount, locale, chrome.dateLocale), contributors);

  const titleAnswer = d.heroTitle.slice(d.heroTitleLead.length).trim();
  const brand = (text: string) =>
    splitToken(text, "brand").map((part, index) => (
      <Fragment key={index}>
        {index > 0 ? <bdi>Codewhale</bdi> : null}
        {part}
      </Fragment>
    ));

  const macDownloads = desktopDownloads(DESKTOP_RELEASE);
  const linux = linuxDownloads(DESKTOP_RELEASE);
  const windows = windowsDownload(DESKTOP_RELEASE);
  const windowsCopy = windows ? windowsDesktopCopy(locale, windows) : null;
  const desktopFirst = macDownloads.length > 0;
  const appWhale = appWhaleVersion();
  const terminalBox = {
    installAria: d.heroInstallAria,
    copy: d.copy,
    copied: d.copied,
    installNote: release ? fill(d.installNote, { version: release.version }) : null,
    readTheCode: d.readTheCode,
    codeUrl: REPO_URL,
  };
  const getStartedText = {
    downloadMacos: chrome.downloadMacos,
    downloadAptTitle: chrome.downloadAptTitle,
    downloadAppImage: chrome.downloadAppImage,
    macNote: desktopFirst ? fill(d.desktopNoteMac, { version: macDownloads[0].version }) : "",
    linuxNote: linux ? fill(d.desktopNoteLinux, { version: linux.version }) : null,
    windowsNote: d.heroWindowsNote,
    windowsDownload: windows && windowsCopy ? { href: windows.url, label: windowsCopy.download, note: windowsCopy.note, lang: pickTextLocale(locale) } : null,
    desktopLink: d.heroDesktopLink,
    preferTerminal: d.heroPreferTerminal,
    archName: DESKTOP_ARCH_NAME,
  };
  const install =
    desktopFirst ? (
      <HeroGetStarted id="home-hero-get-started" locale={locale} downloads={macDownloads} linux={linux} text={getStartedText} terminal={terminalBox} />
    ) : (
      <HeroTerminalBox locale={locale} {...terminalBox} />
    );
  const sessionShot = (
    <SessionFrames frames={session} initial={SESSION_OPENS_ON} label={d.shotPreview} caption={sessionCaption ? d[sessionCaption] : null} note={d.captureFrameNoPosture} />
  );
  const workingShot = hasDesktopShot("working");
  const desktopPreview = (
    <figure className="home-desktop">
      <div className="figure-frame home-desktop-frame">
        <DesktopShot
          id={workingShot ? "working" : "review"}
          narrow={workingShot ? "working-close" : "review-panel"}
          alt={workingShot ? d.whaleShotAlt : d.directionShotAlt}
          sizes="(max-width: 76rem) 100vw, 72rem"
        />
      </div>
      <figcaption className="home-desktop-caption">
        <span className="home-caption">{workingShot ? d.whaleShotCaption : d.directionShotCaption}</span>
        <Link href={`/${locale}/app`} className="link">{d.directionShotLink}</Link>
      </figcaption>
    </figure>
  );
  const heroShot =
    desktopState === "released" && (workingShot || hasDesktopShot("review")) ? (
      <HeroSurfacePreview
        label={desktopFirst ? d.heroSurfacesAria : d.shotPreview}
        first={desktopFirst ? "desktop" : "terminal"}
        terminalLabel={d.mapTerminal}
        desktopLabel={d.mapDesktop}
        terminal={sessionShot}
        desktop={desktopPreview}
      />
    ) : (
      sessionShot
    );

  const steps = whaleStepsText(d).steps;

  return (
    <div className="home">
      <LivingWhale />
      <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: serializeJsonLd(jsonLd) }} />

      <section className="home-hero" data-hero="center" aria-labelledby="home-title">
        <div className="home-hero-whale">
          <div className="home-hero-perch" data-perch="whale" data-perch-breach="">
            <DotWhale />
          </div>
          <HoldStill label={d.holdStill} />
        </div>
        <div className="home-hero-text">
          <h1 id="home-title" className="home-title">
            <span className="home-title-lead">{d.heroTitleLead}</span> <span className="home-title-answer">{titleAnswer}</span>
          </h1>
          <p className="home-subhead">{brand(desktopFirst ? d.heroIntro : d.heroIntroTerminal)}</p>
          {install}
        </div>
        <div className="home-hero-shot">
          <div className="home-tide" data-perch="surface" aria-hidden="true" />
          {heroShot}
        </div>
      </section>

      <div className="guide">
        <GuideStage first="model" text={{ hold: d.holdStill, steps }} />

        <GuideStep id="home-model" topic="model" heading={d.sectionModelHeading}>
          <p className="home-body"><InlineCode text={d.sectionModelBody} /></p>
          {catalog.length > 0 ? (
            <ul className="guide-links" role="list">
              {catalog.map((line) => (
                <li key={line}><Link href={`/${locale}/models`} className="link tabular">{line}</Link></li>
              ))}
            </ul>
          ) : null}
        </GuideStep>

        <GuideStep id="home-computer" topic="computer" heading={d.sectionComputerHeading}>
          <p className="home-body">{d.sectionComputerBody}</p>
          <p className="home-more home-computer-link">
            <Link href={`/${locale}/computer-use`} className="link">{d.computerLink}</Link>
            <Status tone={STATE_TONE[computerState]}>{stateLabel(computerState, locale)}</Status>
          </p>
        </GuideStep>

        <GuideStep id="home-control" topic="undo" heading={d.sectionControlHeading}>
          <p className="home-body"><InlineCode text={d.sectionControlBody} /></p>
          <dl className="home-roles" aria-label={d.controlCommandsLabel}>
            {CONTROL_COMMANDS.map((command) => (
              <div key={command.name}>
                <dt><code>{command.name}</code></dt>
                <dd>{d[command.text]}</dd>
              </div>
            ))}
          </dl>
          <p className="home-more">
            <Link href={`/${locale}/docs/modes#approvals`} className="link">{d.controlLink}</Link>
          </p>
        </GuideStep>

        <GuideStep id="home-agents" topic="roles" heading={d.sectionAgentsHeading}>
          <p className="home-body"><InlineCode text={d.sectionAgentsBody} /></p>
          <dl className="home-roles" aria-label={d.agentsRolesLabel}>
            {AGENT_ROLES.map((role) => (
              <div key={role.name}>
                <dt>
                  <Icon name={role.icon} className="icon" />
                  <code>{role.name}</code>
                </dt>
                <dd>{d[role.text]}</dd>
              </div>
            ))}
          </dl>
          <p className="home-more">
            <Link href={`/${locale}/docs/subagents`} className="link">{d.agentsLink}</Link>
          </p>
        </GuideStep>

        {appWhale ? (
          <GuideStep id="home-app-whale" topic="mode" heading={d.appWhaleHeading}>
            <p className="home-body">{d.appWhaleBody}</p>
            <p className="home-more">
              <Link href={`/${locale}/app`} className="link">{d.directionShotLink}</Link>
            </p>
          </GuideStep>
        ) : null}
      </div>

      <section className="home-people" aria-labelledby="home-open">
        <div className="home-people-text">
          <h2 id="home-open" className="home-h2">{d.sectionOpenHeading}</h2>
          <p className="home-count">
            {contributorsBefore.trim() ? <span className="home-count-label">{contributorsBefore.trim()} </span> : null}
            <span className="home-count-number tabular">{contributors}</span>
            {contributorsAfter.trim() ? <span className="home-count-label"> {contributorsAfter.trim()}</span> : null}
          </p>
          <p className="home-body"><InlineCode text={d.sectionOpenBody} /></p>
          <Link href={`/${locale}/contribute`} className="btn btn-primary btn-lg home-people-join">{d.openContribute}</Link>
        </div>
        <div className="home-people-perch" data-perch="people">
          {/* eslint-disable-next-line @next/next/no-img-element */}
          <img
            src="/brand/contributors-1536.webp"
            srcSet="/brand/contributors-768.webp 768w, /brand/contributors-1536.webp 1536w"
            sizes="(max-width: 60rem) 92vw, 58rem"
            alt={d.openFacesAlt}
            width={1536}
            height={1536}
            className="home-people-faces"
            loading="lazy"
            decoding="async"
          />
        </div>
        <ul className="guide-links home-people-links" role="list">
          <li><a href={`${REPO_URL}/blob/main/docs/CONTRIBUTORS.md`} className="link">{d.openEveryone}</a></li>
        </ul>
        {merged.length > 0 ? (
          <div className="home-people-merged">
            <h3 className="home-people-latest">{pickText(PROJECT_COPY.mergedHeading, locale)}</h3>
            {accounts ? (
              <p className="home-accounts tabular" title={accountsAsOf}>
                {accounts}
                {accountsAsOf ? <span className="sr-only"> {accountsAsOf}</span> : null}
              </p>
            ) : null}
            <ol className="home-merged" role="list">
              {merged.map((pull) => (
                <li key={pull.number}>
                  {/* eslint-disable-next-line @next/next/no-img-element */}
                  <img src={avatar(pull.avatar, 48)} alt="" width={24} height={24} loading="lazy" decoding="async" />
                  <span className="home-merged-login" dir="ltr">{pull.login}</span>
                  <a className="home-merged-title" href={pull.url} dir="ltr" lang="en">{pull.title}</a>
                </li>
              ))}
            </ol>
          </div>
        ) : null}
      </section>

      {showPromo && (
        <div className="home-sections">
          <aside className="home-promo-bar home-promo-inline" aria-label={PARTNER_PROMO.title}>
            <div className="home-promo-bar-inner">
              <Image src={PARTNER_PROMO.thumb.src} alt="" width={64} height={36} className="home-promo-bar-art" unoptimized />
              <p>
                <strong>{PARTNER_PROMO.title}</strong>
                <span>{pickText(PARTNER_PROMO.bar, locale)}</span>
                <span className="home-promo-bar-days">{fill(pickText(promoDays === 1 ? PARTNER_PROMO.dayLeft : PARTNER_PROMO.daysLeft, locale), { count: promoDays })}</span>
              </p>
              <span className="home-promo-bar-tag">{pickText(PARTNER_PROMO.referralTag, locale)}</span>
              <p className="home-promo-bar-disclosure">{pickText(PARTNER_PROMO.disclosure, locale)}</p>
              <a href={PARTNER_PROMO.href} rel="sponsored noopener" className="btn btn-primary">
                {pickText(PARTNER_PROMO.cta, locale)}
                <Icon name="external" className="icon" />
              </a>
            </div>
          </aside>
        </div>
      )}

      <section className="home-start" aria-labelledby="home-start">
        <div className="home-start-perch" data-perch="whale" aria-hidden="true" />
        <h2 id="home-start" className="home-h2">{d.sectionStartHeading}</h2>
        <p className="home-body">{desktopFirst ? d.sectionStartBody : d.terminalStartBody}</p>
        <div className="actions home-start-actions">
          {desktopFirst ? <Link href={`/${locale}/app#download`} className="btn btn-primary btn-lg">{d.heroDesktopLink}</Link> : null}
          <Link href={`/${locale}/install${desktopFirst ? "#terminal" : ""}`} className={`btn btn-lg ${desktopFirst ? "btn-secondary" : "btn-primary"}`}>{d.installTerminalTitle}</Link>
        </div>
      </section>
    </div>
  );
}
