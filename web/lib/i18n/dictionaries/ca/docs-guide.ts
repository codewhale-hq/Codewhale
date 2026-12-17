import type { DocsGuideDict } from "../types";

/**
 * Catalan dictionary for the docs "Getting started" page. Latin script —
 * the reference body typography is kept.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "Primers passos · Documentació de Codewhale",
  metaDescription:
    "Necessites l’aplicació d’escriptori o l’aplicació de terminal. Instal·la’n una, connecta un model i comença la teva primera tasca. Afegeix un Fleet quan vulguis tenir una llista de models i rols.",
  bodyClassName: "text-ink-soft leading-relaxed",
  overviewTitle: "Primers passos",
  overviewLead:
    "Necessites l’aplicació d’escriptori o l’aplicació de terminal. Instal·la’n una, connecta el teu model i dona una tasca a Codewhale. Configurar Fleet és opcional.",
  sessionTitle: "Mira una sessió real",
  sessionLead:
    "Segueix una tasca des de la primera petició fins al resultat final.",
  nextTitle: "I ara què",
  sourceNote:
    "Per a més informació, consulta la guia de l’usuari i les dreceres de teclat a la documentació.",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "Instal·la Codewhale, connecta un model i comença la teva primera tasca. Afegeix un Fleet quan vulguis tenir una llista de models i rols.",
  overviewLead:
    "Instal·la Codewhale, connecta el teu model i dona-li una tasca. Configurar Fleet és opcional.",
};
