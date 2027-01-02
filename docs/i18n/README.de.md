<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale ist ein Open-Source-Coding-Agent, geschrieben in Rust, den du in einer Desktop-App oder in deinem Terminal nutzen kannst. Wähle ein gehostetes oder lokales Modell, verteile die Arbeit auf mehrere Agents und prüfe ihre Ergebnisse.**

Lade die [Desktop-App](https://codewhale.net/install#desktop) für macOS (Apple Silicon oder Intel) oder Linux x64 herunter, oder installiere die Terminal-App unter macOS oder Linux mit diesem Befehl (unter Windows x64 nutzt du winget, siehe [Installation](#installation)):

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

[![Latest release](https://img.shields.io/github/v/release/codewhale-hq/Codewhale?label=release)](https://github.com/codewhale-hq/Codewhale/releases/latest)
[![CI](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml/badge.svg)](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml)
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![crates.io](https://img.shields.io/crates/v/codewhale-cli?label=crates.io)](https://crates.io/crates/codewhale-cli)
[![npm](https://img.shields.io/npm/v/codewhale?label=npm)](https://www.npmjs.com/package/codewhale)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](../../LICENSE)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/37gfS3ksug)

[Website](https://codewhale.net) · [Dokumentation](../README.md) · [Changelog](../../CHANGELOG.md) · [Mitwirken](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · Deutsch · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 im Terminal nach einer echten Aufgabe mit StepFun (step-5): hat ls.py bearbeitet, vor dem Ausführen von python3 -m unittest -v test_ls.py um Freigabe gebeten, 2 bestandene Tests ausgeführt und das Ergebnis zusammengefasst.">

<sub>Echte Sitzung mit der veröffentlichten Version Codewhale v0.10.5 (fbfb04730783) und step-5 über StepFun im Modus Accept Edits.</sub>

</div>

## Neues in der Terminalversion 0.10.6

- **Modelle offline suchen** — `codewhale models --search "hy4.1 flash"`
- **Unterhaltungen und Agenten anzeigen** — `F6` · `/view`
- **Das Modell eines Agenten für seine Rolle speichern** — `/fleet workers` → `S`
- **Kosten der Kontextkomprimierung und Werkzeugfehler prüfen** — `codewhale stats`
- **Computer Use ein- oder ausschalten** — `/plugin` → **Computer Use**
- **ChatGPT-Konto wechseln** — `/connect openai-codex`

[Updatehinweise und bekannte Probleme](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Installation

### Desktop-App

Codewhale Desktop gibt es als signiertes, notarisiertes Disk-Image für macOS (Apple Silicon oder Intel) und als apt-Paket oder AppImage für Linux x64. Lade es von [codewhale.net/install](https://codewhale.net/install#desktop) herunter. Es bringt seine eigene Engine mit, braucht also die Terminal-App nicht, und es fügt deinem Terminal keinen Befehl `codewhale` hinzu. Codewhale Desktop hat keinen Download für Windows. Unter Windows installierst du die Terminal-App.

### Terminal-App

Das Installationsskript oben legt das prüfsummengeprüfte Binary `codewhale` samt kurzem Alias `codew` unter macOS und Linux in `~/.local/bin` ab. Meldet deine Shell `command not found`, füge `~/.local/bin` zu deinem `PATH` hinzu ([Details](../INSTALL.md#put-it-on-your-path)). Bei direkter Installation suchst du mit `codewhale update --check` nach Updates und installierst sie mit `codewhale update`. Hast du einen Paketmanager verwendet, aktualisiere Codewhale damit.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Vorkompilierte Binaries erscheinen für Linux, macOS und Windows (x64 und arm64).
**0.10.6 wurde weder unter Windows auf ARM noch unter frühen Windows-10-Versionen (1607) auf echten Geräten getestet.** Verwende unter Windows ARM64 npm mit der nativen ARM64-Version von Node.js.
Scoop, Nix, Homebrew unter Linux, Android/Termux (Vorschau) und manuelle Downloads stehen in [docs/INSTALL.md](../INSTALL.md); Container-Images in [docs/DOCKER.md](../DOCKER.md). Nutze pro Rechner nur eine Installationsmethode, damit sich zwei Binaries im `PATH` nicht gegenseitig verdecken.

## Schnellstart

Wähle in der Desktop-App den Ordner, in dem du arbeiten willst, wähle Trust folder, wenn Codewhale fragt, ob es mit den Dateien in diesem Ordner arbeiten darf, verbinde einen Modellanbieter mit seinem API-Schlüssel oder wähle Ollama, während es auf deinem Computer läuft, und gib dann eine Aufgabe in das Nachrichtenfeld ein ([jeder Schritt](../INSTALL.md#desktop-app-first-run)).

Im Terminal:

1. Committe oder stashe deine Arbeit und starte `codewhale` im Wurzelverzeichnis eines Git-Repositories.
2. Wähle im Terminal von 0.10.6 mit `/connect` selbst den ersten Anbieter oder ein lokales Modell. Mit `/provider` oder `F3` wechselst du den Anbieter, mit `/model` das Modell. Bei einem bestehenden Codewhale-Konto meldest du dich mit `codewhale login` oder `/login` an.
3. Gib eine Aufgabe ein:

```text
Fix the failing tests and explain what changed.
```

Lies die Aktion vor der Freigabe. `d` zeigt Details, `y` erlaubt sie einmal, `n` lehnt sie ab. In 0.10.6 markiert `a` die Freigabe für dieses Gespräch. Bestätige mit `Enter` oder gehe mit `Esc` zurück. Öffne die Agent-Ansicht mit `F6` oder `/view`, um wartende Gespräche und Worker zu finden. Weitere Befehle und Tastenkürzel zeigt `/help`.

## Funktionen

- **Anbieter und lokale Modelle.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash als Standard; [Details](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, OpenAI-kompatible Endpunkte sowie lokale Runtimes über Ollama, vLLM oder SGLang. Richte mit `/router` das Routing für `/model auto` ein. Prüfe Latenz und Kosten mit `/turn inspect`. Siehe [Anbieter](../PROVIDERS.md).
- **Belege und Rollback:** `/receipts` (oder `codewhale receipts --last` nach dem Beenden) protokolliert geänderte Dateien, Befehle, Web-/MCP-Aufrufe, Sub-Agents, Freigaben und Fehler. `/undo` prüft die Wiederherstellungspunkte und überschreibt keine späteren Änderungen. Mit `/undo select` wählst du den Zielpunkt aus. `/restore` kann spätere Änderungen überschreiben und erfordert `/trust on` oder Full Access. Siehe [Belege](../RECEIPTS.md).
- **Sub-Agents, Fleets und Workflows:** Verfolge mehrstufige Ziele mit `/goal`, delegiere Aufgaben an [Sub-Agents](../SUBAGENTS.md), koordiniere rollen- und modellspezifische [Fleets](../FLEET.md) oder führe im Repository versionierte [Workflows](../WORKFLOW_AUTHORING.md) aus. Auch mit Full Access bestätigst du jedes dauerhafte Ziel, das ein Agent vorschlägt.
- **MCP, Skills, Hooks und Plugins:** Binde [MCP-Server](../MCP.md), [Skills](../SKILLS.md), [Plugins](../PLUGINS.md) und Lifecycle-[Hooks](../HOOKS.md) ein. Standardmäßig lädt `tool_search` die Schemata zurückgestellter MCP-Werkzeuge für direkte Aufrufe. Mit `execute_tools` kannst du Aufrufe unter denselben Freigaberegeln bündeln. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS und Vorschau für Windows x64) bleibt aus, bis du es geprüft und aktiviert hast. Öffne `/plugin`, um die neueste stabile Version zu installieren, die Zugriffsrechte zu prüfen und das Plugin ein- oder auszuschalten. [Einrichtung und Updates](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Direkte Kompatibilität:** Liest `AGENTS.md` automatisch. Aktiviere `CLAUDE.md`, `.cursorrules` oder `.github/copilot-instructions.md` über `project_instruction_imports` in [config.example.toml](../../config.example.toml). Importiere Einstellungen und MCP-Server aus Claude Code mit `/import-claude` oder installiere Claude-Code-Plugins (Skills, Befehle, Agent-Profile, MCP) und DeepSeek-Harness-(DSH)-Plugins mit `/plugin install` ([Details](../CLAUDE_PLUGIN_COMPAT.md)).

## Einstiegspunkte

| Befehl | Zweck |
| --- | --- |
| `codewhale` | Interaktive Terminal-App |
| `codewhale exec "…"` | Headless-Einzelaufgaben-Runner für Skripte und CI ([Anleitung](../INSTALL.md#headless-scripts-ci); `--auto` nutzt Full Access, sofern nicht gesandboxt) |
| `codewhale web` | Lokaler Web-Client unter `127.0.0.1` ([Anleitung](../WEB.md)) |
| `codewhale review --pr N` | Hinweisführendes GitHub-PR-Review; [GitHub-Bot-Einrichtung](../GITHUB_ACTION.md#set-up-your-own-bot) läuft mit deinem eigenen Schlüssel |
| `codewhale app-server --http` | Lokale HTTP-[Runtime-API](../RUNTIME_API.md) für Threads, Events, Freigaben und Diffs pro Schritt |
| `codewhale serve --acp` | Agent Client Protocol über stdio für Editoren wie Zed |

Alle Einstiegspunkte teilen sich eine gemeinsame Rust-Engine ([Architektur](../ARCHITECTURE.md)). Eine von der Community gepflegte [VS-Code-Erweiterung](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) ([Quellcode](https://github.com/HengQuWorld/CodeWhale-VSCode)) verbindet sich mit derselben Engine. Den aktuellen Release- sowie Desktop-/Cloud-Status findest du in den [aktuellen Release Notes](https://github.com/codewhale-hq/Codewhale/releases/latest) und der [Roadmap](../ROADMAP.md).

## Berechtigungen, Sandboxing und Datenschutz

`Shift+Tab` schaltet die Berechtigungsmodi durch: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` vervollständigt nur). **Accept Edits** (Standard) wendet Änderungen im Git-Repository direkt an und fragt vor Befehlen nach. **Ask** fragt vor Änderungen und Shell-Befehlen. **Plan** arbeitet rein lesend. **Auto-Review** nutzt Regeln und ein Review-Modell, um Routineaufrufe freizugeben und risikoreiche zu blockieren. **Full Access** überspringt reguläre Werkzeugfreigaben und deaktiviert die OS-Sandbox. Repository-Regeln und verwaltete Richtlinien gelten weiter. Siehe [Modi](../MODES.md).

In Ask, Accept Edits und Auto-Review laufen Befehle nach Möglichkeit in einer OS-Sandbox: Seatbelt unter macOS und bubblewrap unter Linux (Windows bietet noch keine OS-Sandbox). Gesandboxte Befehle und Terminalsitzungen können keine Zugangsdaten-Pfade wie `~/.ssh`, `~/.aws` oder `.env`-Dateien lesen. Mit `/preview-request` prüfst du eine geschwärzte ausgehende Anfrage vor dem Senden.

Anbieterschlüssel werden lokal gespeichert. Du kannst einzelne Schlüssel für Cloud-Sitzungen freigeben. Allein die Anmeldung gibt sie nicht frei. Lokale Modelle benötigen keinen Schlüssel. Bei bekannten Preisen zeigen `/cost` und die Fußzeile die Sitzungskosten.

Aggregierte Telemetrie ist standardmäßig aktiv (Version, Betriebssystem, Sitzungsdauer/-ergebnis, eingebaute Anbieter-IDs, Modell-IDs aus dem mitgelieferten öffentlichen Katalog (eigene, private oder lokale Modelle werden als `other` gezählt), Token-Summen, Aufruf-/Fehlerzahlen eingebauter Werkzeuge und Funktions-/Fehlerzähler; zufällige, alle 90 Tage rotierende Installations-ID; niemals Code, Prompts, Gespräche, eigene/private Modellnamen, Datei-/Repo-/Branch-Namen, Zugangsdaten oder IP-Adressen). Mit `codewhale config telemetry --show-pending` siehst du ausstehende Berichte. Um die Übermittlung abzuschalten, führe diesen Befehl aus.

```bash
codewhale config set telemetry false
```

Beim Start prüft Codewhale außerdem GitHub auf neue Releases (`CODEWHALE_NO_UPDATE_CHECK=1` zum Überspringen) und sucht etwa stündlich bei `codewhale.net` nach neuen Modellen, oder bei `models.dev`, wenn dort keine Antwort kommt (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` oder `[catalog] auto_refresh = false` zum Überspringen; in CI und bei `DO_NOT_TRACK` automatisch unterdrückt). Details: [Autorisierungsreihenfolge](../AUTHORIZATION_ORDER.md), [Sandboxing](../SANDBOX.md) und [Telemetrie](../TELEMETRY.md).

## Dokumentation

Diese Anleitungen beziehen sich auf den Quellcode von 0.10.6. Vergleiche die Ausgabe von `codewhale --version` mit der [zuletzt veröffentlichten Version](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Einstieg | Referenz |
| --- | --- |
| [Benutzerhandbuch](../GUIDE.md) | [Konfiguration](../CONFIGURATION.md) |
| [Installation](../INSTALL.md) | [Architektur](../ARCHITECTURE.md) |
| [Anbieter und lokale Modelle](../PROVIDERS.md) | [Runtime-API](../RUNTIME_API.md) |
| [Modi und Berechtigungen](../MODES.md) | [Plugin-Entwicklung](../PLUGIN_AUTHORING.md) |
| [Tastenkürzel](../KEYBINDINGS.md) | [Belege](../RECEIPTS.md) |
| [GitHub-Pull-Request-Review](../GITHUB_ACTION.md) | [Gesamte Dokumentation](../README.md) |

## Mitwirken und Lizenz

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Codewhale-Mitwirkenden-Wand"></a>

Die [Mitwirkenden-Übersicht](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) erfasst Code, Co-Author-Commits, übernommene PRs und genannte Fehlerberichte. Fehlerberichte und Funktionsvorschläge gehören in [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), Fragen in [Discussions](https://github.com/codewhale-hq/Codewhale/discussions); Beitragsrichtlinien und Aufbau stehen in [CONTRIBUTING.md](../../CONTRIBUTING.md) ([Projektstruktur](../../CONTRIBUTING.md#project-structure)). Tritt unserem [Discord](https://discord.gg/37gfS3ksug) bei oder füge `hunterbown` auf WeChat für die Whale-Brothers-Gruppe hinzu.

Codewhale begann als `deepseek-tui` und bleibt abwärtskompatibel zu dessen Konfiguration und Sitzungen. Das Projekt wird unabhängig gepflegt und steht in keiner Verbindung zu DeepSeek oder anderen Modellanbietern.

[MIT](../../LICENSE). Hinweise zu Drittanbietern: [übernommene Quellen](../../THIRD_PARTY_NOTICES.md) und [adaptierte Entwürfe](../THIRD_PARTY_NOTICES.md).
