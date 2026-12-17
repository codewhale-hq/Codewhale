import type { ChromeDict } from "../types";

/**
 * Italian chrome dictionary.
 *
 * Riscrittura nativa nella direzione inglese attuale — «any model, on your
 * machine», non il ritirato posizionamento «local-first». Registro con il
 * tu, lo standard dei tool per sviluppatori in italiano.
 *
 * I modi e le posture di permesso restano letterali (Plan / Work / Operate,
 * Ask / Auto-Review / Full Access); `Runtime`, `fleet` e `TUI` restano nomi
 * di prodotto; «ricevuta» è receipt.
 *
 * Le etichette secondarie di navigazione abbinano l'etichetta italiana a
 * una breve controparte inglese — la coppia Han è il dispositivo editoriale
 * dell'edizione inglese.
 */
export const chrome: ChromeDict = {
  navDocs: "Documentazione",
  navContribute: "Contribuisci",
  navSignIn: "Accedi",
  navDesktop: "Desktop",

  navFeatures: "Capacità",
  navModels: "Modelli",
  navPlugins: "Plugin",

  skipToContent: "Vai al contenuto principale",

  navPrimaryAria: "Navigazione principale",
  navHomeAria: "Home di Codewhale",

  installCta: "Installa →",

  dateLocale: "it-IT",

  menuOpen: "Apri il menu",
  menuClose: "Chiudi il menu",
  translationMachineDraft: "Questa traduzione è una bozza automatica e non è ancora stata rivista da un madrelingua.",

  themeAuto: "auto",
  themeLight: "chiaro",
  themeDark: "scuro",
  themeAria: "Tema: {mode} (clic per cambiare)",
  themeTitle: "Tema · auto / chiaro / scuro",

  footerProduct: "Prodotto",
  footerProject: "Progetto",
  footerDocs: "Documentazione",
  footerGuide: "Primi passi",
  footerInstall: "Installazione",
  footerModels: "Modelli",
  footerFaq: "FAQ",
  footerContribute: "Contribuisci",
  footerRoadmap: "Roadmap",
  footerLicense: "Licenza MIT",
  footerMerch: "Merchandise",
  footerTerms: "Termini di servizio",
  footerPrivacy: "Privacy",
  footerChangelog: "Modifiche",
  footerCanonicalSource: "Sorgente canonico: ",
  footerReleases: " · Release: ",
  footerReleasesLink: "Release di GitHub",
  footerSecurity: "Sicurezza",
  footerLegal: "Note legali",

  switcherLabel: "Lingua",
  switcherSwitchTo: "Passa a {label}",
  partialBadge: "(parziale)",

  stateReleased: "Rilasciato",
  stateAvailable: "Disponibile",
  stateBeta: "Beta",
  stateDev: "Build di sviluppo",
  stateOpen: "Aperto",
  stateInviteOnly: "Solo su invito",
  stateNotOpen: "Non ancora aperto",
  stateNotPublic: "Non pubblico",
  stateInSource: "Nel codice sorgente, non ancora rilasciato",
  numbersAsOf: "Al {date}",
  downloadMacos: "Scarica per macOS",
  downloadFile: "Scarica",
  downloadVersion: "Versione {version}",
  downloadSize: "Dimensione {size}",
  downloadChecksum: "Checksum SHA-256",
  downloadSigned: "Firmato e notarizzato",
  downloadLinux: "Linux",
  downloadAptTitle: "Installa con apt",
  downloadAptTrust: "Il repository apt è firmato con la chiave di Codewhale e gli aggiornamenti si installano con apt.",
  downloadAppImage: "Scarica l'AppImage",
  downloadAppImageTrust: "Verifica l'AppImage con il checksum SHA-256 mostrato. Non si aggiorna ancora da solo.",
  downloadAptFingerprint: "L'impronta della chiave di firma dovrebbe essere {fingerprint}. Confrontala con la chiave che hai scaricato.",
};
