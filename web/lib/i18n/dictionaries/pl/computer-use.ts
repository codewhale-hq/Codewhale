import type { ComputerUseDict } from "../types";

/**
 * Polish dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Wersja poglądowa · Codewhale",
  metaDescription: "Pozwól agentowi pracować w aplikacjach na macOS i Windows. Na Macu możesz w tym czasie dalej korzystać z komputera. Pobierz pomocnika Computer Use.",
  title: "Computer Use",
  lead: "Pozwól agentowi pracować w aplikacjach na macOS i Windows. Na Macu możesz w tym czasie dalej korzystać z komputera.",
  publisher: "Od Codewhale",
  download: "Pobierz na Maca",
  downloadZip: "Archiwum ZIP (używane przez aktualizator w aplikacji)",
  downloadWindows: "Pobierz dla Windows (wersja poglądowa x64)",
  windowsReceipt: "Sumy kontrolne SHA-256 dla Windows",
  requirements: "macOS 13.5+ (Apple silicon i Intel) · Wersja poglądowa Windows 11 x64",
  included: "Jedna aplikacja do pobrania. Nie trzeba osobno instalować Node ani kompilatora.",
  pendingTitle: "Wersja na Maca w przygotowaniu",
  pendingBody: "Publiczny instalator pojawi się tutaj po zakończeniu notaryzacji Apple i kontroli wydania.",
  unavailableTitle: "Nie udało się sprawdzić dostępności pobierania",
  unavailableBody: "Odśwież stronę, aby spróbować ponownie, albo sprawdź opublikowane wydania poniżej.",
  releases: "Opublikowane wydania",
  receipt: "Dane do weryfikacji pobranego pliku",
  whatsNewTitle: "Co nowego w wersji {version}",
  whatsNewScope: "Nowości w wersji beta na macOS, niepodpisanej wersji poglądowej na Windows x64 i eksperymentalnych wersjach na Linuksa.",
  whatsNewItems: [
    { title: "Sprawdź miejsce wpisywania", body: "Możesz wymagać, by agent pisał w konkretnym polu lub komórce arkusza. Jeśli nie może potwierdzić miejsca, zatrzyma się przed wpisaniem tekstu." },
    { title: "Sprawdź aplikację przy uruchomieniu", body: "Przy otwieraniu aplikacji możesz poprosić jednocześnie o zrzut ekranu i drzewo dostępności." },
    { title: "Sprawdź uprawnienia na Macu", body: "Sprawdzenie dostępu do nagrywania ekranu nie powoduje już wykonania zrzutu. Jeśli macOS nie odpowie na czas, stan pozostanie nieznany." },
    { title: "Pracuj w tle w systemie Windows", body: "Computer Use najpierw korzysta z funkcji ułatwień dostępu. Niektóre działania nadal wymagają użycia myszy lub klawiatury." },
    { title: "Czytaj arkusze w Linuksie", body: "Agent może odczytać wartości widocznych komórek, bieżące zaznaczenie i formatowanie tekstu." },
  ],
  whatsNewLimits: "Cała grupa działań ma jeden limit czasu. Jeśli czas minie, przed ponowieniem sprawdź, które kroki zostały wykonane.",
  setup: "Skonfiguruj Computer Use",
  steps: [
    { title: "Zainstaluj aplikację", body: "Otwórz obraz dysku i przeciągnij Codewhale Computer Use do folderu „Programy”. Uruchom aplikację z folderu „Programy”, a następnie wybierz Computer Use z menu pod ikoną wieloryba w pasku menu. W systemie Windows rozpakuj plik ZIP i uruchom Codewhale Computer Use.exe." },
    { title: "Sprawdź uprawnienia", body: "Przyciski konfiguracji otwierają sekcje „Dostępność” i „Nagrywanie ekranu” w Ustawieniach systemowych. To Ty decydujesz, które uprawnienia przyznać. Windows nie wymaga dodatkowych uprawnień." },
    { title: "Połącz swojego agenta", body: "W terminalu Codewhale otwórz /plugin i włącz Computer Use (Node.js 20 lub nowszy). Przy pierwszej instalacji sprawdź uprawnienia po zweryfikowaniu pobranego pliku przez Codewhale. Jeśli nie widzisz przełącznika, użyj bezpośredniego połączenia MCP opisanego niżej." },
  ],
  controlsTitle: "Zachowaj kontrolę",
  controlsBody: "Po przyznaniu uprawnień macOS tryb standardowy działa bez pytania o zgodę dla każdej aplikacji. Zablokowane przez Ciebie aplikacje pozostają niedostępne; Pause wstrzymuje korzystanie z komputera, a Stop computer use kończy bieżące sesje. Ścisłe zatwierdzanie jest opcjonalne. Poproś o podgląd na żywo, gdy chcesz śledzić pracę.",
  updateTitle: "Aktualizacje wtedy, gdy chcesz",
  updateBody: "Wybierz w aplikacji Check for updates (sprawdź aktualizacje). Przed instalacją aktualizacji pomocnik sprawdza pobrany plik, podpis Codewhale i notaryzację Apple, a poprzednią wersję zachowuje na wypadek konieczności przywrócenia. W systemie Windows pobierz najnowszy plik ZIP i sprawdź jego sumę kontrolną SHA-256.",
  help: "Konfiguracja i rozwiązywanie problemów",
  notes: "Informacje o wydaniu",
  demo: "Zobacz test w tle",
  source: "Zobacz na GitHubie",
  platforms: "Aplikacja na macOS jest notaryzowana. Wersja poglądowa dla Windows 11 x64 nie jest podpisana. Linux jest eksperymentalny, ze źródeł lub przez Docker. W systemach Windows i Linux niektóre działania używają Twojej prawdziwej myszy i klawiatury.",
  connectTitle: "Bezpośrednie połączenie MCP",
  connectVersion: "Codewhale 0.10.2 zawiera starszą wtyczkę Computer Use. Instalacja pozycji z katalogu jej nie aktualizuje. Połącz zainstalowaną aplikację pomocniczą Mac bezpośrednio przez MCP.",
  connectLimit: "Bezpośrednie połączenie MCP dodaje narzędzia bez umiejętności wtyczki. Aby uniknąć duplikatów, jeśli wtyczka jest włączona, najpierw uruchom /plugin disable computer-use.",
  connectRuntime: "Aplikacja zawiera Node; osobna instalacja nie jest potrzebna. Jeśli jest zainstalowana gdzie indziej, ustaw APP na rzeczywistą ścieżkę pakietu aplikacji.",
  connectReload: "W działającej sesji terminala uruchom /mcp reload i poproś:",
  connectPrompt: "Sprawdź uprawnienia Computer Use za pomocą request_access. Nie wysyłaj żadnych danych wejściowych.",
  connectExpected: "Sprawdź w odpowiedzi via: app, wersję aplikacji pomocniczej i brakujące uprawnienia. Jeśli aplikacji pomocniczej nie ma, zatrzymaj się i postępuj zgodnie ze wskazówką konfiguracji. To sprawdza tylko połączenie i uprawnienia.",
  connectGuide: "Instrukcja konfiguracji MCP",
  contributeTitle: "Pomóż ulepszyć Computer Use",
  contributeBody: "Popraw dokumentację lub przetestuj przebieg pracy w aplikacji i podziel się powtarzalnymi wynikami.",
  contributeGuide: "Przewodnik dla współtwórców",
  contributeIssue: "Zgłoś problem",
};
