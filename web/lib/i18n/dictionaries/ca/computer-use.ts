import type { ComputerUseDict } from "../types";

/**
 * Catalan dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them; the macOS settings and the Applications folder use
 * the names the Catalan system UI shows.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Previsualització · Codewhale",
  metaDescription: "Deixa que el teu agent treballi en aplicacions de macOS i Windows. En un Mac, pots continuar fent servir l’ordinador mentre treballa. Baixa l’auxiliar de Computer Use.",
  title: "Computer Use",
  lead: "Deixa que el teu agent treballi en aplicacions de macOS i Windows. En un Mac, pots continuar fent servir l’ordinador mentre treballa.",
  publisher: "De Codewhale",
  download: "Baixa per a Mac",
  downloadZip: "Arxiu ZIP (el fa servir l’actualitzador integrat)",
  downloadWindows: "Baixa per a Windows (previsualització x64)",
  windowsReceipt: "Sumes de verificació SHA-256 per a Windows",
  requirements: "macOS 13.5 o posterior (Apple silicon i Intel) · Previsualització de Windows 11 x64",
  included: "Una sola baixada. No cal instal·lar Node ni cap compilador a part.",
  pendingTitle: "Baixada per a Mac en preparació",
  pendingBody: "L’instal·lador públic apareixerà aquí quan s’hagin completat la notarització d’Apple i les comprovacions de publicació.",
  unavailableTitle: "No s’ha pogut comprovar la disponibilitat de la baixada",
  unavailableBody: "Actualitza la pàgina per tornar-ho a provar o consulta les versions publicades a sota.",
  releases: "Versions publicades",
  receipt: "Detalls de verificació de la baixada",
  whatsNewTitle: "Novetats de la versió {version}",
  whatsNewScope: "Novetats de la beta de macOS, la versió preliminar sense signar per a Windows x64 i les versions experimentals per a Linux.",
  whatsNewItems: [
    { title: "Comprova on s’escriurà el text", body: "Pots exigir que l’agent escrigui en un camp o una cel·la concrets. Si no pot confirmar la destinació, s’atura abans d’escriure." },
    { title: "Examina una aplicació quan s’obre", body: "En obrir l’aplicació, demana alhora una captura de pantalla i l’arbre d’accessibilitat." },
    { title: "Revisa els permisos del Mac", body: "La comprovació del permís de gravació de pantalla ja no fa cap captura. Si macOS triga a respondre, l’estat queda com a desconegut." },
    { title: "Treballa en segon pla al Windows", body: "Computer Use prova primer els controls d’accessibilitat. Algunes accions encara fan servir el ratolí o el teclat." },
    { title: "Llegeix fulls de càlcul al Linux", body: "L’agent pot llegir els valors de les cel·les visibles, la selecció actual i el format del text." },
  ],
  whatsNewLimits: "Les accions d’un lot comparteixen un únic límit de temps. Si s’esgota, comprova quins passos ja s’han executat abans de tornar-ho a provar.",
  setup: "Configura Computer Use",
  steps: [
    { title: "Instal·la l’aplicació", body: "Obre la imatge de disc i arrossega Codewhale Computer Use a «Aplicacions». Obre-la des d’«Aplicacions» i tria Computer Use a la icona de la balena de la barra de menús. A Windows, descomprimeix el ZIP i obre Codewhale Computer Use.exe." },
    { title: "Revisa els permisos", body: "Fes servir els botons de configuració per obrir «Accessibilitat» i «Gravació de pantalla» a Configuració del Sistema. Tu decideixes quins permisos concedeixes. Windows no necessita cap permís addicional." },
    { title: "Connecta el teu agent", body: "Al terminal de Codewhale, obre /plugin i activa Computer Use (Node.js 20 o posterior). En instal·lar-lo per primer cop, revisa l’accés quan Codewhale hagi verificat la baixada. Si no hi ha cap interruptor, fes servir la connexió MCP directa de sota." },
  ],
  controlsTitle: "Mantén el control",
  controlsBody: "Després de concedir els permisos de macOS, el mode estàndard funciona sense demanar permís per a cada app. Les apps que bloquegis continuen fora de l’abast; Pause suspèn l’ús de l’ordinador i Stop computer use finalitza les sessions actuals. L’aprovació estricta és opcional. Demana una previsualització en directe quan vulguis veure què fa.",
  updateTitle: "Actualitzacions quan tu vulguis",
  updateBody: "Tria Check for updates (Cerca actualitzacions) a l’aplicació. Abans d’instal·lar una actualització, comprova la baixada, la signatura de Codewhale i la notarització d’Apple, i conserva l’aplicació anterior per si cal recuperar-la. A Windows, baixa el ZIP més recent i comprova’n la suma de verificació SHA-256.",
  help: "Configuració i resolució de problemes",
  notes: "Notes de la versió",
  demo: "Mira la comprovació en segon pla",
  source: "Veure a GitHub",
  platforms: "L’aplicació de macOS està notaritzada. La previsualització per a Windows 11 x64 no està signada. Linux és experimental, des del codi font o amb Docker. A Windows i Linux, algunes accions fan servir el teu ratolí i teclat reals.",
  connectTitle: "Configuració directa de l’MCP",
  connectVersion: "Codewhale 0.10.2 inclou un connector Computer Use antic. Instal·lar l’entrada del catàleg no l’actualitza. Connecta directament l’auxiliar de Mac instal·lat mitjançant MCP.",
  connectLimit: "La connexió MCP directa afegeix eines sense les habilitats del connector. Per evitar eines duplicades, si el connector està activat, executa primer /plugin disable computer-use.",
  connectRuntime: "L’aplicació inclou Node; no cal instal·lar-lo per separat. Si està instal·lada en una altra ubicació, assigna a APP el camí real del paquet de l’aplicació.",
  connectReload: "En una sessió de terminal en execució, executa /mcp reload i demana:",
  connectPrompt: "Comprova els permisos de Computer Use amb request_access. No enviïs cap entrada.",
  connectExpected: "Comprova via: app, la versió de l’auxiliar i els permisos que faltin a la resposta. Si no es troba l’auxiliar, atura’t i segueix la indicació de configuració. Això només comprova la connexió i els permisos.",
  connectGuide: "Guia de configuració MCP",
  contributeTitle: "Ajuda a millorar Computer Use",
  contributeBody: "Millora la documentació o prova un flux de treball en una aplicació i comparteix resultats reproduïbles.",
  contributeGuide: "Guia de contribució",
  contributeIssue: "Informar d’un problema",
};
