import type { ComputerUseDict } from "../types";

/**
 * Italian dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Anteprima · Codewhale",
  metaDescription: "Lascia che il tuo agente lavori nelle app macOS e Windows. Su Mac puoi continuare a usare il computer mentre lavora. Scarica l’helper di Computer Use.",
  title: "Computer Use",
  lead: "Lascia che il tuo agente lavori nelle app macOS e Windows. Su Mac puoi continuare a usare il computer mentre lavora.",
  publisher: "Di Codewhale",
  download: "Scarica per Mac",
  downloadZip: "Archivio ZIP (usato dall’aggiornamento in-app)",
  downloadWindows: "Scarica per Windows (anteprima x64)",
  windowsReceipt: "Checksum SHA-256 per Windows",
  requirements: "macOS 13.5+ (Apple silicon e Intel) · Anteprima Windows 11 x64",
  included: "Un solo download. Non servono né un’installazione separata di Node né un compilatore.",
  pendingTitle: "Download per Mac in preparazione",
  pendingBody: "L’installer pubblico comparirà qui al termine della notarizzazione Apple e dei controlli di rilascio.",
  unavailableTitle: "Impossibile verificare la disponibilità del download",
  unavailableBody: "Ricarica la pagina per riprovare, oppure consulta le release pubblicate qui sotto.",
  releases: "Release pubblicate",
  receipt: "Dettagli di verifica del download",
  whatsNewTitle: "Novità della versione {version}",
  whatsNewScope: "Queste modifiche riguardano l’app per Mac.",
  whatsNewItems: [
    { title: "Leggere pagine web e app Electron", body: "Il tuo agente vede la pagina in Chrome e VS Code fin dal primo sguardo." },
    { title: "Trascinare elementi in più app", body: "Ora il tuo agente può trascinare un pezzo in Scacchi, per esempio." },
    { title: "Arrivare più in basso negli elenchi lunghi", body: "Il tuo agente apre per nome le righe sotto la parte visibile di un elenco, anche in Impostazioni di Sistema." },
    { title: "Vedere le finestre contratte", body: "Il tuo agente può guardare una finestra contratta lasciandola com’è." },
    { title: "Chiedere prima di più acquisti", body: "Il tuo agente chiede conferma anche prima di premere un pulsante di acquisto il cui nome è dato solo dal testo al suo interno." },
  ],
  whatsNewLimits: "Il trascinamento non funziona ancora in LibreOffice e, in Chrome, VS Code e app simili, richiede una porta di debug già aperta. I pulsanti di acquisto vengono riconosciuti solo se l’etichetta è in inglese.",
  setup: "Configura Computer Use",
  steps: [
    { title: "Installa l’app", body: "Apri l’immagine disco e trascina Codewhale Computer Use in “Applicazioni”. Aprila da “Applicazioni”, poi scegli Computer Use dall’icona della balena nella barra dei menu. Su Windows, estrai lo ZIP e apri Codewhale Computer Use.exe." },
    { title: "Controlla i permessi", body: "Usa i pulsanti di configurazione per aprire “Accessibilità” e “Registrazione schermo” nelle Impostazioni di Sistema. Decidi tu quali permessi concedere. Windows non richiede permessi aggiuntivi." },
    { title: "Collega il tuo agente", body: "Nel terminale di Codewhale apri /plugin e attiva Computer Use (Node.js 20 o successivo). Alla prima installazione, controlla i permessi dopo che Codewhale ha verificato il download. Se non vedi l’interruttore, usa la connessione MCP diretta qui sotto." },
  ],
  controlsTitle: "Mantieni il controllo",
  controlsBody: "Dopo aver concesso i permessi macOS, la modalità standard funziona senza chiedere l’autorizzazione per ogni app. Le app che blocchi restano inaccessibili; Pause sospende l’uso del computer e Stop computer use termina le sessioni attuali. L’approvazione rigorosa è facoltativa. Chiedi un’anteprima dal vivo per seguire le operazioni.",
  updateTitle: "Aggiornamenti quando decidi tu",
  updateBody: "Scegli Check for updates (Controlla aggiornamenti) nell’app. Prima di installare un aggiornamento, l’helper verifica il file scaricato, la firma Codewhale e la notarizzazione Apple, e conserva la versione precedente per il ripristino. Su Windows, scarica lo ZIP più recente e verificane il checksum SHA-256.",
  help: "Configurazione e risoluzione dei problemi",
  notes: "Note di rilascio",
  demo: "Guarda il test in background",
  source: "Visualizza su GitHub",
  platforms: "L’app per macOS è notarizzata da Apple. L’anteprima per Windows 11 x64 non è firmata. Linux è sperimentale, da sorgente o con Docker. Su Windows e Linux alcune azioni usano il tuo mouse e la tua tastiera reali.",
  connectTitle: "Connessione MCP diretta",
  connectVersion: "Codewhale 0.10.2 include una vecchia versione del plugin Computer Use. Installare la voce del catalogo non lo aggiorna. Collega direttamente l’app di supporto Mac installata tramite MCP.",
  connectLimit: "La connessione MCP diretta aggiunge strumenti senza le competenze del plugin. Per evitare duplicati, se il plugin è attivo esegui prima /plugin disable computer-use.",
  connectRuntime: "L’app include Node; non serve installarlo separatamente. Se è installata altrove, imposta APP sul percorso effettivo del bundle dell’app.",
  connectReload: "In una sessione del terminale in esecuzione, esegui /mcp reload e chiedi:",
  connectPrompt: "Controlla le autorizzazioni di Computer Use con request_access. Non inviare alcun input.",
  connectExpected: "Controlla via: app, la versione dell’app di supporto e le autorizzazioni mancanti nella risposta. Se l’app di supporto non è presente, fermati e segui le indicazioni di configurazione. Questo verifica solo la connessione e le autorizzazioni.",
  connectGuide: "Guida alla configurazione MCP",
  contributeTitle: "Aiuta a migliorare Computer Use",
  contributeBody: "Migliora la documentazione o prova un flusso di lavoro in un’app e condividi risultati riproducibili.",
  contributeGuide: "Guida ai contributi",
  contributeIssue: "Segnala un problema",
};
