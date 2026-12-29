<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale è un agente di programmazione open source, scritto in Rust, che puoi usare in un’app desktop o nel tuo terminale. Scegli un modello ospitato o locale, distribuisci il lavoro tra gli agenti e controlla i risultati.**

Scarica l’[app desktop](https://codewhale.net/install#desktop) per macOS (Apple silicon o Intel) o Linux x64, oppure installa l’app da terminale su macOS o Linux con questo comando (su Windows x64 usa winget; vedi [Installazione](#installazione)):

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

[Sito web](https://codewhale.net) · [Documentazione](../README.md) · [Registro delle modifiche](../../CHANGELOG.md) · [Contribuire](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · Italiano · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 in un terminale dopo un’attività reale su StepFun (step-5): ha modificato ls.py, atteso approvazione prima di eseguire python3 -m unittest -v test_ls.py, eseguito 2 test superati e riportato il risultato.">

<sub>Sessione reale sulla versione pubblicata Codewhale v0.10.5 (fbfb04730783) con step-5 su StepFun in modalità Accept Edits.</sub>

</div>

## Novità del terminale nella versione 0.10.6

- **Cercare modelli offline** — `codewhale models --search "hy4.1 flash"`
- **Visualizzare conversazioni e agenti** — `F6` · `/view`
- **Salvare il modello dell’agente nel suo ruolo** — `/fleet workers` → `S`
- **Verificare i costi di compattazione e gli errori degli strumenti** — `codewhale stats`
- **Attiva o disattiva Computer Use** — `/plugin` → **Computer Use**
- **Cambia account ChatGPT** — `/connect openai-codex`

[Aggiornamento e problemi noti](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Installazione

### App desktop

Codewhale Desktop è disponibile come immagine disco firmata e notarizzata per macOS (Apple silicon o Intel) e come pacchetto apt o AppImage per Linux x64. Scaricala da [codewhale.net/install](https://codewhale.net/install#desktop). Include il proprio motore, quindi non richiede l’app da terminale, e non aggiunge un comando `codewhale` al tuo terminale. Codewhale Desktop non ha un download per Windows. Su Windows, installa l’app da terminale.

### App da terminale

Lo script di installazione qui sopra installa il binario verificato tramite checksum `codewhale` e il suo alias breve `codew` in `~/.local/bin` su macOS e Linux. Se la shell segnala `command not found`, aggiungi `~/.local/bin` al tuo `PATH` ([dettagli](../INSTALL.md#put-it-on-your-path)). Per le installazioni dirette, cerca aggiornamenti con `codewhale update --check` e installali con `codewhale update`. Se hai usato un gestore di pacchetti, aggiorna con lo stesso gestore.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

I binari precompilati sono distribuiti per Linux, macOS e Windows (x64 e arm64).
**La versione 0.10.6 non è stata provata su dispositivi fisici con Windows su ARM o con le prime versioni di Windows 10 (1607).** Su Windows ARM64 usa npm con Node.js nativo per ARM64.
Scoop, Nix, Homebrew su Linux, Android/Termux (anteprima) e i download manuali si trovano in [docs/INSTALL.md](../INSTALL.md); le immagini container sono in [docs/DOCKER.md](../DOCKER.md). Usa un solo metodo di installazione per macchina così che due binari non si oscurino a vicenda nel `PATH`.

## Avvio rapido

Nell’app desktop, scegli la cartella in cui vuoi lavorare, scegli Trust folder quando Codewhale chiede se può lavorare con i file di quella cartella, collega un provider di modelli con la sua chiave API oppure scegli Ollama mentre è in esecuzione sul tuo computer, quindi scrivi un’attività nella casella dei messaggi ([ogni passaggio](../INSTALL.md#desktop-app-first-run)).

Nel terminale:

1. Esegui commit o `git stash` del tuo lavoro, quindi avvia `codewhale` dalla radice di un repository git.
2. Nel terminale della versione 0.10.6 scegli il primo provider o un modello locale con `/connect`. Cambia provider con `/provider` o `F3` e modello con `/model`. Accedi a un account Codewhale esistente con `codewhale login` o `/login`.
3. Assegna un’attività:

```text
Fix the failing tests and explain what changed.
```

Leggi l'azione prima di approvarla. Premi `d` per i dettagli, `y` per consentirla una volta o `n` per negarla. Nella 0.10.6, `a` seleziona il permesso per questa conversazione. Premi `Enter` per confermare o `Esc` per tornare indietro. Apri la vista agenti con `F6` o `/view` per vedere conversazioni e agenti in attesa della tua risposta. Consulta `/help` per altri comandi e scorciatoie.

## Funzionalità

- **Provider e modelli locali.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash per impostazione predefinita; [dettagli](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, endpoint compatibili con OpenAI e runtime locali tramite Ollama, vLLM o SGLang. Configura l'instradamento di `/model auto` con `/router` e verifica latenza e costi con `/turn inspect`. Vedi [Provider](../PROVIDERS.md).
- **Ricevute e ripristino:** `/receipts` (oppure `codewhale receipts --last` dopo l’uscita) registra file modificati, comandi, chiamate web/MCP, sub-agent, approvazioni ed errori. `/undo` controlla i punti di ripristino e si rifiuta di sovrascrivere le modifiche successive. Scegli il punto con `/undo select`. `/restore` può sovrascrivere modifiche successive e richiede `/trust on` o Full Access. Vedi [Ricevute](../RECEIPTS.md).
- **Sub-agent, Fleet e workflow:** Porta avanti obiettivi su più turni con `/goal`, delega attività ai [sub-agent](../SUBAGENTS.md), coordina [Fleet](../FLEET.md) per ruolo e modello o esegui [workflow](../WORKFLOW_AUTHORING.md) versionati nel repository. Devi confermare ogni obiettivo persistente proposto dall'agente, anche in Full Access.
- **MCP, skill, hook e plugin:** Collega [server MCP](../MCP.md), [skill](../SKILLS.md), [plugin](../PLUGINS.md) e [hook](../HOOKS.md) del ciclo di vita. Per impostazione predefinita, `tool_search` carica gli schemi degli strumenti MCP differiti per chiamarli direttamente. Puoi raggruppare le chiamate con `execute_tools` mantenendo le stesse regole di approvazione. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS e anteprima per Windows x64) resta disattivato finché non lo esamini e lo attivi. Apri `/plugin` per installare la versione stabile più recente, verificare i permessi e attivarla o disattivarla. [Configurazione e aggiornamenti](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Compatibilità immediata:** Legge automaticamente `AGENTS.md`. Abilita `CLAUDE.md`, `.cursorrules` o `.github/copilot-instructions.md` tramite `project_instruction_imports` in [config.example.toml](../../config.example.toml). Importa impostazioni e server MCP di Claude Code con `/import-claude`, oppure installa plugin Claude Code (skill, comandi, profili agente, MCP) e plugin DeepSeek Harness (DSH) con `/plugin install` ([dettagli](../CLAUDE_PLUGIN_COMPAT.md)).

## Punti di ingresso

| Comando | Scopo |
| --- | --- |
| `codewhale` | Applicazione interattiva da terminale |
| `codewhale exec "…"` | Runner headless per singole attività in script e CI ([guida](../INSTALL.md#headless-scripts-ci); `--auto` usa Full Access se non in sandbox) |
| `codewhale web` | Client web locale su `127.0.0.1` ([guida](../WEB.md)) |
| `codewhale review --pr N` | Revisione consultiva di PR GitHub; [configurazione bot GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) con la tua chiave |
| `codewhale app-server --http` | [Runtime API](../RUNTIME_API.md) HTTP locale per thread, eventi, approvazioni e diff per turno |
| `codewhale serve --acp` | Agent Client Protocol su stdio per editor come Zed |

Tutti i punti di ingresso condividono lo stesso motore in Rust ([architettura](../ARCHITECTURE.md)). Un’[estensione VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) mantenuta dalla community ([sorgente](https://github.com/HengQuWorld/CodeWhale-VSCode)) si collega allo stesso motore. Consulta le [ultime note di rilascio](https://github.com/codewhale-hq/Codewhale/releases/latest) e la [roadmap](../ROADMAP.md) per lo stato attuale di release, desktop e cloud.

## Permessi, sandboxing e privacy

`Shift+Tab` scorre le modalità di permesso: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` completa soltanto). **Accept Edits** (predefinita) applica le modifiche dentro il repository git e chiede conferma prima dei comandi. **Ask** chiede conferma prima delle modifiche e dei comandi della shell. **Plan** è di sola lettura. **Auto-Review** usa regole e un modello revisore per approvare le chiamate di routine e bloccare quelle ad alto rischio. **Full Access** salta le approvazioni ordinarie degli strumenti e disattiva il sandbox del sistema. Le regole del repository e le policy gestite restano valide. Vedi [Modalità](../MODES.md).

In Ask, Accept Edits e Auto-Review, i comandi girano in un sandbox del sistema operativo dove disponibile: Seatbelt su macOS e bubblewrap su Linux (Windows non ha ancora un sandbox di sistema). I comandi in sandbox e le sessioni terminale non possono leggere percorsi di credenziali come `~/.ssh`, `~/.aws` o file `.env`. Esegui `/preview-request` per ispezionare una richiesta in uscita oscurata prima dell’invio.

Le chiavi dei provider sono salvate in locale. Puoi scegliere quali condividere con le sessioni nel cloud. Il solo accesso non le condivide. I modelli locali non richiedono chiavi. `/cost` e il piè di pagina mostrano il costo della sessione quando i prezzi sono disponibili.

La telemetria aggregata è attiva per impostazione predefinita (versione, SO, durata/esito della sessione, ID dei provider integrati, ID dei modelli del catalogo pubblico integrato (i modelli personalizzati, privati o locali vengono registrati come `other`), totali dei token, conteggi di chiamate/errori degli strumenti integrati e contatori di funzionalità/errori; ID di installazione casuale ruotato ogni 90 giorni; mai codice, prompt, conversazioni, nomi di modelli personalizzati/privati, nomi di file/repo/branch, credenziali o indirizzi IP). Controlla i rapporti in coda con `codewhale config telemetry --show-pending`. Per disattivare l'invio, esegui questo comando.

```bash
codewhale config set telemetry false
```

All'avvio Codewhale controlla anche eventuali nuove release su GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` per saltare) e, circa ogni ora, cerca nuovi modelli su `codewhale.net`, o su `models.dev` quando il primo non può rispondere (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` o `[catalog] auto_refresh = false` per saltare; disattivato automaticamente in CI e con `DO_NOT_TRACK`). Dettagli: [ordine di autorizzazione](../AUTHORIZATION_ORDER.md), [sandboxing](../SANDBOX.md) e [telemetria](../TELEMETRY.md).

## Documentazione

Queste guide descrivono il codice sorgente della 0.10.6. Confronta l'output di `codewhale --version` con [l'ultima versione pubblicata](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Inizia qui | Riferimento |
| --- | --- |
| [Guida utente](../GUIDE.md) | [Configurazione](../CONFIGURATION.md) |
| [Installazione](../INSTALL.md) | [Architettura](../ARCHITECTURE.md) |
| [Provider e modelli locali](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Modalità e permessi](../MODES.md) | [Creazione di plugin](../PLUGIN_AUTHORING.md) |
| [Scorciatoie da tastiera](../KEYBINDINGS.md) | [Ricevute](../RECEIPTS.md) |
| [Revisione pull request GitHub](../GITHUB_ACTION.md) | [Tutta la documentazione](../README.md) |

## Contribuire e licenza

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Muro dei contributori di Codewhale"></a>

Il [muro dei contributori](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) registra codice, commit in coautoria, PR integrate e segnalazioni accreditate. Segnalazioni di bug e proposte di funzionalità vanno in [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), le domande in [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), mentre le linee guida per contribuire e la struttura del progetto sono in [CONTRIBUTING.md](../../CONTRIBUTING.md) ([struttura del progetto](../../CONTRIBUTING.md#project-structure)). Unisciti su [Discord](https://discord.gg/37gfS3ksug) o aggiungi `hunterbown` su WeChat per il gruppo Whale Brothers.

Codewhale è nato come `deepseek-tui` e rimane retrocompatibile con la sua configurazione e le sue sessioni. È mantenuto in modo indipendente e non è affiliato a DeepSeek né ad alcun altro provider di modelli.

[MIT](../../LICENSE). Note di terze parti: [sorgenti inclusi](../../THIRD_PARTY_NOTICES.md) e [design adattati](../THIRD_PARTY_NOTICES.md).
