<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale est un agent de programmation open source, écrit en Rust, que vous pouvez utiliser dans une application de bureau ou dans votre terminal. Choisissez un modèle hébergé ou local, répartissez le travail entre les agents et vérifiez leurs résultats.**

Téléchargez l’[application de bureau](https://codewhale.net/install#desktop) pour macOS (Apple silicon ou Intel) ou Linux x64, ou installez l’application de terminal sur macOS ou Linux avec cette commande (sous Windows x64, utilisez winget ; voir [Installation](#installation)) :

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

[Site web](https://codewhale.net) · [Documentation](../README.md) · [Journal des modifications](../../CHANGELOG.md) · [Contribuer](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · Français · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 dans un terminal après une tâche réelle avec StepFun (step-5) : il a modifié ls.py, demandé confirmation avant d’exécuter python3 -m unittest -v test_ls.py, exécuté 2 tests réussis et présenté le résultat.">

<sub>Session réelle sur la version publiée Codewhale v0.10.5 (fbfb04730783) avec step-5 sur StepFun en mode Accept Edits.</sub>

</div>

## Nouveautés du terminal dans la version 0.10.6

- **Rechercher des modèles hors connexion** — `codewhale models --search "hy4.1 flash"`
- **Voir les conversations et les agents** — `F6` · `/view`
- **Enregistrer le modèle de l’agent dans son rôle** — `/fleet workers` → `S`
- **Consulter les coûts de compression du contexte et les échecs des outils** — `codewhale stats`
- **Activer ou désactiver Computer Use** — `/plugin` → **Computer Use**
- **Changer de compte ChatGPT** — `/connect openai-codex`

[Mise à jour et problèmes connus](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Installation

### Application de bureau

Codewhale Desktop est distribué sous forme d’image disque signée et notarisée pour macOS (Apple silicon ou Intel), et sous forme de paquet apt ou d’AppImage pour Linux x64. Téléchargez-le depuis [codewhale.net/install](https://codewhale.net/install#desktop). Il inclut son propre moteur : il n’a donc pas besoin de l’application de terminal et n’ajoute pas de commande `codewhale` à votre terminal. Codewhale Desktop n’a pas de téléchargement pour Windows. Sous Windows, installez l’application de terminal.

### Application de terminal

Le script d’installation ci-dessus installe le binaire vérifié par somme de contrôle `codewhale` et son alias court `codew` dans `~/.local/bin` sur macOS et Linux. Si votre shell renvoie `command not found`, ajoutez `~/.local/bin` à votre `PATH` ([détails](../INSTALL.md#put-it-on-your-path)). Pour une installation directe, recherchez les mises à jour avec `codewhale update --check` et installez-les avec `codewhale update`. Si vous avez utilisé un gestionnaire de paquets, mettez à jour avec ce même gestionnaire.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Des binaires précompilés sont fournis pour Linux, macOS et Windows (x64 et arm64).
**La version 0.10.6 n’a pas été testée sur des appareils physiques sous Windows sur ARM ni sous les premières versions de Windows 10 (1607).** Sous Windows ARM64, utilisez npm avec Node.js natif pour ARM64.
Scoop, Nix, Homebrew sous Linux, Android/Termux (aperçu) et les téléchargements manuels figurent dans [docs/INSTALL.md](../INSTALL.md) ; les images de conteneur sont dans [docs/DOCKER.md](../DOCKER.md). Utilisez une seule méthode d’installation par machine afin d’éviter qu’un binaire n’en masque un autre dans le `PATH`.

## Démarrage rapide

Dans l’application de bureau, choisissez le dossier dans lequel vous voulez travailler, choisissez Trust folder quand Codewhale demande s’il peut travailler avec les fichiers de ce dossier, connectez un fournisseur de modèles avec sa clé API ou choisissez Ollama pendant qu’il tourne sur votre ordinateur, puis tapez une tâche dans la zone de message ([chaque étape](../INSTALL.md#desktop-app-first-run)).

Dans le terminal :

1. Commitez ou mettez de côté votre travail avec `git stash`, puis lancez `codewhale` à la racine d’un dépôt git.
2. Dans le terminal 0.10.6, choisissez votre premier fournisseur ou un modèle local avec `/connect`. Changez de fournisseur avec `/provider` ou `F3` et de modèle avec `/model`. Si vous avez déjà un compte Codewhale, connectez-vous avec `codewhale login` ou `/login`.
3. Donnez-lui une tâche :

```text
Fix the failing tests and explain what changed.
```

Lisez l’action demandée. Appuyez sur `d` pour les détails, `y` pour l’autoriser une fois ou `n` pour la refuser. Dans la version 0.10.6, `a` sélectionne l’autorisation pour cette conversation. Appuyez sur `Enter` pour confirmer ou sur `Esc` pour revenir en arrière. Ouvrez la vue des agents avec `F6` ou `/view` pour voir quels agents et conversations attendent votre réponse. Consultez `/help` pour les autres commandes et raccourcis.

## Fonctionnalités

- **Fournisseurs et modèles locaux.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash par défaut ; [détails](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, les points de terminaison compatibles OpenAI et les moteurs locaux via Ollama, vLLM ou SGLang. Configurez le routage de `/model auto` avec `/router` et consultez la latence et le coût avec `/turn inspect`. Voir [Fournisseurs](../PROVIDERS.md).
- **Reçus et retour arrière :** `/receipts` (ou `codewhale receipts --last` après fermeture) consigne les fichiers modifiés, commandes, appels web/MCP, sous-agents, approbations et échecs. `/undo` vérifie les points de restauration et refuse d’écraser les modifications ultérieures. Choisissez le point avec `/undo select`. `/restore` peut écraser ces modifications et nécessite `/trust on` ou Full Access. Voir [Reçus](../RECEIPTS.md).
- **Sous-agents, Fleets et workflows :** Suivez des objectifs sur plusieurs tours avec `/goal`, déléguez à des [sous-agents](../SUBAGENTS.md), coordonnez des [Fleets](../FLEET.md) par rôle et par modèle ou exécutez des [workflows](../WORKFLOW_AUTHORING.md) suivis dans le dépôt. Vous confirmez chaque objectif persistant proposé par un agent, même en Full Access.
- **MCP, skills, hooks et plugins :** Connectez des [serveurs MCP](../MCP.md), [skills](../SKILLS.md), [plugins](../PLUGINS.md) et [hooks](../HOOKS.md) de cycle de vie. Par défaut, `tool_search` charge les schémas des outils MCP différés pour les appeler directement. Vous pouvez regrouper les appels avec `execute_tools` en conservant les mêmes règles d’approbation. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS et version préliminaire pour Windows x64) reste désactivé jusqu’à ce que vous le vérifiiez et l’activiez. Ouvrez `/plugin` pour installer la dernière version stable, vérifier les accès et activer ou désactiver le module. [Configuration et mises à jour](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Compatibilité directe :** Lit automatiquement `AGENTS.md`. Activez `CLAUDE.md`, `.cursorrules` ou `.github/copilot-instructions.md` via `project_instruction_imports` dans [config.example.toml](../../config.example.toml). Importez les réglages et serveurs MCP de Claude Code avec `/import-claude`, ou installez des plugins Claude Code (skills, commandes, profils d’agent, MCP) et DeepSeek Harness (DSH) avec `/plugin install` ([détails](../CLAUDE_PLUGIN_COMPAT.md)).

## Points d’entrée

| Commande | Rôle |
| --- | --- |
| `codewhale` | Application interactive en terminal |
| `codewhale exec "…"` | Exécuteur sans interface pour scripts et CI ([guide](../INSTALL.md#headless-scripts-ci) ; `--auto` utilise Full Access sauf en sandbox) |
| `codewhale web` | Client web local sur `127.0.0.1` ([guide](../WEB.md)) |
| `codewhale review --pr N` | Revue consultative de PR GitHub ; [configuration de bot GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) avec votre propre clé |
| `codewhale app-server --http` | [Runtime API](../RUNTIME_API.md) HTTP locale pour fils, événements, approbations et diffs par tour |
| `codewhale serve --acp` | Agent Client Protocol sur stdio pour des éditeurs comme Zed |

Tous les points d’entrée partagent un seul moteur Rust ([architecture](../ARCHITECTURE.md)). Une [extension VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) maintenue par la communauté ([source](https://github.com/HengQuWorld/CodeWhale-VSCode)) se connecte au même moteur. Consultez les [dernières notes de version](https://github.com/codewhale-hq/Codewhale/releases/latest) et la [feuille de route](../ROADMAP.md) pour l’état actuel des versions, du client bureau et du cloud.

## Permissions, sandboxing et confidentialité

`Shift+Tab` fait défiler les modes de permission : **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` ne fait que compléter). **Accept Edits** (par défaut) applique les éditions dans le dépôt git et demande confirmation avant les commandes. **Ask** demande confirmation avant les modifications et les commandes shell. **Plan** est en lecture seule. **Auto-Review** combine des règles et un modèle vérificateur pour approuver les appels courants et bloquer ceux à risque. **Full Access** ignore les demandes d’approbation courantes des outils et désactive le sandbox système. Les règles du dépôt et les politiques administrées restent en vigueur. Voir [Modes](../MODES.md).

Dans Ask, Accept Edits et Auto-Review, les commandes tournent dans un sandbox système lorsque disponible : Seatbelt sur macOS et bubblewrap sur Linux (Windows ne dispose pas encore de sandbox système). Les commandes isolées et les sessions terminal ne peuvent pas lire les emplacements de secrets tels que `~/.ssh`, `~/.aws` ou les fichiers `.env`. Utilisez `/preview-request` pour inspecter une requête sortante expurgée avant son envoi.

Les clés des fournisseurs sont enregistrées localement. Vous pouvez choisir lesquelles partager avec les sessions cloud. Se connecter ne suffit pas à les partager. Les modèles locaux ne nécessitent pas de clé. `/cost` et le pied de page affichent le coût de la session si les tarifs sont connus.

La télémétrie agrégée est activée par défaut (version, OS, durée/issue de session, identifiants de fournisseurs intégrés, identifiants de modèles du catalogue public intégré (les modèles personnalisés, privés ou locaux sont enregistrés comme `other`), totaux de jetons, compteurs d'appels/erreurs d'outils intégrés et compteurs de fonctionnalités/erreurs ; identifiant d'installation aléatoire renouvelé tous les 90 jours ; jamais de code, prompts, conversations, noms de modèles personnalisés/privés, noms de fichiers/dépôts/branches, identifiants ou adresses IP). Consultez les rapports en attente avec `codewhale config telemetry --show-pending`. Pour désactiver leur envoi, exécutez la commande suivante.

```bash
codewhale config set telemetry false
```

Au démarrage, Codewhale vérifie aussi les nouvelles versions sur GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` pour ignorer) et recherche environ toutes les heures de nouveaux modèles sur `codewhale.net`, ou sur `models.dev` quand celui-ci ne peut pas répondre (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` ou `[catalog] auto_refresh = false` pour ignorer ; désactivé automatiquement en CI et sous `DO_NOT_TRACK`). Détails : [ordre d'autorisation](../AUTHORIZATION_ORDER.md), [sandboxing](../SANDBOX.md) et [télémétrie](../TELEMETRY.md).

## Documentation

Ces guides décrivent le code source de la version 0.10.6. Comparez la sortie de `codewhale --version` à la [dernière version publiée](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Pour commencer | Référence |
| --- | --- |
| [Guide utilisateur](../GUIDE.md) | [Configuration](../CONFIGURATION.md) |
| [Installation](../INSTALL.md) | [Architecture](../ARCHITECTURE.md) |
| [Fournisseurs et modèles locaux](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Modes et permissions](../MODES.md) | [Création de plugins](../PLUGIN_AUTHORING.md) |
| [Raccourcis clavier](../KEYBINDINGS.md) | [Reçus](../RECEIPTS.md) |
| [Revue de pull requests GitHub](../GITHUB_ACTION.md) | [Toute la documentation](../README.md) |

## Contribuer et licence

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Mur des contributeurs Codewhale"></a>

Le [mur des contributeurs](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) recense le code, les commits co-signés, les PR reprises et les signalements crédités. Les rapports de bugs et propositions d’évolutions vont dans [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), les questions dans [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), et les règles de contribution ainsi que l’organisation du projet sont dans [CONTRIBUTING.md](../../CONTRIBUTING.md) ([structure du projet](../../CONTRIBUTING.md#project-structure)). Rejoignez-nous sur [Discord](https://discord.gg/37gfS3ksug) ou ajoutez `hunterbown` sur WeChat pour le groupe Whale Brothers.

Codewhale a débuté sous le nom `deepseek-tui` et reste rétrocompatible avec sa configuration et ses sessions. Il est maintenu de manière indépendante et n’est affilié ni à DeepSeek ni à aucun autre fournisseur de modèles.

[MIT](../../LICENSE). Mentions tierces : [sources incluses](../../THIRD_PARTY_NOTICES.md) et [conceptions adaptées](../THIRD_PARTY_NOTICES.md).
