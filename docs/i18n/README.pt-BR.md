<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**O Codewhale é um agente de programação open source, escrito em Rust, que você pode usar em um aplicativo desktop ou no seu terminal. Escolha um modelo hospedado ou local, divida o trabalho entre agentes e revise o resultado.**

Baixe o [aplicativo desktop](https://codewhale.net/install#desktop) para macOS (Apple silicon ou Intel) ou Linux x64, ou instale o aplicativo de terminal no macOS ou Linux com este comando (no Windows x64, use o winget; veja [Instalação](#instalação)):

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

[Site](https://codewhale.net) · [Documentação](../README.md) · [Registro de alterações](../../CHANGELOG.md) · [Contribuir](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · Português · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 em um terminal após uma tarefa real com StepFun (step-5): editou ls.py, aguardou aprovação antes de executar python3 -m unittest -v test_ls.py, executou 2 testes com sucesso e relatou o resultado.">

<sub>Sessão real na versão publicada Codewhale v0.10.5 (fbfb04730783) executando step-5 na StepFun no modo Accept Edits.</sub>

</div>

## Novidades do terminal na versão 0.10.6

- **Buscar modelos offline** — `codewhale models --search "hy4.1 flash"`
- **Ver conversas e agentes** — `F6` · `/view`
- **Salvar o modelo do agente na função dele** — `/fleet workers` → `S`
- **Consultar custos de compactação e falhas das ferramentas** — `codewhale stats`
- **Ative ou desative o Computer Use** — `/plugin` → **Computer Use**
- **Troque de conta do ChatGPT** — `/connect openai-codex`

[Notas de atualização e problemas conhecidos](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Instalação

### Aplicativo desktop

O Codewhale Desktop é distribuído como uma imagem de disco assinada e notarizada para macOS (Apple silicon ou Intel) e como pacote apt ou AppImage para Linux x64. Baixe-o em [codewhale.net/install](https://codewhale.net/install#desktop). Ele inclui seu próprio motor, portanto não precisa do aplicativo de terminal e não adiciona o comando `codewhale` ao seu terminal. O Codewhale Desktop não tem download para Windows. No Windows, instale o aplicativo de terminal.

### Aplicativo de terminal

O script de instalação acima coloca o binário verificado por checksum `codewhale` e seu alias curto `codew` em `~/.local/bin` no macOS e no Linux. Se o shell informar `command not found`, adicione `~/.local/bin` ao seu `PATH` ([detalhes](../INSTALL.md#put-it-on-your-path)). Para instalações diretas, consulte as atualizações com `codewhale update --check` e instale-as com `codewhale update`. Se usou um gerenciador de pacotes, atualize pelo mesmo gerenciador.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Binários pré-compilados são distribuídos para Linux, macOS e Windows (x64 e arm64).
**A versão 0.10.6 não foi testada em dispositivos físicos com Windows em ARM ou com as primeiras versões do Windows 10 (1607).** No Windows ARM64, use npm com Node.js nativo para ARM64.
Scoop, Nix, Homebrew no Linux, Android/Termux (prévia) e downloads manuais estão em [docs/INSTALL.md](../INSTALL.md); imagens de contêiner estão em [docs/DOCKER.md](../DOCKER.md). Use apenas um método de instalação por máquina para que dois binários não se sobreponham no `PATH`.

## Início rápido

No aplicativo desktop, escolha a pasta em que você quer trabalhar, escolha Trust folder quando o Codewhale perguntar se pode trabalhar com os arquivos dessa pasta, conecte um provedor de modelos com a chave de API dele ou escolha o Ollama enquanto ele estiver em execução no seu computador e, em seguida, digite uma tarefa na caixa de mensagem ([cada etapa](../INSTALL.md#desktop-app-first-run)).

No terminal:

1. Faça commit ou `git stash` do seu trabalho e execute `codewhale` na raiz de um repositório git.
2. No terminal da versão 0.10.6, escolha o primeiro provedor ou modelo local com `/connect`. Troque de provedor com `/provider` ou `F3` e de modelo com `/model`. Se já tem uma conta Codewhale, entre com `codewhale login` ou `/login`.
3. Envie uma tarefa:

```text
Fix the failing tests and explain what changed.
```

Leia a ação antes de aprová-la. Pressione `d` para ver detalhes, `y` para permitir uma vez ou `n` para negar. Na versão 0.10.6, `a` seleciona a permissão para esta conversa. Pressione `Enter` para confirmar ou `Esc` para voltar. Abra a visualização de agentes com `F6` ou `/view` para ver quais conversas e agentes aguardam sua resposta. Veja mais comandos e atalhos em `/help`.

## Recursos

- **Provedores e modelos locais.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash por padrão; [detalhes](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, endpoints compatíveis com OpenAI e runtimes locais via Ollama, vLLM ou SGLang. Configure o roteamento de `/model auto` com `/router` e consulte a latência e o custo com `/turn inspect`. Veja [Provedores](../PROVIDERS.md).
- **Recibos e reversão:** `/receipts` (ou `codewhale receipts --last` ao sair) registra arquivos alterados, comandos, chamadas web/MCP, subagentes, aprovações e falhas. `/undo` verifica os pontos de restauração e se recusa a sobrescrever alterações posteriores. Escolha o ponto com `/undo select`. `/restore` pode sobrescrever alterações posteriores e exige `/trust on` ou Full Access. Veja [Recibos](../RECEIPTS.md).
- **Subagentes, Fleets e workflows:** Conduza objetivos em vários turnos com `/goal`, delegue trabalho para [subagentes](../SUBAGENTS.md), coordene [Fleets](../FLEET.md) por função e modelo ou execute [workflows](../WORKFLOW_AUTHORING.md) versionados no repositório. Você confirma cada objetivo persistente proposto pelo agente, mesmo em Full Access.
- **MCP, skills, hooks e plugins:** Conecte [servidores MCP](../MCP.md), [skills](../SKILLS.md), [plugins](../PLUGINS.md) e [hooks](../HOOKS.md) de ciclo de vida. Por padrão, `tool_search` carrega os esquemas das ferramentas MCP sob demanda para chamá-las diretamente. Você pode agrupar chamadas com `execute_tools` seguindo as mesmas regras de aprovação. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS e versão prévia para Windows x64) fica desativado até você revisar e ativar o recurso. Abra `/plugin` para instalar a versão estável mais recente, revisar as permissões e ativar ou desativar o plugin. [Configuração e atualizações](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Compatibilidade imediata:** Lê `AGENTS.md` automaticamente. Habilite `CLAUDE.md`, `.cursorrules` ou `.github/copilot-instructions.md` via `project_instruction_imports` em [config.example.toml](../../config.example.toml). Importe configurações e servidores MCP do Claude Code com `/import-claude`, ou instale plugins do Claude Code (skills, comandos, perfis de agente, MCP) e plugins DeepSeek Harness (DSH) com `/plugin install` ([detalhes](../CLAUDE_PLUGIN_COMPAT.md)).

## Pontos de entrada

| Comando | Finalidade |
| --- | --- |
| `codewhale` | Aplicativo interativo de terminal |
| `codewhale exec "…"` | Executor headless de tarefa única para scripts e CI ([guia](../INSTALL.md#headless-scripts-ci); `--auto` usa Full Access salvo em sandbox) |
| `codewhale web` | Cliente web local em `127.0.0.1` ([guia](../WEB.md)) |
| `codewhale review --pr N` | Revisão consultiva de PR no GitHub; [configuração de bot do GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) com sua própria chave |
| `codewhale app-server --http` | [Runtime API](../RUNTIME_API.md) HTTP local para threads, eventos, aprovações e diffs por turno |
| `codewhale serve --acp` | Agent Client Protocol via stdio para editores como Zed |

Todos os pontos de entrada compartilham o mesmo motor em Rust ([arquitetura](../ARCHITECTURE.md)). Uma [extensão para VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) mantida pela comunidade ([código-fonte](https://github.com/HengQuWorld/CodeWhale-VSCode)) conecta-se ao mesmo motor. Consulte as [notas da versão mais recente](https://github.com/codewhale-hq/Codewhale/releases/latest) e o [roadmap](../ROADMAP.md) para ver o status atual de lançamentos, desktop e nuvem.

## Permissões, sandboxing e privacidade

`Shift+Tab` alterna os modos de permissão: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` apenas completa). **Accept Edits** (padrão) aplica edições dentro do repositório git e pergunta antes de executar comandos. **Ask** solicita confirmação antes de editar e executar comandos de shell. **Plan** é somente leitura. **Auto-Review** usa regras e um modelo revisor para aprovar chamadas rotineiras e bloquear as de alto risco. **Full Access** pula as aprovações rotineiras de ferramentas e desativa o sandbox do sistema. As regras do repositório e as políticas gerenciadas continuam em vigor. Veja [Modos](../MODES.md).

Em Ask, Accept Edits e Auto-Review, os comandos rodam em um sandbox do sistema operacional quando disponível: Seatbelt no macOS e bubblewrap no Linux (o Windows ainda não possui sandbox do SO). Comandos em sandbox e sessões de terminal não podem ler caminhos de credenciais como `~/.ssh`, `~/.aws` ou arquivos `.env`. Execute `/preview-request` para inspecionar uma requisição redigida antes do envio.

As chaves dos provedores ficam salvas localmente. Você pode escolher quais compartilhar com as sessões na nuvem. Só entrar na conta não compartilha as chaves. Modelos locais dispensam chave. `/cost` e o rodapé mostram o custo da sessão quando há preços disponíveis.

A telemetria agregada é ativada por padrão (versão, SO, duração e resultado da sessão, IDs de provedores integrados, IDs de modelos do catálogo público integrado (modelos personalizados, privados ou locais viram `other`), totais de tokens, contagens de chamadas/erros de ferramentas integradas e contadores de recursos/erros; ID de instalação aleatório rotacionado a cada 90 dias; nunca código, prompts, conversas, nomes de modelos personalizados/privados, nomes de arquivos/repos/branches, credenciais ou endereços IP). Consulte os relatórios na fila com `codewhale config telemetry --show-pending`. Para desativar o envio, execute o comando a seguir.

```bash
codewhale config set telemetry false
```

Na inicialização, o Codewhale também verifica novas versões no GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` para pular) e, cerca de uma vez por hora, procura novos modelos em `codewhale.net`, ou em `models.dev` quando aquele não pode responder (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` ou `[catalog] auto_refresh = false` para pular; desativado automaticamente em CI e sob `DO_NOT_TRACK`). Detalhes: [ordem de autorização](../AUTHORIZATION_ORDER.md), [sandboxing](../SANDBOX.md) e [telemetria](../TELEMETRY.md).

## Documentação

Estes guias descrevem o código-fonte da versão 0.10.6. Compare a saída de `codewhale --version` com a [versão publicada mais recente](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Comece por aqui | Referência |
| --- | --- |
| [Guia do usuário](../GUIDE.md) | [Configuração](../CONFIGURATION.md) |
| [Instalação](../INSTALL.md) | [Arquitetura](../ARCHITECTURE.md) |
| [Provedores e modelos locais](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Modos e permissões](../MODES.md) | [Criação de plugins](../PLUGIN_AUTHORING.md) |
| [Atalhos de teclado](../KEYBINDINGS.md) | [Recibos](../RECEIPTS.md) |
| [Revisão de pull requests no GitHub](../GITHUB_ACTION.md) | [Toda a documentação](../README.md) |

## Contribuição e licença

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Mural de colaboradores do Codewhale"></a>

O [mural de colaboradores](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) registra código, commits em coautoria, PRs incorporados e relatos creditados. Relatos de bugs e sugestões de recursos vão em [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), dúvidas em [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), e as diretrizes de contribuição e estrutura estão em [CONTRIBUTING.md](../../CONTRIBUTING.md) ([estrutura do projeto](../../CONTRIBUTING.md#project-structure)). Participe no [Discord](https://discord.gg/37gfS3ksug) ou adicione `hunterbown` no WeChat para o grupo Whale Brothers.

O Codewhale começou como `deepseek-tui` e mantém compatibilidade retroativa com suas configurações e sessões. É mantido de forma independente e não tem afiliação com a DeepSeek nem com qualquer outro provedor de modelos.

[MIT](../../LICENSE). Avisos de terceiros: [fontes incluídas](../../THIRD_PARTY_NOTICES.md) e [designs adaptados](../THIRD_PARTY_NOTICES.md).
