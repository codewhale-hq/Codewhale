<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale — агент для програмування з відкритим вихідним кодом, написаний на Rust, яким можна користуватися в десктопному застосунку або в терміналі. Виберіть хмарну або локальну модель, розподіліть роботу між агентами й перевірте результат.**

Завантажте [десктопний застосунок](https://codewhale.net/install#desktop) для macOS (Apple silicon або Intel) чи Linux x64 або встановіть термінальний застосунок на macOS чи Linux цією командою (у Windows x64 використовуйте winget; див. [Встановлення](#встановлення)):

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

[Сайт](https://codewhale.net) · [Документація](../README.md) · [Журнал змін](../../CHANGELOG.md) · [Участь](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 у терміналі після реального завдання на StepFun (step-5): відредагував ls.py, запросив підтвердження перед запуском python3 -m unittest -v test_ls.py, виконав 2 успішні тести та повідомив результат.">

<sub>Реальний сеанс на опублікованому Codewhale v0.10.5 (fbfb04730783) із моделлю step-5 на StepFun у режимі Accept Edits.</sub>

</div>

## Що нового в терміналі 0.10.6

- **Пошук моделей без підключення до мережі** — `codewhale models --search "hy4.1 flash"`
- **Перегляд розмов і виконавців** — `F6` · `/view`
- **Збереження моделі для ролі виконавця** — `/fleet workers` → `S`
- **Витрати на стиснення контексту та збої інструментів** — `codewhale stats`
- **Увімкнути або вимкнути Computer Use** — `/plugin` → **Computer Use**
- **Змінити обліковий запис ChatGPT** — `/connect openai-codex`

[Оновлення й відомі проблеми](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Встановлення

### Десктопний застосунок

Codewhale Desktop постачається як підписаний і нотаризований образ диска для macOS (Apple silicon або Intel) та як apt-пакет або AppImage для Linux x64. Завантажте його з [codewhale.net/install](https://codewhale.net/install#desktop). Він містить власний рушій, тому термінальний застосунок йому не потрібен, і він не додає команду `codewhale` у ваш термінал. Codewhale Desktop не має завантаження для Windows. У Windows встановіть термінальний застосунок.

### Термінальний застосунок

Скрипт встановлення вище розміщує перевірені за контрольною сумою `codewhale` і короткий псевдонім `codew` у `~/.local/bin` на macOS та Linux. Якщо оболонка повідомляє `command not found`, додайте `~/.local/bin` до `PATH` ([детальніше](../INSTALL.md#put-it-on-your-path)). За прямого встановлення перевірте оновлення командою `codewhale update --check` та встановіть їх командою `codewhale update`. Якщо ви скористалися менеджером пакунків, оновлюйте через нього ж.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Готові бінарні файли постачаються для Linux, macOS і Windows (x64 та arm64).
**Версію 0.10.6 не перевіряли на реальних пристроях із Windows на ARM чи ранніми версіями Windows 10 (1607).** У Windows ARM64 використовуйте npm із нативною версією Node.js для ARM64.
Scoop, Nix, Homebrew для Linux, Android/Termux (попередній перегляд) і ручне завантаження описані в [docs/INSTALL.md](../INSTALL.md); образи контейнерів — у [docs/DOCKER.md](../DOCKER.md). Використовуйте один спосіб встановлення на машину, щоб два бінарні файли не перекривали один одного в `PATH`.

## Швидкий старт

У десктопному застосунку виберіть папку, у якій хочете працювати, виберіть Trust folder, коли Codewhale запитає, чи може він працювати з файлами в цій папці, підключіть провайдера моделі з його API-ключем або виберіть Ollama, поки вона запущена на вашому комп’ютері, потім введіть завдання в поле повідомлення ([кожен крок](../INSTALL.md#desktop-app-first-run)).

У терміналі:

1. Закомітьте або відкладіть (stash) поточну роботу, потім запустіть `codewhale` із кореня git-репозиторію.
2. У терміналі 0.10.6 самостійно виберіть першого провайдера або локальну модель через `/connect`. Змініть провайдера через `/provider` або `F3`, а модель через `/model`. Для входу в наявний обліковий запис Codewhale скористайтеся `codewhale login` або `/login`.
3. Дайте завдання:

```text
Fix the failing tests and explain what changed.
```

Прочитайте опис дії. Натисніть `d` для подробиць, `y` для одноразового дозволу або `n` для відмови. У 0.10.6 клавіша `a` виділяє дозвіл для цієї розмови. Підтвердьте вибір клавішею `Enter` або поверніться через `Esc`. Відкрийте перегляд агентів через `F6` або `/view`, щоб знайти розмови й виконавців, які чекають на вашу відповідь. Інші команди та сполучення клавіш дивіться в `/help`.

## Можливості

- **Провайдери й локальні моделі.** Anthropic, OpenAI, DeepSeek (`deepseek-flash` / V4.1 Flash за замовчуванням; [детальніше](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, OpenAI-сумісні кінцеві точки та локальні середовища через Ollama, vLLM або SGLang. Налаштуйте маршрутизацію для `/model auto` через `/router` і перевірте затримку та вартість через `/turn inspect`. Див. [Провайдери](../PROVIDERS.md).
- **Квитанції та відкат:** `/receipts` (або `codewhale receipts --last` після виходу) записує змінені файли, команди, веб-/MCP-виклики, субагентів, підтвердження та збої. `/undo` перевіряє точки відновлення й відмовляється перезаписувати подальші зміни. Виберіть точку через `/undo select`. Команда `/restore` може перезаписати подальші зміни й потребує `/trust on` або Full Access. Див. [Квитанції](../RECEIPTS.md).
- **Субагенти, флоти та робочі процеси:** ведіть багатокрокові цілі через `/goal`, делегуйте роботу [субагентам](../SUBAGENTS.md), координуйте [флоти (Fleets)](../FLEET.md) із різними ролями й моделями або запускайте [робочі процеси](../WORKFLOW_AUTHORING.md) з репозиторію. Кожну довгострокову ціль, запропоновану агентом, потрібно підтвердити навіть у Full Access.
- **MCP, навички, хуки та плагіни:** підключайте [MCP-сервери](../MCP.md), [навички](../SKILLS.md), [плагіни](../PLUGINS.md) і [хуки](../HOOKS.md) життєвого циклу. За замовчуванням `tool_search` завантажує схеми інструментів MCP за потреби для прямого виклику. За допомогою `execute_tools` можна групувати виклики за тими самими правилами підтвердження. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS і попередня версія для Windows x64) залишається вимкненим, доки ви його не перевірите й не ввімкнете. Відкрийте `/plugin`, щоб установити останню стабільну версію, перевірити дозволи та ввімкнути або вимкнути плагін. [Налаштування й оновлення](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Пряма сумісність:** автоматично читає `AGENTS.md`. Підключіть `CLAUDE.md`, `.cursorrules` або `.github/copilot-instructions.md` через `project_instruction_imports` у [config.example.toml](../../config.example.toml). Імпортуйте налаштування Claude Code та MCP-сервери командою `/import-claude` або встановлюйте плагіни Claude Code (навички, команди, профілі агентів, MCP) і плагіни DeepSeek Harness (DSH) через `/plugin install` ([детальніше](../CLAUDE_PLUGIN_COMPAT.md)).

## Точки входу

| Команда | Призначення |
| --- | --- |
| `codewhale` | Інтерактивний термінальний застосунок |
| `codewhale exec "…"` | Автономний запуск одного завдання для скриптів і CI ([посібник](../INSTALL.md#headless-scripts-ci); `--auto` використовує Full Access без пісочниці) |
| `codewhale web` | Локальний вебклієнт на `127.0.0.1` ([посібник](../WEB.md)) |
| `codewhale review --pr N` | Дорадча перевірка PR на GitHub; [налаштування GitHub-бота](../GITHUB_ACTION.md#set-up-your-own-bot) працює на вашому ключі |
| `codewhale app-server --http` | Локальний HTTP [Runtime API](../RUNTIME_API.md) для потоків, подій, підтверджень і покрокових дифіів |
| `codewhale serve --acp` | Agent Client Protocol поверх stdio для редакторів на кшталт Zed |

Усі точки входу використовують один рушій на Rust ([архітектура](../ARCHITECTURE.md)). До того самого рушія підключається підтримуване спільнотою [розширення для VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) ([вихідний код](https://github.com/HengQuWorld/CodeWhale-VSCode)). Поточний статус випусків, десктопу й хмари див. у [примітках до останнього випуску](https://github.com/codewhale-hq/Codewhale/releases/latest) та [дорожній карті](../ROADMAP.md).

## Дозволи, пісочниця та приватність

`Shift+Tab` циклічно перемикає режими дозволів: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` лише доповнює введення). **Accept Edits** (за замовчуванням) застосовує правки всередині git-репозиторію та запитує дозвіл перед командами. **Ask** запитує перед редагуванням файлів і виконанням команд оболонки. **Plan** працює лише на читання. **Auto-Review** використовує правила та модель-рецензента, щоб схвалювати рутинні виклики й блокувати ризиковані. **Full Access** пропускає звичайні підтвердження викликів інструментів і вимикає пісочницю ОС. Правила репозиторію та керовані політики діють і надалі. Див. [Режими](../MODES.md).

У режимах Ask, Accept Edits та Auto-Review команди виконуються в пісочниці ОС, де вона доступна: Seatbelt на macOS і bubblewrap на Linux (у Windows пісочниці ОС поки немає). Команди в пісочниці та термінальні сеанси не можуть читати шляхи з обліковими даними, як-от `~/.ssh`, `~/.aws` чи файли `.env`. Виконайте `/preview-request`, щоб переглянути відредагований вихідний запит перед надсиланням.

Ключі провайдерів зберігаються локально. Ви можете вибрати, які ключі передати хмарним сеансам. Сам вхід до облікового запису ключів не передає. Локальні моделі не потребують ключів. Якщо тарифи відомі, `/cost` і нижній рядок показують вартість сеансу.

Агрегована телеметрія увімкнена за замовчуванням (версія, ОС, тривалість і результат сеансу, ідентифікатори вбудованих провайдерів, ідентифікатори моделей із вбудованого публічного каталогу (користувацькі, приватні та локальні моделі записуються як `other`), сумарні токени, лічильники викликів і помилок вбудованих інструментів, лічильники функцій і помилок; випадковий ідентифікатор встановлення, що оновлюється кожні 90 днів; ніколи код, промпти, діалоги, користувацькі/приватні назви моделей, назви файлів/репозиторіїв/гілок, облікові дані чи IP-адреси). Перегляньте чергу звітів через `codewhale config telemetry --show-pending`. Щоб вимкнути надсилання, виконайте наведену нижче команду.

```bash
codewhale config set telemetry false
```

Під час запуску Codewhale також перевіряє нові релізи на GitHub (`CODEWHALE_NO_UPDATE_CHECK=1`, щоб пропустити) та приблизно щогодини перевіряє нові моделі на `codewhale.net` або на `models.dev`, якщо перший не може відповісти (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` або `[catalog] auto_refresh = false`, щоб вимкнути; автоматично вимикається в CI та за `DO_NOT_TRACK`). Детальніше: [порядок авторизації](../AUTHORIZATION_ORDER.md), [пісочниця](../SANDBOX.md) та [телеметрія](../TELEMETRY.md).

## Документація

Ці посібники описують вихідний код 0.10.6. Порівняйте вивід `codewhale --version` з [останньою опублікованою версією](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Початок роботи | Довідник |
| --- | --- |
| [Посібник користувача](../GUIDE.md) | [Конфігурація](../CONFIGURATION.md) |
| [Встановлення](../INSTALL.md) | [Архітектура](../ARCHITECTURE.md) |
| [Провайдери та локальні моделі](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Режими та дозволи](../MODES.md) | [Створення плагінів](../PLUGIN_AUTHORING.md) |
| [Комбінації клавіш](../KEYBINDINGS.md) | [Квитанції](../RECEIPTS.md) |
| [Перевірка PR на GitHub](../GITHUB_ACTION.md) | [Уся документація](../README.md) |

## Участь і ліцензія

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Стіна учасників Codewhale"></a>

[Стіна учасників](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) враховує код, спільні коміти, перенесені PR і відзначені звіти. Звіти про помилки й пропозиції функцій надсилайте в [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), запитання — у [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), а правила участі і структуру проєкту див. у [CONTRIBUTING.md](../../CONTRIBUTING.md) ([структура проєкту](../../CONTRIBUTING.md#project-structure)). Приєднуйтеся в [Discord](https://discord.gg/37gfS3ksug) або додайте `hunterbown` у WeChat для групи Whale Brothers.

Codewhale починався як `deepseek-tui` і зберігає зворотну сумісність із його конфігурацією та сеансами. Проєкт підтримується незалежно й не пов’язаний із DeepSeek або будь-яким іншим провайдером моделей.

[MIT](../../LICENSE). Повідомлення про сторонній код: [вбудовані вихідні коди](../../THIRD_PARTY_NOTICES.md) та [адаптовані рішення](../THIRD_PARTY_NOTICES.md).
