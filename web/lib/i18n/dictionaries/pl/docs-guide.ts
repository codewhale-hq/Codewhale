import type { DocsGuideDict } from "../types";

/**
 * Polish dictionary for the docs "Getting started" page. Latin script —
 * the reference body typography is kept.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "Pierwsze kroki · Dokumentacja Codewhale",
  metaDescription:
    "Potrzebujesz aplikacji na komputer albo aplikacji terminalowej. Zainstaluj jedną z nich, podłącz model i rozpocznij pierwsze zadanie. Dodaj Fleet, gdy chcesz mieć zestaw modeli i ról.",
  bodyClassName: "text-ink-soft leading-relaxed",
  overviewTitle: "Pierwsze kroki",
  overviewLead:
    "Potrzebujesz aplikacji na komputer albo aplikacji terminalowej. Zainstaluj jedną z nich, podłącz swój model i zleć Codewhale zadanie. Konfiguracja Fleet jest opcjonalna.",
  sessionTitle: "Zobacz prawdziwą sesję",
  sessionLead:
    "Prześledź zadanie od pierwszego polecenia do gotowego wyniku.",
  nextTitle: "Co dalej",
  sourceNote:
    "Więcej informacji znajdziesz w przewodniku użytkownika i opisie skrótów klawiszowych w dokumentacji.",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "Zainstaluj Codewhale, podłącz model i rozpocznij pierwsze zadanie. Dodaj Fleet, gdy chcesz mieć zestaw modeli i ról.",
  overviewLead:
    "Zainstaluj Codewhale, podłącz swój model i zleć mu zadanie. Konfiguracja Fleet jest opcjonalna.",
};
