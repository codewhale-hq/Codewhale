import { DESKTOP_FIRST_STEPS, INSTALL_COPY } from "@/lib/content/install";
import { pickText } from "@/lib/i18n/dictionaries";

export function DesktopFirstRun({ locale, linux, windows = false, headingLevel = 2, id }: { locale: string; linux: boolean; windows?: boolean; headingLevel?: 2 | 3; id?: string }) {
  const Heading = headingLevel === 2 ? "h2" : "h3";
  return (
    <div className="first-run">
      <div className="first-run-text">
        <Heading id={id} className="first-run-title">
          {pickText(INSTALL_COPY.desktopFirstTitle, locale)}
        </Heading>
        <p className="first-run-need">{pickText(windows ? INSTALL_COPY.desktopNeedWindows : linux ? INSTALL_COPY.desktopNeed : INSTALL_COPY.desktopNeedMac, locale)}</p>
      </div>
      <ol className="first-run-steps" role="list">
        {DESKTOP_FIRST_STEPS.map((step) => (
          <li key={step.en}>{pickText(step, locale)}</li>
        ))}
      </ol>
    </div>
  );
}
