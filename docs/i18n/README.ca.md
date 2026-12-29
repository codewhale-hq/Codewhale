<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale és un agent de programació de codi obert, escrit en Rust, que pots fer servir en una aplicació d’escriptori o al teu terminal. Tria un model allotjat o local, reparteix la feina entre agents i revisa'n els resultats.**

Baixa l’[aplicació d’escriptori](https://codewhale.net/install#desktop) per a macOS (Apple silicon o Intel) o Linux x64, o instal·la l’aplicació de terminal a macOS o Linux amb aquesta ordre (a Windows x64, fes servir winget; consulta [Instal·lació](#installació)):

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

[Lloc web](https://codewhale.net) · [Documentació](../README.md) · [Registre de canvis](../../CHANGELOG.md) · [Contribuir](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · Català

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 en un terminal després d’una tasca real amb StepFun (step-5): ha editat ls.py, ha esperat aprovació abans d’executar python3 -m unittest -v test_ls.py, ha executat 2 proves superades i n’ha informat el resultat.">

<sub>Sessió real en la versió publicada Codewhale v0.10.5 (fbfb04730783) amb step-5 a StepFun en mode Accept Edits.</sub>

</div>

## Novetats del terminal a la versió 0.10.6

- **Cercar models sense connexió** — `codewhale models --search "hy4.1 flash"`
- **Veure les converses i els agents** — `F6` · `/view`
- **Desar el model de l’agent al seu rol** — `/fleet workers` → `S`
- **Consultar els costos de compactació i els errors de les eines** — `codewhale stats`
- **Activa o desactiva Computer Use** — `/plugin` → **Computer Use**
- **Canvia de compte de ChatGPT** — `/connect openai-codex`

[Notes d’actualització i problemes coneguts](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Instal·lació

### Aplicació d’escriptori

Codewhale Desktop es distribueix com a imatge de disc signada i notaritzada per a macOS (Apple silicon o Intel) i com a paquet apt o AppImage per a Linux x64. Baixa-la des de [codewhale.net/install](https://codewhale.net/install#desktop). Inclou el seu propi motor, de manera que no necessita l’aplicació de terminal, i no afegeix cap ordre `codewhale` al teu terminal. Codewhale Desktop no té baixada per a Windows. A Windows, instal·la l’aplicació de terminal.

### Aplicació de terminal

L’script d’instal·lació de dalt col·loca el binari verificat amb suma de comprovació `codewhale` i el seu àlies curt `codew` a `~/.local/bin` a macOS i Linux. Si la teva shell indica `command not found`, afegeix `~/.local/bin` al `PATH` ([detalls](../INSTALL.md#put-it-on-your-path)). Si l'has instal·lat directament, cerca actualitzacions amb `codewhale update --check` i instal·la-les amb `codewhale update`. Si has fet servir un gestor de paquets, actualitza'l amb el mateix gestor.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Es publiquen binaris precompilats per a Linux, macOS i Windows (x64 i arm64).
**No s'ha provat la 0.10.6 en dispositius físics amb Windows sobre ARM ni amb les primeres versions de Windows 10 (1607).** A Windows ARM64, fes servir npm amb Node.js natiu per a ARM64.
Scoop, Nix, Homebrew a Linux, Android/Termux (vista prèvia) i les baixades manuals es troben a [docs/INSTALL.md](../INSTALL.md); les imatges de contenidor són a [docs/DOCKER.md](../DOCKER.md). Fes servir un sol mètode d’instal·lació per màquina perquè dos binaris no s’amaguin mútuament al `PATH`.

## Inici ràpid

A l’aplicació d’escriptori, tria la carpeta on vols treballar, tria Trust folder quan Codewhale et pregunti si pot treballar amb els fitxers d’aquesta carpeta, connecta un proveïdor de models amb la seva clau API o tria Ollama mentre s’executa al teu ordinador, i després escriu una tasca al quadre de missatges ([cada pas](../INSTALL.md#desktop-app-first-run)).

Al terminal:

1. Fes commit o `git stash` de la teva feina i executa `codewhale` des de l’arrel d’un repositori git.
2. Al terminal de la 0.10.6, tria el primer proveïdor o un model local amb `/connect`. Canvia de proveïdor amb `/provider` o `F3` i de model amb `/model`. Si ja tens un compte de Codewhale, inicia la sessió amb `codewhale login` o `/login`.
3. Dona-li una tasca:

```text
Fix the failing tests and explain what changed.
```

Llegeix l'acció abans d'aprovar-la. Prem `d` per als detalls, `y` per permetre-la un cop o `n` per denegar-la. A la 0.10.6, `a` selecciona el permís per a aquesta conversa. Prem `Enter` per confirmar o `Esc` per tornar enrere. Obre la vista d'agents amb `F6` o `/view` per veure quines converses i quins agents esperen una resposta. Consulta `/help` per a més ordres i dreceres.

## Capacitats

- **Proveïdors i models locals.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash per defecte; [detalls](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, endpoints compatibles amb OpenAI i entorns d’execució locals mitjançant Ollama, vLLM o SGLang. Configura l'encaminament de `/model auto` amb `/router` i consulta la latència i el cost amb `/turn inspect`. Consulta [Proveïdors](../PROVIDERS.md).
- **Rebuts i reversió:** `/receipts` (o `codewhale receipts --last` en sortir) registra fitxers canviats, ordres, crides web/MCP, subagents, aprovacions i errors. `/undo` comprova els punts de restauració i es nega a sobreescriure canvis posteriors. Tria el punt amb `/undo select`. `/restore` pot sobreescriure canvis posteriors i requereix `/trust on` o Full Access. Consulta [Rebuts](../RECEIPTS.md).
- **Subagents, Fleets i fluxos de treball:** Mantén objectius de diversos torns amb `/goal`, delega feina a [subagents](../SUBAGENTS.md), coordina [Fleets](../FLEET.md) per rol i model o executa [fluxos de treball](../WORKFLOW_AUTHORING.md) versionats al repositori. Cal que confirmis cada objectiu persistent que proposi un agent, fins i tot amb Full Access.
- **MCP, skills, hooks i plugins:** Connecta [servidors MCP](../MCP.md), [skills](../SKILLS.md), [plugins](../PLUGINS.md) i [hooks](../HOOKS.md) de cicle de vida. Per defecte, `tool_search` carrega els esquemes de les eines MCP diferides per poder cridar-les directament. Si vols agrupar les crides, `execute_tools` aplica les mateixes regles d’aprovació. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS i versió preliminar per a Windows x64) queda desactivat fins que el revisis i l'activis. Obre `/plugin` per instal·lar l’última versió estable, revisar-ne els permisos i activar-la o desactivar-la. [Configuració i actualitzacions](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Compatibilitat directa:** Llegeix `AGENTS.md` automàticament. Activa `CLAUDE.md`, `.cursorrules` o `.github/copilot-instructions.md` mitjançant `project_instruction_imports` a [config.example.toml](../../config.example.toml). Importa la configuració i els servidors MCP de Claude Code amb `/import-claude`, o instal·la plugins de Claude Code (skills, ordres, perfils d’agent, MCP) i plugins DeepSeek Harness (DSH) amb `/plugin install` ([detalls](../CLAUDE_PLUGIN_COMPAT.md)).

## Punts d’entrada

| Ordre | Propòsit |
| --- | --- |
| `codewhale` | Aplicació interactiva de terminal |
| `codewhale exec "…"` | Executor sense interfície d’una sola tasca per a scripts i CI ([guia](../INSTALL.md#headless-scripts-ci); `--auto` usa Full Access llevat que estigui en sandbox) |
| `codewhale web` | Client web local a `127.0.0.1` ([guia](../WEB.md)) |
| `codewhale review --pr N` | Revisió orientativa de PR a GitHub; [configuració de bot de GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) amb la teva clau |
| `codewhale app-server --http` | [Runtime API](../RUNTIME_API.md) HTTP local per a fils, esdeveniments, aprovacions i diffs per torn |
| `codewhale serve --acp` | Agent Client Protocol per stdio per a editors com Zed |

Tots els punts d’entrada comparteixen un únic motor en Rust ([arquitectura](../ARCHITECTURE.md)). Una [extensió de VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) mantinguda per la comunitat ([codi font](https://github.com/HengQuWorld/CodeWhale-VSCode)) es connecta al mateix motor. Consulta les [últimes notes de versió](https://github.com/codewhale-hq/Codewhale/releases/latest) i el [full de ruta](../ROADMAP.md) per a l’estat actual de versions, escriptori i núvol.

## Permisos, sandboxing i privadesa

`Shift+Tab` alterna els modes de permís: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` només completa). **Accept Edits** (per defecte) aplica edicions dins del repositori git i demana confirmació abans d’executar ordres. **Ask** demana confirmació abans de fer canvis i executar ordres de l’intèrpret. **Plan** és de només lectura. **Auto-Review** utilitza regles i un model revisor per aprovar crides rutinàries i bloquejar les d’alt risc. **Full Access** omet les aprovacions habituals d'eines i desactiva el sandbox del sistema. Les regles del repositori i la política gestionada continuen vigents. Consulta [Modes](../MODES.md).

A Ask, Accept Edits i Auto-Review, les ordres s’executen dins d’un sandbox del sistema operatiu quan és disponible: Seatbelt a macOS i bubblewrap a Linux (Windows encara no té sandbox del SO). Les ordres en sandbox i les sessions de terminal no poden llegir rutes de credencials com `~/.ssh`, `~/.aws` o fitxers `.env`. Executa `/preview-request` per inspeccionar una petició sortint redactada abans d’enviar-la.

Les claus dels proveïdors es desen localment. Pots triar quines comparteixes amb les sessions al núvol. Iniciar la sessió no les comparteix automàticament. Els models locals no necessiten clau. `/cost` i el peu de pàgina mostren el cost de la sessió quan se'n coneixen les tarifes.

La telemetria agregada està activada per defecte (versió, SO, durada/resultat de la sessió, IDs de proveïdors integrats, IDs de models del catàleg públic integrat (els models personalitzats, privats o locals es compten com `other`), totals de testimonis, recomptes de crides/errors d'eines integrades i comptadors de funcions/errors; ID d'instal·lació aleatori que rota cada 90 dies; mai codi, prompts, converses, noms de models personalitzats/privats, noms de fitxers/repos/branques, credencials ni adreces IP). Consulta els informes en cua amb `codewhale config telemetry --show-pending`. Per desactivar-ne l'enviament, executa l'ordre següent.

```bash
codewhale config set telemetry false
```

En iniciar-se, Codewhale també comprova nous llançaments a GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` per ometre) i, aproximadament cada hora, cerca models nous a `codewhale.net`, o a `models.dev` quan aquell no pot respondre (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` o `[catalog] auto_refresh = false` per ometre; desactivat automàticament en CI i amb `DO_NOT_TRACK`). Detalls: [ordre d'autorització](../AUTHORIZATION_ORDER.md), [sandboxing](../SANDBOX.md) i [telemetria](../TELEMETRY.md).

## Documentació

Aquestes guies descriuen el codi font de la 0.10.6. Compara el resultat de `codewhale --version` amb la [darrera versió publicada](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Comença aquí | Referència |
| --- | --- |
| [Guia d’usuari](../GUIDE.md) | [Configuració](../CONFIGURATION.md) |
| [Instal·lació](../INSTALL.md) | [Arquitectura](../ARCHITECTURE.md) |
| [Proveïdors i models locals](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Modes i permisos](../MODES.md) | [Creació de plugins](../PLUGIN_AUTHORING.md) |
| [Dreceres de teclat](../KEYBINDINGS.md) | [Rebuts](../RECEIPTS.md) |
| [Revisió de pull requests a GitHub](../GITHUB_ACTION.md) | [Tota la documentació](../README.md) |

## Contribució i llicència

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Mur de col·laboradors de Codewhale"></a>

El [mur de col·laboradors](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) registra codi, commits en coautoria, PRs integrades i informes acreditats. Els informes d’errors i propostes de funcionalitats van a [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), les preguntes a [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), i les guies de contribució i l’estructura del projecte són a [CONTRIBUTING.md](../../CONTRIBUTING.md) ([estructura del projecte](../../CONTRIBUTING.md#project-structure)). Uneix-te al nostre [Discord](https://discord.gg/37gfS3ksug) o afegeix `hunterbown` a WeChat per al grup Whale Brothers.

Codewhale va començar com a `deepseek-tui` i manté la retrocompatibilitat amb la seva configuració i les seves sessions. Es manté de manera independent i no està afiliat a DeepSeek ni a cap altre proveïdor de models.

[MIT](../../LICENSE). Avisos de tercers: [fonts incloses](../../THIRD_PARTY_NOTICES.md) i [dissenys adaptats](../THIRD_PARTY_NOTICES.md).
