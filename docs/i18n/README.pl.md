<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale to otwartoźródłowy agent programistyczny napisany w języku Rust, z którego możesz korzystać w aplikacji desktopowej lub w terminalu. Wybierz model zdalny lub lokalny, rozdziel pracę między agentów i sprawdź wyniki.**

Pobierz [aplikację desktopową](https://codewhale.net/install#desktop) dla macOS (Apple silicon lub Intel) albo Linuxa x64 lub zainstaluj aplikację terminalową na macOS albo Linuxie tym poleceniem (w Windows x64 użyj winget; zobacz [Instalacja](#instalacja)):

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

[Strona](https://codewhale.net) · [Dokumentacja](../README.md) · [Lista zmian](../../CHANGELOG.md) · [Współtworzenie](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 w terminalu po rzeczywistym zadaniu na StepFun (step-5): edytował ls.py, poczekał na zatwierdzenie przed uruchomieniem python3 -m unittest -v test_ls.py, uruchomił 2 przechodzące testy i zwrócił wynik.">

<sub>Rzeczywista sesja w opublikowanym Codewhale v0.10.5 (fbfb04730783) z modelem step-5 w StepFun w trybie Accept Edits.</sub>

</div>

## Nowości w terminalu w wersji 0.10.6

- **Wyszukiwanie modeli offline** — `codewhale models --search "hy4.1 flash"`
- **Przeglądanie rozmów i agentów** — `F6` · `/view`
- **Zapisywanie modelu agenta w jego roli** — `/fleet workers` → `S`
- **Koszty kompresji kontekstu i błędy narzędzi** — `codewhale stats`
- **Włącz lub wyłącz Computer Use** — `/plugin` → **Computer Use**
- **Zmień konto ChatGPT** — `/connect openai-codex`

[Aktualizacja i znane problemy](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Instalacja

### Aplikacja desktopowa

Codewhale Desktop jest dostępny jako podpisany i notaryzowany obraz dysku dla macOS (Apple silicon lub Intel) oraz jako pakiet apt lub AppImage dla Linuxa x64. Pobierz go z [codewhale.net/install](https://codewhale.net/install#desktop). Zawiera własny silnik, więc nie potrzebuje aplikacji terminalowej i nie dodaje polecenia `codewhale` do twojego terminala. Codewhale Desktop nie ma wersji do pobrania dla Windows. W systemie Windows zainstaluj aplikację terminalową.

### Aplikacja terminalowa

Powyższy skrypt instaluje zweryfikowane sumą kontrolną `codewhale` oraz krótki alias `codew` w `~/.local/bin` na macOS i Linuxie. Jeśli powłoka zgłasza `command not found`, dodaj `~/.local/bin` do `PATH` ([szczegóły](../INSTALL.md#put-it-on-your-path)). Po instalacji bezpośredniej sprawdź dostępne aktualizacje przez `codewhale update --check` i zainstaluj je przez `codewhale update`. Jeśli instalację przeprowadzono za pomocą menedżera pakietów, użyj go też do aktualizacji.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Gotowe binaria są dostępne dla Linuxa, macOS i Windows (x64 oraz arm64).
**Wersji 0.10.6 nie testowano na fizycznych urządzeniach z Windows na ARM ani z wczesnymi wersjami Windows 10 (1607).** W Windows ARM64 użyj npm z natywną wersją Node.js dla ARM64.
Scoop, Nix, Homebrew na Linuxie, Android/Termux (wersja poglądowa) oraz ręczne pobieranie opisano w [docs/INSTALL.md](../INSTALL.md); obrazy kontenerów w [docs/DOCKER.md](../DOCKER.md). Korzystaj z jednej metody instalacji na komputer, aby dwie binaria nie przesłaniały się w `PATH`.

## Szybki start

W aplikacji desktopowej wybierz folder, w którym chcesz pracować, wybierz Trust folder, gdy Codewhale zapyta, czy może pracować z plikami w tym folderze, połącz dostawcę modeli za pomocą jego klucza API lub wybierz Ollama działającą na twoim komputerze, a następnie wpisz zadanie w polu wiadomości ([każdy krok](../INSTALL.md#desktop-app-first-run)).

W terminalu:

1. Zrób commit lub stash bieżącej pracy, a następnie uruchom `codewhale` w katalogu głównym repozytorium git.
2. W terminalu 0.10.6 samodzielnie wybierz pierwszego dostawcę lub model lokalny przez `/connect`. Dostawcę zmienisz przez `/provider` lub `F3`, a model przez `/model`. Aby zalogować się na istniejące konto Codewhale, użyj `codewhale login` lub `/login`.
3. Podaj zadanie:

```text
Fix the failing tests and explain what changed.
```

Przed zatwierdzeniem przeczytaj opis działania. Naciśnij `d`, aby wyświetlić szczegóły, `y`, aby zezwolić raz, lub `n`, aby odmówić. W 0.10.6 klawisz `a` podświetla zgodę na czas tej rozmowy. Naciśnij `Enter`, aby potwierdzić, lub `Esc`, aby wrócić. Otwórz widok agentów przez `F6` lub `/view`, aby znaleźć rozmowy i agentów czekających na odpowiedź. Pozostałe polecenia i skróty znajdziesz w `/help`.

## Możliwości

- **Dostawcy i modele lokalne.** Anthropic, OpenAI, DeepSeek (domyślnie `deepseek-flash` / V4.1 Flash; [szczegóły](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, punkty końcowe zgodne z OpenAI oraz lokalne środowiska przez Ollama, vLLM lub SGLang. Skonfiguruj routing dla `/model auto` przez `/router`. Sprawdź opóźnienia i koszty przez `/turn inspect`. Zobacz [Dostawcy](../PROVIDERS.md).
- **Pokwitowania i cofanie:** `/receipts` (lub `codewhale receipts --last` po wyjściu) zapisuje zmienione pliki, polecenia, wywołania sieciowe/MCP, podagentów, zgody i błędy. `/undo` sprawdza punkty przywracania i odmawia nadpisania późniejszych zmian. Wybierz punkt przez `/undo select`. `/restore` może nadpisać późniejsze zmiany i wymaga `/trust on` lub Full Access. Zobacz [Pokwitowania](../RECEIPTS.md).
- **Podagenci, floty i przepływy pracy:** realizuj wieloturowe cele przez `/goal`, deleguj zadania [podagentom](../SUBAGENTS.md), koordynuj [floty (Fleets)](../FLEET.md) o określonych rolach i modelach lub uruchamiaj [przepływy pracy](../WORKFLOW_AUTHORING.md) zapisane w repozytorium. Każdy trwały cel zaproponowany przez agenta wymaga potwierdzenia, nawet w Full Access.
- **MCP, umiejętności, haki i wtyczki:** podłączaj [serwery MCP](../MCP.md), [umiejętności](../SKILLS.md), [wtyczki](../PLUGINS.md) i [haki](../HOOKS.md) cyklu życia. Domyślnie `tool_search` wczytuje na żądanie schematy narzędzi MCP, aby można je było wywoływać bezpośrednio. Możesz grupować wywołania za pomocą `execute_tools` przy zachowaniu tych samych zasad zatwierdzania. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS i wersja próbna dla Windows x64) pozostaje wyłączony do czasu sprawdzenia i włączenia przez użytkownika. Otwórz `/plugin`, aby zainstalować najnowszą stabilną wersję, sprawdzić uprawnienia i włączyć lub wyłączyć wtyczkę. [Konfiguracja i aktualizacje](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Bezpośrednia zgodność:** automatycznie czyta `AGENTS.md`. Włącz `CLAUDE.md`, `.cursorrules` lub `.github/copilot-instructions.md` przez `project_instruction_imports` w [config.example.toml](../../config.example.toml). Zaimportuj ustawienia Claude Code i serwery MCP poleceniem `/import-claude` albo instaluj wtyczki Claude Code (umiejętności, polecenia, profile agentów, MCP) oraz wtyczki DeepSeek Harness (DSH) przez `/plugin install` ([szczegóły](../CLAUDE_PLUGIN_COMPAT.md)).

## Punkty wejścia

| Polecenie | Przeznaczenie |
| --- | --- |
| `codewhale` | Interaktywna aplikacja terminalowa |
| `codewhale exec "…"` | Bezinterfejsowy uruchamiacz pojedynczych zadań dla skryptów i CI ([przewodnik](../INSTALL.md#headless-scripts-ci); `--auto` używa Full Access bez piaskownicy) |
| `codewhale web` | Lokalny klient webowy pod `127.0.0.1` ([przewodnik](../WEB.md)) |
| `codewhale review --pr N` | Doradczy przegląd PR na GitHubie; [konfiguracja bota GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) działa na twoim kluczu |
| `codewhale app-server --http` | Lokalne HTTP [Runtime API](../RUNTIME_API.md) dla wątków, zdarzeń, zatwierdzeń i diffów per tura |
| `codewhale serve --acp` | Agent Client Protocol przez stdio dla edytorów takich jak Zed |

Wszystkie punkty wejścia dzielą jeden silnik w języku Rust ([architektura](../ARCHITECTURE.md)). Utrzymywane przez społeczność [rozszerzenie dla VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) ([kod źródłowy](https://github.com/HengQuWorld/CodeWhale-VSCode)) łączy się z tym samym silnikiem. Aktualny status wydań, wersji desktopowej i chmury znajdziesz w [informacjach o najnowszym wydaniu](https://github.com/codewhale-hq/Codewhale/releases/latest) oraz w [planie rozwoju](../ROADMAP.md).

## Uprawnienia, piaskownica i prywatność

`Shift+Tab` przełącza tryby uprawnień: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` służy wyłącznie do autouzupełniania). **Accept Edits** (domyślny) stosuje edycje w repozytorium git i pyta przed poleceniami. **Ask** pyta przed edycją i wykonaniem poleceń powłoki. **Plan** działa tylko do odczytu. **Auto-Review** używa reguł i modelu recenzującego, aby zatwierdzać rutynowe wywołania i blokować ryzykowne. **Full Access** pomija zwykłe prośby o zatwierdzenie narzędzi i wyłącza piaskownicę systemową. Reguły repozytorium i zasady zarządzane nadal obowiązują. Zobacz [Tryby](../MODES.md).

W trybach Ask, Accept Edits i Auto-Review polecenia działają w piaskownicy systemu operacyjnego tam, gdzie jest dostępna: Seatbelt na macOS i bubblewrap na Linuxie (Windows nie ma jeszcze piaskownicy OS). Polecenia w piaskownicy i sesje terminala nie mogą odczytywać ścieżek z poświadczeniami, takich jak `~/.ssh`, `~/.aws` czy pliki `.env`. Uruchom `/preview-request`, aby obejrzeć zanonimizowane żądanie wychodzące przed wysłaniem.

Klucze dostawców są przechowywane lokalnie. Możesz wybrać, które udostępnić sesjom w chmurze. Samo logowanie ich nie udostępnia. Modele lokalne nie wymagają klucza. Gdy ceny są znane, `/cost` i stopka pokazują koszt sesji.

Zbiorcza telemetria jest domyślnie włączona (wersja, system operacyjny, czas trwania i wynik sesji, identyfikatory wbudowanych dostawców, identyfikatory modeli z wbudowanego katalogu publicznego (modele własne, prywatne i lokalne zapisywane są jako `other`), łączne tokeny, liczniki wywołań i błędów wbudowanych narzędzi oraz liczniki funkcji i błędów; losowy identyfikator instalacji zmieniany co 90 dni; nigdy kod, prompty, rozmowy, nazwy własnych/prywatnych modeli, nazwy plików/repozytoriów/gałęzi, poświadczenia ani adresy IP). Sprawdź kolejkę raportów przez `codewhale config telemetry --show-pending`. Aby wyłączyć wysyłanie, wykonaj poniższe polecenie.

```bash
codewhale config set telemetry false
```

Przy uruchomieniu Codewhale sprawdza też nowe wydania na GitHubie (`CODEWHALE_NO_UPDATE_CHECK=1`, aby pominąć) i mniej więcej co godzinę szuka nowych modeli w `codewhale.net` lub w `models.dev`, gdy ten pierwszy nie może odpowiedzieć (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` lub `[catalog] auto_refresh = false`, aby wyłączyć; automatycznie wyłączane w CI i przy `DO_NOT_TRACK`). Szczegóły: [kolejność autoryzacji](../AUTHORIZATION_ORDER.md), [piaskownica](../SANDBOX.md) i [telemetria](../TELEMETRY.md).

## Dokumentacja

Przewodniki opisują kod źródłowy wersji 0.10.6. Porównaj wynik `codewhale --version` z [najnowszą opublikowaną wersją](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Zacznij tutaj | Dokumentacja referencyjna |
| --- | --- |
| [Przewodnik użytkownika](../GUIDE.md) | [Konfiguracja](../CONFIGURATION.md) |
| [Instalacja](../INSTALL.md) | [Architektura](../ARCHITECTURE.md) |
| [Dostawcy i modele lokalne](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Tryby i uprawnienia](../MODES.md) | [Tworzenie wtyczek](../PLUGIN_AUTHORING.md) |
| [Skróty klawiszowe](../KEYBINDINGS.md) | [Pokwitowania](../RECEIPTS.md) |
| [Przegląd PR na GitHubie](../GITHUB_ACTION.md) | [Cała dokumentacja](../README.md) |

## Współtworzenie i licencja

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Ściana współtwórców Codewhale"></a>

[Ściana współtwórców](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) obejmuje kod, współtworzone commity, przeniesione PR-y i uznane zgłoszenia. Zgłoszenia błędów i propozycje funkcji kieruj do [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), pytania do [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), a zasady współtworzenia i układ projektu znajdziesz w [CONTRIBUTING.md](../../CONTRIBUTING.md) ([struktura projektu](../../CONTRIBUTING.md#project-structure)). Dołącz na [Discordzie](https://discord.gg/37gfS3ksug) lub dodaj `hunterbown` na WeChat, aby dołączyć do grupy Whale Brothers.

Codewhale zaczął jako `deepseek-tui` i zachowuje zgodność wsteczną z jego konfiguracją oraz sesjami. Projekt jest utrzymywany niezależnie i nie jest powiązany z DeepSeek ani żadnym innym dostawcą modeli.

[MIT](../../LICENSE). Informacje o komponentach zewnętrznych: [dołączone źródła](../../THIRD_PARTY_NOTICES.md) i [zaadaptowane projekty](../THIRD_PARTY_NOTICES.md).
