import type { ComputerUseDict } from "../types";

/**
 * German dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names (Codewhale,
 * Computer Use), the menu items Pause, Stop and Check for updates, and the
 * macOS setting names stay as the app and macOS show them. Register follows
 * the other German dictionaries: knapp, Anrede per Du.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Vorschau · Codewhale",
  metaDescription: "Lass deinen Agenten in macOS- und Windows-Apps arbeiten. Auf dem Mac kannst du den Computer währenddessen weiter nutzen. Lade den Computer-Use-Helfer herunter.",
  title: "Computer Use",
  lead: "Lass deinen Agenten in macOS- und Windows-Apps arbeiten. Auf dem Mac kannst du den Computer währenddessen weiter nutzen.",
  publisher: "Von Codewhale",
  download: "Für den Mac herunterladen",
  downloadZip: "ZIP-Archiv (wird vom Updater in der App verwendet)",
  downloadWindows: "Für Windows herunterladen (x64-Vorschau)",
  windowsReceipt: "Windows-SHA-256-Prüfsummen",
  requirements: "macOS 13.5+ (Apple Silicon & Intel) · Windows 11 x64-Vorschau",
  included: "Ein einziger App-Download. Keine separate Node-Installation, kein Compiler nötig.",
  pendingTitle: "Mac-Download in Vorbereitung",
  pendingBody: "Der öffentliche Installer erscheint hier, sobald die Beglaubigung durch Apple und die Release-Prüfungen abgeschlossen sind.",
  unavailableTitle: "Verfügbarkeit des Downloads konnte nicht geprüft werden",
  unavailableBody: "Lade die Seite neu, um es erneut zu versuchen, oder sieh dir unten die veröffentlichten Releases an.",
  releases: "Veröffentlichte Releases",
  receipt: "Prüfdetails zum Download",
  setup: "Computer Use einrichten",
  steps: [
    { title: "App installieren", body: "Öffne das Disk-Image und ziehe Codewhale Computer Use in den Ordner „Programme“. Öffne die App aus „Programme“ und wähle dann Computer Use über das Wal-Symbol in deiner Menüleiste. Unter Windows entpackst du das ZIP und öffnest Codewhale Computer Use.exe." },
    { title: "Berechtigungen prüfen", body: "Über die Einrichtungsschaltflächen öffnest du „Bedienungshilfen“ und „Bildschirmaufnahme“ in den Systemeinstellungen. Welche Berechtigungen du erteilst, entscheidest du. Windows braucht keine zusätzlichen Berechtigungen." },
    { title: "Deinen Agenten verbinden", body: "Führe den unten stehenden MCP-Einrichtungsbefehl für macOS oder Windows aus." },
  ],
  controlsTitle: "Du behältst die Kontrolle",
  controlsBody: "Nach Erteilung der macOS-Berechtigungen arbeitet der Standardmodus ohne Rückfragen für jede App. Von dir gesperrte Apps bleiben gesperrt; Pause unterbricht die Computernutzung und Stop computer use beendet laufende Sitzungen. Strenge Genehmigungen sind optional. Bitte um eine Live-Vorschau, wenn du zusehen möchtest.",
  updateTitle: "Updates, wann du willst",
  updateBody: "Wähle in der App Check for updates. Vor der Installation eines Updates prüft die App den Download, die Codewhale-Signatur und die Beglaubigung durch Apple und behält die vorherige App zur Wiederherstellung. Unter Windows lädst du das neueste ZIP herunter und prüfst seine SHA-256-Prüfsumme.",
  help: "Einrichtung und Fehlerbehebung",
  notes: "Versionshinweise",
  demo: "Hintergrundprüfung ansehen",
  source: "Auf GitHub ansehen",
  platforms: "Die macOS-App ist von Apple beglaubigt. Die Vorschau für Windows 11 x64 ist nicht signiert. Linux ist experimentell, aus dem Quellcode oder mit Docker. Unter Windows und Linux nutzen manche Aktionen deine echte Maus und Tastatur.",
  connectTitle: "Codewhale verbinden",
  connectVersion: "Codewhale 0.10.2 enthält ein älteres Computer-Use-Plugin. Die Installation des Katalogeintrags aktualisiert es nicht. Verbinde den installierten Mac-Helfer direkt über MCP.",
  connectLimit: "Die direkte MCP-Verbindung fügt Werkzeuge ohne Plugin-Skills hinzu. Nutze sie nicht parallel zum älteren integrierten Plugin. Falls dieses aktiviert ist, führe zuerst /plugin disable computer-use aus.",
  connectRuntime: "Die App enthält Node; eine separate Installation ist nicht nötig. Falls sie woanders installiert ist, setze APP auf den tatsächlichen Pfad des App-Bundles.",
  connectReload: "Führe in einer laufenden Terminalsitzung /mcp reload aus und frage:",
  connectPrompt: "Prüfe die Computer-Use-Berechtigungen mit request_access. Sende keine Eingaben.",
  connectExpected: "Prüfe die Antwort auf via: app, die Helferversion und fehlende Berechtigungen. Falls der Helfer fehlt, halte an und folge dem Einrichtungshinweis. Das prüft nur Verbindung und Berechtigungen.",
  connectGuide: "MCP-Einrichtungsanleitung",
  contributeTitle: "Computer Use mitgestalten",
  contributeBody: "Verbessere die Dokumentation oder teste einen Ablauf in einer App und teile reproduzierbare Ergebnisse.",
  contributeGuide: "Leitfaden zum Mitwirken",
  contributeIssue: "Problem melden",
};
