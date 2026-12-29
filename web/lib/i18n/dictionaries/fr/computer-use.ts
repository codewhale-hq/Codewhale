import type { ComputerUseDict } from "../types";

/**
 * French dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them. Vouvoiement, typographic apostrophe (’) and French
 * guillemets, in line with the other French dictionaries.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Aperçu · Codewhale",
  metaDescription: "Laissez votre agent travailler dans les apps macOS et Windows. Sur Mac, vous pouvez continuer à utiliser l’ordinateur pendant ce temps. Téléchargez l’assistant Computer Use.",
  title: "Computer Use",
  lead: "Laissez votre agent travailler dans les apps macOS et Windows. Sur Mac, vous pouvez continuer à utiliser l’ordinateur pendant ce temps.",
  publisher: "Par Codewhale",
  download: "Télécharger pour Mac",
  downloadZip: "Archive ZIP (utilisée par la mise à jour intégrée)",
  downloadWindows: "Télécharger pour Windows (aperçu x64)",
  windowsReceipt: "Sommes de contrôle SHA-256 pour Windows",
  requirements: "macOS 13.5+ (Apple silicon et Intel) · Aperçu Windows 11 x64",
  included: "Une seule app à télécharger. Aucune installation séparée de Node ni de compilateur.",
  pendingTitle: "Téléchargement Mac en préparation",
  pendingBody: "Le programme d’installation public apparaîtra ici une fois la notarisation Apple et les vérifications de publication terminées.",
  unavailableTitle: "Impossible de vérifier la disponibilité du téléchargement",
  unavailableBody: "Actualisez cette page pour réessayer, ou consultez les versions publiées ci-dessous.",
  releases: "Versions publiées",
  receipt: "Détails de vérification du téléchargement",
  whatsNewTitle: "Nouveautés de la version {version}",
  whatsNewScope: "Ces changements concernent l’app Mac.",
  whatsNewItems: [
    { title: "Lire les pages web et les apps Electron", body: "Votre agent voit la page dans Chrome et VS Code dès le premier coup d’œil." },
    { title: "Faire glisser des éléments dans davantage d’apps", body: "Votre agent peut désormais faire glisser une pièce dans Échecs, par exemple." },
    { title: "Aller plus loin dans les longues listes", body: "Votre agent ouvre par leur nom les lignes situées sous la partie visible d’une liste, y compris dans Réglages Système." },
    { title: "Voir les fenêtres réduites", body: "Votre agent peut consulter une fenêtre réduite sans la rouvrir." },
    { title: "Demander avant davantage d’achats", body: "Votre agent demande aussi confirmation avant d’appuyer sur un bouton d’achat dont le nom vient uniquement du texte qu’il contient." },
  ],
  whatsNewLimits: "Le glisser-déposer ne fonctionne toujours pas dans LibreOffice, et nécessite un port de débogage déjà ouvert dans Chrome, VS Code et les apps similaires. Les boutons d’achat ne sont reconnus que si leur libellé est en anglais.",
  setup: "Configurer Computer Use",
  steps: [
    { title: "Installer l’app", body: "Ouvrez l’image disque et faites glisser Codewhale Computer Use dans « Applications ». Lancez-la depuis « Applications », puis choisissez Computer Use dans l’icône de baleine de votre barre des menus. Sous Windows, décompressez le ZIP et ouvrez Codewhale Computer Use.exe." },
    { title: "Vérifier les autorisations", body: "Les boutons de configuration ouvrent « Accessibilité » et « Enregistrement de l’écran » dans Réglages Système. C’est vous qui décidez des autorisations à accorder. Windows ne demande aucune autorisation supplémentaire." },
    { title: "Connecter votre agent", body: "Dans le terminal Codewhale, ouvrez /plugin et activez Computer Use (Node.js 20 ou ultérieur). À la première installation, vérifiez les accès une fois le téléchargement vérifié par Codewhale. Si le bouton est absent, utilisez la connexion MCP directe ci-dessous." },
  ],
  controlsTitle: "Gardez la main",
  controlsBody: "Après l’octroi des autorisations macOS, le mode standard fonctionne sans demander une autorisation pour chaque app. Les apps que vous bloquez restent inaccessibles ; Pause suspend l’utilisation de l’ordinateur et Stop computer use termine les sessions en cours. L’approbation stricte est facultative. Demandez un aperçu en direct pour suivre les opérations.",
  updateTitle: "Des mises à jour quand vous le décidez",
  updateBody: "Choisissez Check for updates (rechercher les mises à jour) dans l’app. Avant d’installer une mise à jour, l’assistant vérifie le téléchargement, la signature Codewhale et la notarisation Apple, et conserve la version précédente pour pouvoir la restaurer. Sous Windows, téléchargez le dernier ZIP et vérifiez sa somme de contrôle SHA-256.",
  help: "Configuration et dépannage",
  notes: "Notes de version",
  demo: "Voir la vérification en arrière-plan",
  source: "Voir sur GitHub",
  platforms: "L’application macOS est notarisée. L’aperçu pour Windows 11 x64 n’est pas signé. Linux est expérimental, depuis les sources ou avec Docker. Sous Windows et Linux, certaines actions utilisent votre souris et votre clavier réels.",
  connectTitle: "Connexion MCP directe",
  connectVersion: "Codewhale 0.10.2 intègre une ancienne version du plugin Computer Use. Installer son entrée dans le catalogue ne la met pas à jour. Connectez directement l’application auxiliaire Mac installée via MCP.",
  connectLimit: "La connexion MCP directe ajoute des outils sans les compétences du plugin. Pour éviter les doublons, si le plugin est actif, exécutez d’abord /plugin disable computer-use.",
  connectRuntime: "L’application inclut Node ; aucune installation séparée n’est nécessaire. Si elle est installée ailleurs, attribuez à APP le chemin réel du paquet de l’application.",
  connectReload: "Dans une session de terminal en cours, exécutez /mcp reload, puis demandez :",
  connectPrompt: "Vérifie les autorisations de Computer Use avec request_access. N’envoie aucune saisie.",
  connectExpected: "Vérifiez via: app, la version de l’application auxiliaire et les autorisations manquantes dans la réponse. Si l’application auxiliaire est absente, arrêtez-vous et suivez l’indication de configuration. Ce test vérifie uniquement la connexion et les autorisations.",
  connectGuide: "Guide de configuration MCP",
  contributeTitle: "Contribuez à améliorer Computer Use",
  contributeBody: "Améliorez la documentation ou testez un scénario dans une application et partagez des résultats reproductibles.",
  contributeGuide: "Guide de contribution",
  contributeIssue: "Signaler un problème",
};
