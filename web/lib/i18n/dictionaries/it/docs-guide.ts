import type { DocsGuideDict } from "../types";

/**
 * Italian dictionary for the docs "Getting started" page. Latin script —
 * the reference body typography is kept.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "Primi passi · Documentazione di Codewhale",
  metaDescription:
    "Ti serve l’app desktop o l’app da terminale. Installane una, collega un modello e inizia la tua prima attività. Aggiungi un Fleet quando vuoi avere una lista di modelli e ruoli.",
  bodyClassName: "text-ink-soft leading-relaxed",
  overviewTitle: "Primi passi",
  overviewLead:
    "Ti serve l’app desktop o l’app da terminale. Installane una, collega il tuo modello e assegna un’attività a Codewhale. La configurazione di Fleet è facoltativa.",
  sessionTitle: "Guarda una sessione reale",
  sessionLead:
    "Segui un’attività dalla prima richiesta al risultato finale.",
  nextTitle: "E adesso",
  sourceNote:
    "Per maggiori dettagli, consulta la guida utente e le scorciatoie da tastiera nella documentazione.",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "Installa Codewhale, collega un modello e inizia la tua prima attività. Aggiungi un Fleet quando vuoi avere una lista di modelli e ruoli.",
  overviewLead:
    "Installa Codewhale, collega il tuo modello e assegnagli un’attività. La configurazione di Fleet è facoltativa.",
};
