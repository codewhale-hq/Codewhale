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
  whatsNewScope: "Nouveautés de la bêta macOS, de la préversion non signée pour Windows x64 et des versions expérimentales pour Linux.",
  whatsNewItems: [
    { title: "Vérifier la cible avant la saisie", body: "Vous pouvez imposer un champ ou une cellule précise. Si l’agent ne peut pas confirmer la cible, il s’arrête avant de saisir du texte." },
    { title: "Examiner une application au lancement", body: "À l’ouverture de l’application, demandez à la fois une capture d’écran et l’arborescence d’accessibilité." },
    { title: "Vérifier les autorisations sur Mac", body: "La vérification de l’accès à l’enregistrement de l’écran ne prend plus de capture. Si macOS tarde à répondre, l’état reste inconnu." },
    { title: "Travailler en arrière-plan sous Windows", body: "Computer Use essaie d’abord les fonctions d’accessibilité. Certaines actions utilisent encore votre souris ou votre clavier." },
    { title: "Lire des feuilles de calcul sous Linux", body: "L’agent peut lire les valeurs des cellules visibles, la sélection et la mise en forme du texte." },
  ],
  whatsNewLimits: "Les actions d’un même lot partagent un délai unique. En cas de dépassement, vérifiez les étapes déjà exécutées avant de réessayer.",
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
