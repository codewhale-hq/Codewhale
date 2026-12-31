<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale — агент для программирования с открытым исходным кодом, написанный на Rust, которым можно пользоваться в десктопном приложении или в терминале. Выберите облачную или локальную модель, распределите работу между агентами и проверьте результат.**

Скачайте [десктопное приложение](https://codewhale.net/install#desktop) для macOS (Apple silicon или Intel) или Linux x64 либо установите терминальное приложение на macOS или Linux этой командой (в Windows x64 используйте winget; см. [Установка](#установка)):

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

[Сайт](https://codewhale.net) · [Документация](../README.md) · [Журнал изменений](../../CHANGELOG.md) · [Участие](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 в терминале после реальной задачи на StepFun (step-5): отредактировал ls.py, запросил подтверждение перед запуском python3 -m unittest -v test_ls.py, выполнил 2 успешных теста и сообщил результат.">

<sub>Реальная сессия на опубликованном Codewhale v0.10.5 (fbfb04730783) с моделью step-5 на StepFun в режиме Accept Edits.</sub>

</div>

## Что нового в терминале 0.10.6

- **Поиск моделей без подключения к сети** — `codewhale models --search "hy4.1 flash"`
- **Просмотр диалогов и исполнителей** — `F6` · `/view`
- **Сохранение модели в роли исполнителя** — `/fleet workers` → `S`
- **Затраты на сжатие контекста и сбои инструментов** — `codewhale stats`
- **Включить или отключить Computer Use** — `/plugin` → **Computer Use**
- **Сменить аккаунт ChatGPT** — `/connect openai-codex`

[Обновление и известные проблемы](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Установка

### Десктопное приложение

Codewhale Desktop поставляется в виде подписанного и нотаризованного образа диска для macOS (Apple silicon или Intel) и в виде apt-пакета или AppImage для Linux x64. Скачайте его на [codewhale.net/install](https://codewhale.net/install#desktop). В него встроен собственный движок, поэтому терминальное приложение ему не нужно, и он не добавляет команду `codewhale` в ваш терминал. У Codewhale Desktop нет загрузки для Windows. В Windows установите терминальное приложение.

### Терминальное приложение

Скрипт установки выше помещает проверенные по контрольной сумме `codewhale` и его короткий псевдоним `codew` в `~/.local/bin` на macOS и Linux. Если оболочка сообщает `command not found`, добавьте `~/.local/bin` в `PATH` ([подробнее](../INSTALL.md#put-it-on-your-path)). При прямой установке проверьте обновления командой `codewhale update --check` и установите их командой `codewhale update`. Если вы использовали менеджер пакетов, обновляйте через него же.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Готовые бинарные файлы выпускаются для Linux, macOS и Windows (x64 и arm64).
**Версия 0.10.6 не проверялась на реальных устройствах с Windows на ARM или ранними версиями Windows 10 (1607).** На Windows ARM64 используйте npm с нативной версией Node.js для ARM64.
Scoop, Nix, Homebrew для Linux, Android/Termux (превью) и ручная загрузка описаны в [docs/INSTALL.md](../INSTALL.md); образы контейнеров — в [docs/DOCKER.md](../DOCKER.md). Используйте один способ установки на машину, чтобы два бинарных файла не перекрывали друг друга в `PATH`.

## Быстрый старт

В десктопном приложении выберите папку, в которой хотите работать, выберите Trust folder, когда Codewhale спросит, может ли он работать с файлами в этой папке, подключите провайдера модели с его API-ключом или выберите Ollama, пока она запущена на вашем компьютере, затем введите задачу в поле сообщения ([каждый шаг](../INSTALL.md#desktop-app-first-run)).

В терминале:

1. Закоммитьте или отложите (stash) текущие изменения, затем запустите `codewhale` из корня git-репозитория.
2. В терминале 0.10.6 самостоятельно выберите первого провайдера или локальную модель через `/connect`. Сменить провайдера можно через `/provider` или `F3`, а модель через `/model`. Для входа в существующую учётную запись Codewhale используйте `codewhale login` или `/login`.
3. Дайте задачу:

```text
Fix the failing tests and explain what changed.
```

Прочитайте описание действия. Нажмите `d` для подробностей, `y` для разового разрешения или `n` для отказа. В 0.10.6 клавиша `a` выделяет разрешение для текущего разговора. Подтвердите выбор клавишей `Enter` или вернитесь с помощью `Esc`. Откройте список агентов через `F6` или `/view`, чтобы найти разговоры и исполнителей, ждущих ответа. Другие команды и сочетания клавиш доступны в `/help`.

## Возможности

- **Провайдеры и локальные модели.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash по умолчанию; [подробнее](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, OpenAI-совместимые точки доступа и локальные среды через Ollama, vLLM или SGLang. Настройте маршрутизацию для `/model auto` через `/router`, а задержку и стоимость проверьте через `/turn inspect`. См. [Провайдеры](../PROVIDERS.md).
- **Квитанции и откат:** `/receipts` (или `codewhale receipts --last` после выхода) фиксирует изменённые файлы, команды, веб-/MCP-вызовы, субагентов, подтверждения и ошибки. `/undo` проверяет точки восстановления и отказывается перезаписывать последующие правки. Выберите точку через `/undo select`. Команда `/restore` может перезаписать последующие правки и требует `/trust on` или Full Access. См. [Квитанции](../RECEIPTS.md).
- **Субагенты, флоты и рабочие процессы:** ведите многоходовые цели через `/goal`, делегируйте задачи [субагентам](../SUBAGENTS.md), координируйте [флоты (Fleets)](../FLEET.md) с разными ролями и моделями или запускайте хранящиеся в репозитории [рабочие процессы](../WORKFLOW_AUTHORING.md). Каждую долгосрочную цель, предложенную агентом, нужно подтвердить даже в Full Access.
- **MCP, навыки, хуки и плагины:** подключайте [MCP-серверы](../MCP.md), [навыки](../SKILLS.md), [плагины](../PLUGINS.md) и [хуки](../HOOKS.md) жизненного цикла. По умолчанию `tool_search` загружает схемы инструментов MCP по мере необходимости для прямого вызова. С помощью `execute_tools` можно объединять вызовы в группы по тем же правилам подтверждения. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS и предварительная версия для Windows x64) остаётся выключенным до вашей проверки и включения. В `/plugin` можно установить последнюю стабильную версию, проверить права доступа и включить или выключить плагин. [Настройка и обновления](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Прямая совместимость:** автоматически читает `AGENTS.md`. Подключите `CLAUDE.md`, `.cursorrules` или `.github/copilot-instructions.md` через `project_instruction_imports` в [config.example.toml](../../config.example.toml). Импортируйте настройки Claude Code и MCP-серверы командой `/import-claude` или устанавливайте плагины Claude Code (навыки, команды, профили агентов, MCP) и плагины DeepSeek Harness (DSH) через `/plugin install` ([подробнее](../CLAUDE_PLUGIN_COMPAT.md)).

## Точки входа

| Команда | Назначение |
| --- | --- |
| `codewhale` | Интерактивное терминальное приложение |
| `codewhale exec "…"` | Автономный запуск одной задачи для скриптов и CI ([руководство](../INSTALL.md#headless-scripts-ci); `--auto` использует Full Access без песочницы) |
| `codewhale web` | Локальный веб-клиент на `127.0.0.1` ([руководство](../WEB.md)) |
| `codewhale review --pr N` | Рекомендательная проверка PR на GitHub; [настройка GitHub-бота](../GITHUB_ACTION.md#set-up-your-own-bot) работает на вашем ключе |
| `codewhale app-server --http` | Локальный HTTP [Runtime API](../RUNTIME_API.md) для потоков, событий, подтверждений и пошаговых диффов |
| `codewhale serve --acp` | Agent Client Protocol поверх stdio для редакторов вроде Zed |

Все точки входа используют один движок на Rust ([архитектура](../ARCHITECTURE.md)). К тому же движку подключается поддерживаемое сообществом [расширение для VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) ([исходный код](https://github.com/HengQuWorld/CodeWhale-VSCode)). Актуальное состояние релизов, десктопа и облака см. в [примечаниях к последнему выпуску](https://github.com/codewhale-hq/Codewhale/releases/latest) и [дорожной карте](../ROADMAP.md).

## Права доступа, песочница и приватность

`Shift+Tab` переключает режимы разрешений по кругу: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` отвечает только за автодополнение). **Accept Edits** (по умолчанию) применяет правки внутри git-репозитория и спрашивает разрешение перед командами. **Ask** спрашивает перед правкой файлов и выполнением команд оболочки. **Plan** работает только на чтение. **Auto-Review** использует правила и модель-рецензента, чтобы одобрять рутинные вызовы и блокировать рискованные. **Full Access** пропускает обычные подтверждения вызовов инструментов и отключает песочницу ОС. Правила репозитория и управляемые политики остаются в силе. См. [Режимы](../MODES.md).

В режимах Ask, Accept Edits и Auto-Review команды выполняются в песочнице ОС, где она доступна: Seatbelt на macOS и bubblewrap на Linux (для Windows песочницы ОС пока нет). Команды в песочнице и терминальные сеансы не могут читать пути с учётными данными, такие как `~/.ssh`, `~/.aws` или файлы `.env`. Выполните `/preview-request`, чтобы просмотреть отредактированный исходящий запрос перед отправкой.

Ключи провайдеров хранятся локально. Вы можете выбрать, какие ключи передать облачным сеансам. Сам вход в учётную запись ключи не передаёт. Локальные модели не требуют ключей. Если тарифы известны, `/cost` и нижняя строка показывают стоимость сеанса.

Агрегированная телеметрия включена по умолчанию (версия, ОС, длительность и исход сеанса, идентификаторы встроенных провайдеров, идентификаторы моделей из встроенного публичного каталога (пользовательские, приватные и локальные модели записываются как `other`), суммарные токены, счётчики вызовов и ошибок встроенных инструментов, счётчики функций и ошибок; случайный идентификатор установки, меняющийся каждые 90 дней; никогда код, промпты, диалоги, пользовательские/приватные названия моделей, имена файлов/репозиториев/веток, учётные данные или IP-адреса). Проверьте очередь отчётов через `codewhale config telemetry --show-pending`. Чтобы отключить отправку, выполните команду ниже.

```bash
codewhale config set telemetry false
```

При запуске Codewhale также проверяет новые релизы на GitHub (`CODEWHALE_NO_UPDATE_CHECK=1`, чтобы пропустить) и примерно раз в час проверяет новые модели на `codewhale.net` или на `models.dev`, если первый не может ответить (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` или `[catalog] auto_refresh = false`, чтобы отключить; автоматически отключается в CI и при `DO_NOT_TRACK`). Подробнее: [порядок авторизации](../AUTHORIZATION_ORDER.md), [песочница](../SANDBOX.md) и [телеметрия](../TELEMETRY.md).

## Документация

Руководства описывают исходный код 0.10.6. Сравните вывод `codewhale --version` с [последней опубликованной версией](https://github.com/codewhale-hq/Codewhale/releases/latest).

| С чего начать | Справочник |
| --- | --- |
| [Руководство пользователя](../GUIDE.md) | [Конфигурация](../CONFIGURATION.md) |
| [Установка](../INSTALL.md) | [Архитектура](../ARCHITECTURE.md) |
| [Провайдеры и локальные модели](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Режимы и разрешения](../MODES.md) | [Создание плагинов](../PLUGIN_AUTHORING.md) |
| [Горячие клавиши](../KEYBINDINGS.md) | [Квитанции](../RECEIPTS.md) |
| [Проверка PR на GitHub](../GITHUB_ACTION.md) | [Вся документация](../README.md) |

## Участие и лицензия

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Стена участников Codewhale"></a>

[Стена участников](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) учитывает код, совместные коммиты, перенесённые PR и отмеченные отчёты. Сообщения об ошибках и предложения функций направляйте в [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), вопросы — в [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), а правила участия и структуру репозитория смотрите в [CONTRIBUTING.md](../../CONTRIBUTING.md) ([структура проекта](../../CONTRIBUTING.md#project-structure)). Присоединяйтесь в [Discord](https://discord.gg/37gfS3ksug) или добавьте `hunterbown` в WeChat для группы Whale Brothers.

Codewhale начинался как `deepseek-tui` и сохраняет обратную совместимость с его конфигурацией и сеансами. Проект поддерживается независимо и не связан с DeepSeek или каким-либо другим провайдером моделей.

[MIT](../../LICENSE). Уведомления о стороннем коде: [включённые исходники](../../THIRD_PARTY_NOTICES.md) и [адаптированные решения](../THIRD_PARTY_NOTICES.md).
