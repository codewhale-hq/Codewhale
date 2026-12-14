import type { DocsGuideDict } from "../types";

/**
 * French dictionary for the docs "Getting started" page. Nominal French
 * typography for a Latin-script locale — the reference body class is kept.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "Premiers pas · Documentation Codewhale",
  metaDescription:
    "Il vous faut l’application de bureau ou l’application de terminal. Installez-en une, connectez un modèle et lancez votre première tâche. Ajoutez un Fleet si vous souhaitez disposer d’une liste de modèles et de rôles.",
  bodyClassName: "text-ink-soft leading-relaxed",
  overviewTitle: "Premiers pas",
  overviewLead:
    "Il vous faut l’application de bureau ou l’application de terminal. Installez-en une, connectez votre modèle et confiez une tâche à Codewhale. La configuration de Fleet est facultative.",
  sessionTitle: "Regarder une vraie session",
  sessionLead:
    "Suivez une tâche, de la première demande au résultat final.",
  nextTitle: "Et ensuite",
  sourceNote:
    "Pour en savoir plus, consultez le guide utilisateur et les raccourcis clavier dans la documentation.",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "Installez Codewhale, connectez un modèle et lancez votre première tâche. Ajoutez un Fleet si vous souhaitez disposer d’une liste de modèles et de rôles.",
  overviewLead:
    "Installez Codewhale, connectez votre modèle et confiez-lui une tâche. La configuration de Fleet est facultative.",
};
