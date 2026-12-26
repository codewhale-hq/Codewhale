import Link from "next/link";
import { releaseView } from "@/lib/capabilities";
import { getFacts } from "@/lib/facts";
import { currentModels } from "@/lib/current-models";
import { MODEL_LIST_PATH } from "@/lib/model-list-rules.mjs";
import { buildPageMetadata } from "@/lib/page-meta";
import {
  MODELS_COPY,
  DIRECTORY_COPY,
  type DirectoryCopy,
  formatModelDate,
  formatModelTokens,
  latestFirstPartyModels,
  splitCode,
  sortProvidersFirstPartyFirst,
} from "@/lib/content/models";
import { DesktopShot } from "@/components/desktop-shot";
import { Icon } from "@/components/icon";
import { TerminalCapture } from "@/components/terminal-capture";
import { RELEASED_CAPTURE_FRAMES } from "@/lib/released-capture.generated";
import { ModelBadge, ModelsCatalog } from "@/components/models-catalog";
import { ModelBrowser } from "@/components/model-browser";
import { PageHeader, Section } from "@/components/page-header";
import type { LocalizedText } from "@/lib/content/vocabulary";
import { fill, pickText } from "@/lib/i18n/dictionaries";
import { bodyDateLocale } from "@/lib/i18n/fallback";
import { FallbackRegion } from "@/components/fallback-region";

export const revalidate = 300;

function Rich({ text }: { text: string }) {
  return <>{splitCode(text).map((part, i) => (part.code ? <code key={i}>{part.text}</code> : part.text))}</>;
}

export async function generateMetadata({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  return buildPageMetadata({ path: "/models", locale,
    title: pickText(MODELS_COPY.metaTitle, locale),
    description: pickText(MODELS_COPY.metaDescription, locale) });
}

export default async function ModelsPage({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const [facts, current] = await Promise.all([getFacts(), currentModels()]);
  const released = releaseView(facts);
  const t = (copy: LocalizedText) => fill(pickText(copy, locale), {
    version: facts.latestPublishedRelease?.version ?? "—", model: facts.defaultModel ?? "—", count: released.models.length,
  });
  const dateLocale = bodyDateLocale("/models", locale);
  const latest = latestFirstPartyModels(released.models);
  const providers = sortProvidersFirstPartyFirst(released.providers);
  const copy = Object.fromEntries(Object.entries(DIRECTORY_COPY).map(([key, value]) => [key, t(value)])) as DirectoryCopy;

  return (
    <FallbackRegion path="/models" locale={locale}>
      <PageHeader
        titleId="models-overview"
        title={t(MODELS_COPY.title)}
        lede={t(MODELS_COPY.lead)}
        pose="think"
      />

      <div className="page-body">
        {current ? (
          <Section id="models-latest" title={t(MODELS_COPY.directoryTitle)} scope={t(MODELS_COPY.directoryLead)}
            link={<a className="section-link" href={MODEL_LIST_PATH}>{t(MODELS_COPY.directoryDownload)} <Icon name="arrow-right" className="icon" /></a>}>
            <ModelBrowser directory={current.directory} copy={copy} dateLocale={dateLocale}
              checked={fill(t(current.delayed ? MODELS_COPY.directoryDelayed : MODELS_COPY.directoryChecked), {
                time: new Intl.DateTimeFormat(dateLocale, {
                  dateStyle: "medium", timeStyle: "short", timeZone: "UTC",
                }).format(new Date(current.directory.updated)),
              })} />
          </Section>
        ) : latest.length > 0 ? (
          <Section id="models-latest" title={t(MODELS_COPY.latestTitle)} scope={t(MODELS_COPY.latestLead)}>
            <ul className="models-latest">
              {latest.map(({ key, label, model }) => (
                <li key={key} className="tile">
                  <span className="models-maker">{label}</span>
                  <code>{model.id}</code>
                  <span className="models-meta">
                    {formatModelTokens(model.contextWindow)} {t(MODELS_COPY.colContext).toLowerCase()}
                    {model.reasoning ? <>{" "}<ModelBadge locale={locale} /></> : null}
                  </span>
                  <span className="models-meta">
                    {fill(pickText(MODELS_COPY.latestSince, locale), { date: formatModelDate(model.addedAt, dateLocale) })}
                  </span>
                </li>
              ))}
            </ul>
          </Section>
        ) : null}

        <Section id="models-picker" title={t(MODELS_COPY.pickerTitle)} scope={t(MODELS_COPY.pickerLead)}>
          <div className="models-picker">
            <figure className="figure">
              <div className="home-frame home-only-wide">
                <TerminalCapture data={RELEASED_CAPTURE_FRAMES["cols100/01-model-picker"]} label={t(MODELS_COPY.pickerTerminalLabel)} regionLabel={t(MODELS_COPY.pickerTerminalCaption)} rows={[6, 18]} />
              </div>
              <div className="home-frame home-only-narrow">
                <TerminalCapture data={RELEASED_CAPTURE_FRAMES["cols48/01-model-picker"]} label={t(MODELS_COPY.pickerTerminalLabel)} regionLabel={t(MODELS_COPY.pickerTerminalCaption)} rows={[7, 17]} />
              </div>
              <figcaption className="figure-caption">{t(MODELS_COPY.pickerTerminalCaption)}</figcaption>
            </figure>
            <figure className="figure">
              <div className="figure-frame">
                <DesktopShot id="models" alt={t(MODELS_COPY.pickerDesktopAlt)} />
              </div>
              <figcaption className="figure-caption">{t(MODELS_COPY.pickerDesktopCaption)}</figcaption>
            </figure>
          </div>
        </Section>

        <Section
          id="models-setup"
          title={t(MODELS_COPY.setupTitle)}
          scope={t(MODELS_COPY.setupLead)}
          link={
            <Link href="https://github.com/codewhale-hq/Codewhale/blob/main/docs/PROVIDERS.md" className="section-link">
              {t(MODELS_COPY.providerDocs)}
              <Icon name="external" className="icon" />
            </Link>
          }
        >
          <ol className="steps">
            {MODELS_COPY.steps.map((step, i) => (
              <li key={i}>
                <span className="gs-step-index" aria-hidden="true">{i + 1}</span>
                <h3>{t(step.title)}</h3>
                <p><Rich text={t(step.detail)} /></p>
              </li>
            ))}
          </ol>
          <div className="models-routes">
            <div className="tile">
              <h3 className="models-route-title">{t(MODELS_COPY.routeCompatTitle)}</h3>
              <p>{t(MODELS_COPY.routeCompatBody)}</p>
              <p><Rich text={t(MODELS_COPY.routeCompatConfig)} /></p>
            </div>
          </div>
        </Section>

        {released.counts && (
          <Section id="models-title" title={t(MODELS_COPY.modelsTitle)} scope={t(MODELS_COPY.modelsLead)}>
            <ModelsCatalog models={released.models} locale={locale} />
          </Section>
        )}

        <Section id="providers-title" title={t(MODELS_COPY.listTitle)}>
          <details className="group-card disclosure-row">
            <summary>
              <span>{released.counts ? fill(pickText(MODELS_COPY.providerCount, locale), { count: released.counts.providerRoutes }) : t(MODELS_COPY.listTitle)}</span>
              <Icon name="chevron-down" className="disclosure-chevron" />
            </summary>
            <div className="disclosure-body">
              <div className="data-table-wrap">
                <table className="data-table">
                                    <thead>
                    <tr>
                      <th scope="col">{t(MODELS_COPY.provider)}</th>
                      <th scope="col">{t(MODELS_COPY.id)}</th>
                      <th scope="col">{t(MODELS_COPY.credential)}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {providers.map((provider) => (
                      <tr key={provider.id}>
                        <th scope="row">{provider.label}</th>
                        <td><code>{provider.id}</code></td>
                        <td><code>{provider.env}</code></td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          </details>
          <p className="section-scope mt-5">
            {t(MODELS_COPY.missing)}{" "}
            <Link href="https://github.com/codewhale-hq/Codewhale/issues/new/choose" className="link">{t(MODELS_COPY.request)}</Link>
          </p>
        </Section>
      </div>
    </FallbackRegion>
  );
}
