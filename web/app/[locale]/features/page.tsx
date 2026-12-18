import { PageHeader } from "@/components/page-header";
import { InlineCode } from "@/components/route/inline-code";
import { Status, type StatusTone } from "@/components/status-badge";
import { BUILD_FACTS } from "@/lib/facts";
import { desktopDownloads } from "@/lib/desktop-release";
import { capabilityViews, runtimeCapabilityContext } from "@/lib/capabilities";
import type { LocalizedText } from "@/lib/content/vocabulary";
import { featureDocsHref, type FeatureStatus, type SurfaceStatus } from "@/lib/features";
import { fill, getFeatures, pickText } from "@/lib/i18n/dictionaries";
import { stateLabel } from "@/lib/surface-states";
import { buildPageMetadata, SITE_URL } from "@/lib/page-meta";

const TONES: Record<FeatureStatus | SurfaceStatus, StatusTone> = {
  stable: "ready", flagged: "attention", experimental: "idle", partial: "attention", preview: "attention", none: "idle",
};

const OVERVIEW_HEADING: LocalizedText = {
  en: "Core capabilities",
  zh: "核心能力",
};

const OVERVIEW_ITEMS: readonly { id: string; title: LocalizedText; body: LocalizedText }[] = [
  {
    id: "any-model",
    title: { en: "Any model", zh: "任意模型" },
    body: {
      en: "Switch between built-in providers, OpenAI-compatible endpoints, or local models with `/provider` and `/model` between turns.",
      zh: "通过 `/provider` 和 `/model` 在内置提供商、OpenAI 兼容端点或本地模型之间按轮切换。",
    },
  },
  {
    id: "receipts-undo",
    title: { en: "Session receipts and /undo", zh: "会话回执与 /undo" },
    body: {
      en: "Every session records the files changed, the commands run, and each approval, and `/undo` reverts recorded file edits.",
      zh: "每次会话都会记录修改的文件、运行的命令和每次审批，使用 `/undo` 可撤销已记录的文件改动。",
    },
  },
  {
    id: "multi-agent-fleets",
    title: { en: "Multi-agent Fleets", zh: "多智能体 Fleet" },
    body: {
      en: "Split one task across sub-agents with distinct roles while a Fleet ledger tracks progress across restarts.",
      zh: "将一项任务拆分给不同角色的子智能体协作完成，并由 Fleet 账本在重启后保留进度。",
    },
  },
  {
    id: "os-sandbox",
    title: { en: "Default-on OS sandbox", zh: "默认开启的系统沙箱" },
    body: {
      en: "Commands run inside an OS sandbox on macOS and Linux by default, keeping your approval posture explicit.",
      zh: "在 macOS 和 Linux 上默认于系统沙箱内执行命令，并保持明确的审批姿态。",
    },
  },
  {
    id: "no-account",
    title: { en: "No account required", zh: "无需账号" },
    body: desktopDownloads().length > 0
      ? {
        en: "Download the desktop app or install the terminal app, then work in any repository with your own model key or a local model without signing in.",
        zh: "下载桌面应用或安装终端应用，即可在任意仓库中使用自有模型密钥或本地模型工作，无需登录。",
      }
      : {
        en: "Install Codewhale and run it in any repository using your own model key or a local model without signing in.",
        zh: "安装 Codewhale 后即可在任意仓库中使用自有模型密钥或本地模型运行，无需登录。",
      },
  },
];

export async function generateMetadata({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const t = getFeatures(locale);
  const meta = buildPageMetadata({ path: "/features", locale, title: `${t.title} · Codewhale`, description: t.description });
  return {
    ...meta,
    alternates: {
      ...meta.alternates,
      languages: {
        ...meta.alternates?.languages,
        en: `${SITE_URL}/en/features`,
        zh: `${SITE_URL}/zh/features`,
        "x-default": `${SITE_URL}/en/features`,
      },
    },
  };
}

export default async function FeaturesPage({ params }: { params: Promise<{ locale: string }> }) {
  const { locale } = await params;
  const t = getFeatures(locale);
  const views = capabilityViews(runtimeCapabilityContext(BUILD_FACTS));
  return <>
    <PageHeader title={t.title} lede={t.description} actions={<a href="/features.json" className="btn btn-secondary">{t.exportJson}</a>} />
    <div className="page-body">
      <section className="page-section" aria-labelledby="features-overview-title">
        <div className="section-head">
          <h2 id="features-overview-title" className="section-title">{pickText(OVERVIEW_HEADING, locale)}</h2>
        </div>
        <dl className="ruled-list">
          {OVERVIEW_ITEMS.map((item) => (
            <div key={item.id} id={item.id}>
              <dt>{pickText(item.title, locale)}</dt>
              <dd><InlineCode text={pickText(item.body, locale)} /></dd>
            </div>
          ))}
        </dl>
      </section>
      <p className="muted">{fill(t.notice, { count: views.length, version: BUILD_FACTS.version ?? "?" })}</p>
      <div className="feature-catalogue">
        {views.map(({ feature, availability, name, summary }) => <article key={feature.id} id={feature.id} className="feature-entry">
          <div lang="en" dir="ltr">
            <h2><a href={`#${feature.id}`}>{name}</a></h2>
            <p>{summary}</p>
          </div>
          <div className="feature-states">
            <Status tone={TONES[feature.status]}>{t[feature.status]}</Status>
            {Object.entries(feature.surfaces).map(([surface, state]) => <Status key={surface} tone={TONES[state]}><bdi>{surface.toUpperCase()}</bdi>: {t[state]}</Status>)}
            {feature.flag && <code dir="ltr">{feature.flag}</code>}
            {availability === "in_source"
              ? <Status tone="idle">{stateLabel("in_source", locale)}</Status>
              : feature.since && <code dir="ltr">v{feature.since}</code>}
          </div>
          <a className="section-link" href={featureDocsHref(feature)}>{feature.docs ? t.docs : t.source}</a>
        </article>)}
      </div>
    </div>
  </>;
}
