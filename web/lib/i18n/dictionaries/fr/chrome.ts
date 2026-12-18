import type { ChromeDict } from "../types";

/**
 * French chrome dictionary.
 *
 * Native rewrite mirroring the current English direction — « any model, on
 * your machine », pas l'ancien positionnement « local-first ». Registre en
 * vouvoiement, aligné sur le pack TUI (crates/tui/locales/fr.json) :
 * « Exécutez `{command}` pour confirmer ».
 *
 * Terminologie alignée sur le pack TUI : les modes et les postures de
 * permissions restent littéraux (Plan / Work / Operate, Ask / Auto-Review /
 * Full Access), « receipt » est « reçu », « runtime », `fleet` et `TUI`
 * restent des noms produits. L'apostrophe est typographique (’).
 *
 * Les libellés secondaires de navigation associent le libellé français à un
 * court équivalent anglais — le couple han (文档 / 指引 / …) est le procédé
 * éditorial propre à l'édition anglaise.
 */
export const chrome: ChromeDict = {
  navDocs: "Documentation",
  navContribute: "Contribuer",
  navSignIn: "Se connecter",
  navDesktop: "Bureau",

  navFeatures: "Capacités",
  navModels: "Modèles",
  navPlugins: "Plugins",

  skipToContent: "Aller au contenu principal",

  navPrimaryAria: "Navigation principale",
  navHomeAria: "Accueil de Codewhale",

  installCta: "Installer →",

  dateLocale: "fr-FR",

  menuOpen: "Ouvrir le menu",
  menuClose: "Fermer le menu",
  translationMachineDraft: "Cette traduction est un brouillon automatique qui n'a pas encore été relu par un locuteur natif.",

  themeAuto: "auto",
  themeLight: "clair",
  themeDark: "sombre",
  themeAria: "Thème : {mode} (cliquer pour changer)",
  themeTitle: "Thème · auto / clair / sombre",

  footerProduct: "Produit",
  footerProject: "Projet",
  footerDocs: "Documentation",
  footerGuide: "Premiers pas",
  footerInstall: "Installation",
  footerModels: "Modèles",
  footerFaq: "FAQ",
  footerContribute: "Contribuer",
  footerRoadmap: "Feuille de route",
  footerLicense: "Licence MIT",
  footerMerch: "Boutique",
  footerTerms: "Conditions d’utilisation",
  footerPrivacy: "Confidentialité",
  footerChangelog: "Changements",
  footerCanonicalSource: "Source canonique : ",
  footerReleases: " · Versions : ",
  footerReleasesLink: "Versions GitHub",
  footerSecurity: "Sécurité",
  footerLegal: "Mentions légales",

  switcherLabel: "Langue",
  switcherSwitchTo: "Passer en {label}",
  partialBadge: "(partiel)",

  stateReleased: "Publié",
  stateAvailable: "Disponible",
  stateBeta: "Bêta",
  stateDev: "Version de développement",
  stateOpen: "Ouvert",
  stateInviteOnly: "Sur invitation uniquement",
  stateNotOpen: "Pas encore ouvert",
  stateNotPublic: "Non public",
  stateInSource: "Dans le code source, pas encore publié",
  numbersAsOf: "Au {date}",
  downloadMacos: "Télécharger pour macOS",
  downloadFile: "Télécharger",
  downloadVersion: "Version {version}",
  downloadSize: "Taille {size}",
  downloadChecksum: "Somme de contrôle SHA-256",
  downloadSigned: "Signé et notarisé",
  downloadLinux: "Linux",
  downloadAptTitle: "Installer avec apt",
  downloadAptTrust: "Le dépôt apt est signé avec la clé de Codewhale, et les mises à jour s'installent via apt.",
  downloadAppImage: "Télécharger l'AppImage",
  downloadAppImageTrust: "Vérifiez l'AppImage avec la somme de contrôle SHA-256 affichée. Il ne se met pas encore à jour tout seul.",
  downloadAptFingerprint: "L'empreinte de la clé de signature doit être {fingerprint}. Comparez-la avec la clé que vous avez téléchargée.",
};
