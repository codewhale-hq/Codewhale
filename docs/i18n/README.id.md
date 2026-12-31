<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale adalah agen pemrograman bersumber terbuka yang ditulis dengan Rust, yang dapat Anda gunakan di aplikasi desktop atau di terminal. Pilih model lokal atau yang dihosting, bagi tugas ke beberapa agen, lalu tinjau hasilnya.**

Unduh [aplikasi desktop](https://codewhale.net/install#desktop) untuk macOS (Apple silicon atau Intel) atau Linux x64, atau pasang aplikasi terminal di macOS atau Linux dengan perintah ini (di Windows x64, gunakan winget; lihat [Pemasangan](#pemasangan)):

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

[Situs web](https://codewhale.net) · [Dokumentasi](../README.md) · [Catatan perubahan](../../CHANGELOG.md) · [Berkontribusi](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<sub>Terjemahan ini adalah draf mesin yang belum ditinjau oleh penutur asli.</sub>

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 di terminal setelah tugas nyata dengan StepFun (step-5): menyunting ls.py, menunggu persetujuan sebelum menjalankan python3 -m unittest -v test_ls.py, lulus 2 tes, dan melaporkan hasilnya.">

<sub>Sesi nyata pada rilis Codewhale v0.10.5 (fbfb04730783) yang menjalankan step-5 di StepFun dalam mode Accept Edits.</sub>

</div>

## Fitur baru terminal 0.10.6

- **Cari model secara offline** — `codewhale models --search "hy4.1 flash"`
- **Lihat percakapan dan agen pekerja** — `F6` · `/view`
- **Simpan model pekerja ke perannya** — `/fleet workers` → `S`
- **Periksa biaya pemadatan konteks dan kegagalan alat** — `codewhale stats`
- **Aktifkan atau nonaktifkan Computer Use** — `/plugin` → **Computer Use**
- **Ganti akun ChatGPT** — `/connect openai-codex`

[Catatan peningkatan dan masalah yang diketahui](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Pemasangan

### Aplikasi desktop

Codewhale Desktop tersedia sebagai disk image yang ditandatangani dan dinotarisasi untuk macOS (Apple silicon atau Intel), serta sebagai paket apt atau AppImage untuk Linux x64. Unduh dari [codewhale.net/install](https://codewhale.net/install#desktop). Aplikasi ini menyertakan mesinnya sendiri, jadi tidak memerlukan aplikasi terminal, dan tidak menambahkan perintah `codewhale` ke terminal Anda. Codewhale Desktop tidak memiliki unduhan untuk Windows. Di Windows, pasang aplikasi terminal.

### Aplikasi terminal

Skrip pemasangan di atas menempatkan `codewhale` yang terverifikasi checksum beserta alias singkatnya `codew` di `~/.local/bin` pada macOS dan Linux. Jika shell menampilkan `command not found`, tambahkan `~/.local/bin` ke `PATH` ([detail](../INSTALL.md#put-it-on-your-path)). Untuk instalasi langsung, periksa pembaruan dengan `codewhale update --check` dan pasang dengan `codewhale update`. Jika menggunakan pengelola paket, gunakan pengelola yang sama untuk memperbarui.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Biner siap pakai tersedia untuk Linux, macOS, dan Windows (x64 dan arm64).
**0.10.6 belum diuji pada perangkat fisik dengan Windows ARM atau Windows 10 versi awal (1607).** Di Windows ARM64, gunakan npm dengan Node.js ARM64 asli.
Scoop, Nix, Homebrew di Linux, Android/Termux (pratinjau), dan unduhan manual ada di [docs/INSTALL.md](../INSTALL.md); citra kontainer ada di [docs/DOCKER.md](../DOCKER.md). Gunakan satu metode pemasangan per mesin agar dua biner tidak saling menutupi di `PATH`.

## Mulai cepat

Di aplikasi desktop, pilih folder tempat Anda ingin bekerja, pilih Trust folder saat Codewhale bertanya apakah ia boleh bekerja dengan berkas di folder tersebut, hubungkan penyedia model dengan kunci API-nya atau pilih Ollama saat sedang berjalan di komputer Anda, lalu ketik tugas di kotak pesan ([setiap langkah](../INSTALL.md#desktop-app-first-run)).

Di terminal:

1. Commit atau stash pekerjaan Anda, lalu jalankan `codewhale` dari root repositori git.
2. Di terminal 0.10.6, pilih sendiri penyedia pertama atau model lokal dengan `/connect`. Ganti penyedia lewat `/provider` atau `F3` dan model lewat `/model`. Untuk masuk ke akun Codewhale yang sudah ada, gunakan `codewhale login` atau `/login`.
3. Berikan tugas:

```text
Fix the failing tests and explain what changed.
```

Baca tindakan yang perlu disetujui. Tekan `d` untuk detail, `y` untuk mengizinkan sekali, atau `n` untuk menolak. Di 0.10.6, `a` menyorot izin untuk percakapan ini. Tekan `Enter` untuk mengonfirmasi atau `Esc` untuk kembali. Buka tampilan agen lewat `F6` atau `/view` untuk melihat percakapan dan pekerja yang menunggu Anda. Lihat `/help` untuk perintah dan pintasan lainnya.

## Kemampuan

- **Penyedia dan model lokal.** Anthropic, OpenAI, DeepSeek (bawaan `deepseek-flash` / V4.1 Flash; [detail](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, endpoint yang kompatibel dengan OpenAI, serta runtime lokal melalui Ollama, vLLM, atau SGLang. Atur perutean `/model auto` dengan `/router`. Periksa latensi dan biaya dengan `/turn inspect`. Lihat [Penyedia](../PROVIDERS.md).
- **Bukti kerja dan pemulihan:** `/receipts` (atau `codewhale receipts --last` setelah keluar) mencatat berkas yang diubah, perintah yang dijalankan, panggilan web/MCP, sub-agen, persetujuan, dan kegagalan. `/undo` memeriksa titik pemulihan dan menolak menimpa perubahan berikutnya. Pilih titik dengan `/undo select`. `/restore` bisa menimpa perubahan berikutnya dan memerlukan `/trust on` atau Full Access. Lihat [Bukti kerja](../RECEIPTS.md).
- **Sub-agen, Fleet, dan alur kerja:** Pertahankan tujuan lintas giliran dengan `/goal`, delegasikan pekerjaan ke [sub-agen](../SUBAGENTS.md), koordinasikan [Fleet](../FLEET.md) sesuai peran dan model, atau jalankan [alur kerja](../WORKFLOW_AUTHORING.md) yang tersimpan di repositori. Setiap tujuan jangka panjang yang diusulkan agen memerlukan konfirmasi Anda, bahkan dalam Full Access.
- **MCP, skill, hook, dan plugin:** Hubungkan [server MCP](../MCP.md), [skill](../SKILLS.md), [plugin](../PLUGINS.md), dan [hook](../HOOKS.md) siklus hidup. Secara bawaan, `tool_search` memuat skema alat MCP yang ditangguhkan agar alat bisa dipanggil langsung. Anda dapat mengelompokkan panggilan dengan `execute_tools` sesuai aturan persetujuan yang sama. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS dan pratinjau Windows x64) tetap nonaktif sampai Anda meninjau dan mengaktifkannya. Buka `/plugin` untuk memasang versi stabil terbaru, meninjau izin, serta mengaktifkan atau menonaktifkannya. [Penyiapan dan pembaruan](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Kompatibilitas langsung:** Membaca `AGENTS.md` secara otomatis. Aktifkan `CLAUDE.md`, `.cursorrules`, atau `.github/copilot-instructions.md` melalui `project_instruction_imports` di [config.example.toml](../../config.example.toml). Impor pengaturan dan server MCP Claude Code dengan `/import-claude`, atau pasang plugin Claude Code (skill, perintah, profil agen, MCP) dan plugin DeepSeek Harness (DSH) dengan `/plugin install` ([detail](../CLAUDE_PLUGIN_COMPAT.md)).

## Cara menjalankan

| Perintah | Tujuan |
| --- | --- |
| `codewhale` | Aplikasi terminal interaktif |
| `codewhale exec "…"` | Pelaksana satu tugas tanpa antarmuka untuk skrip dan CI ([panduan](../INSTALL.md#headless-scripts-ci); `--auto` memakai Full Access kecuali diberi sandbox) |
| `codewhale web` | Klien web lokal di `127.0.0.1` ([panduan](../WEB.md)) |
| `codewhale review --pr N` | Tinjauan PR GitHub bersifat saran; [pengaturan bot GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) berjalan dengan kunci Anda sendiri |
| `codewhale app-server --http` | [Runtime API](../RUNTIME_API.md) HTTP lokal untuk thread, event, persetujuan, dan diff per giliran |
| `codewhale serve --acp` | Agent Client Protocol melalui stdio untuk editor seperti Zed |

Semua titik masuk berbagi satu mesin Rust ([arsitektur](../ARCHITECTURE.md)). [Ekstensi VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) yang dikelola komunitas ([sumber](https://github.com/HengQuWorld/CodeWhale-VSCode)) terhubung ke mesin yang sama. Lihat [catatan rilis terbaru](https://github.com/codewhale-hq/Codewhale/releases/latest) dan [peta jalan](../ROADMAP.md) untuk status rilis dan desktop/cloud saat ini.

## Izin, sandbox, dan privasi

`Shift+Tab` mengganti mode izin: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` hanya untuk pelengkapan). **Accept Edits** (bawaan) menerapkan suntingan di dalam repositori git dan bertanya sebelum menjalankan perintah. **Ask** bertanya sebelum menyunting berkas atau menjalankan perintah shell. **Plan** hanya-baca. **Auto-Review** memakai aturan dan model peninjau untuk menyetujui panggilan rutin serta memblokir tindakan berisiko tinggi. **Full Access** melewati persetujuan alat rutin dan menonaktifkan sandbox OS. Aturan repositori dan kebijakan terkelola tetap berlaku. Lihat [Mode](../MODES.md).

Pada Ask, Accept Edits, dan Auto-Review, perintah berjalan di dalam sandbox OS jika tersedia: Seatbelt di macOS dan bubblewrap di Linux (Windows belum memiliki sandbox OS). Perintah dan sesi terminal di dalam sandbox tidak dapat membaca jalur kredensial seperti `~/.ssh`, `~/.aws`, atau berkas `.env`. Jalankan `/preview-request` untuk memeriksa permintaan keluar yang telah disamarkan sebelum mengirimkannya.

Kunci penyedia disimpan secara lokal. Anda dapat memilih kunci untuk dibagikan ke sesi cloud. Masuk saja tidak membagikannya. Model lokal tidak memerlukan kunci. Jika tarif diketahui, `/cost` dan bilah bawah menampilkan biaya sesi.

Telemetri agregat aktif secara bawaan (versi, OS, durasi/hasil sesi, ID penyedia bawaan, ID model katalog publik bawaan (model kustom, privat, atau lokal dicatat sebagai `other`), total token, hitungan panggilan/galat alat bawaan, dan penghitung fitur/galat; ID pemasangan acak yang berganti setiap 90 hari; tidak pernah kode, prompt, percakapan, nama model kustom/privat, nama berkas/repo/cabang, kredensial, atau alamat IP). Lihat laporan yang menunggu pengiriman dengan `codewhale config telemetry --show-pending`. Untuk menonaktifkan pelaporan, jalankan perintah berikut.

```bash
codewhale config set telemetry false
```

Saat mulai, Codewhale juga memeriksa rilis baru di GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` untuk melewati) dan kira-kira setiap jam memeriksa model baru di `codewhale.net`, atau di `models.dev` bila yang pertama tidak dapat menjawab (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` atau `[catalog] auto_refresh = false` untuk melewati; dinonaktifkan otomatis di CI dan saat `DO_NOT_TRACK` aktif). Detail: [urutan otorisasi](../AUTHORIZATION_ORDER.md), [sandbox](../SANDBOX.md), dan [telemetri](../TELEMETRY.md).

## Dokumentasi

Panduan ini mengacu pada kode sumber 0.10.6. Bandingkan hasil `codewhale --version` dengan [rilis terbaru yang diterbitkan](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Mulai di sini | Referensi |
| --- | --- |
| [Panduan pengguna](../GUIDE.md) | [Konfigurasi](../CONFIGURATION.md) |
| [Pemasangan](../INSTALL.md) | [Arsitektur](../ARCHITECTURE.md) |
| [Penyedia dan model lokal](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Mode dan izin](../MODES.md) | [Penulisan plugin](../PLUGIN_AUTHORING.md) |
| [Pintasan keyboard](../KEYBINDINGS.md) | [Bukti kerja](../RECEIPTS.md) |
| [Tinjauan PR GitHub](../GITHUB_ACTION.md) | [Semua dokumentasi](../README.md) |

## Berkontribusi dan lisensi

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Dinding kontributor Codewhale"></a>

[Dinding kontributor](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) mencatat kode, commit rekan penulis, PR lanjutan, dan laporan yang diberi kredit. Laporan bug dan usulan fitur dikirim ke [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), pertanyaan ke [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), serta panduan kontribusi dan struktur ada di [CONTRIBUTING.md](../../CONTRIBUTING.md) ([struktur proyek](../../CONTRIBUTING.md#project-structure)). Bergabunglah di [Discord](https://discord.gg/37gfS3ksug) atau tambahkan `hunterbown` di WeChat untuk grup Whale Brothers.

Codewhale berawal dari `deepseek-tui` dan tetap kompatibel ke belakang dengan konfigurasi serta sesinya. Proyek ini dikelola secara independen dan tidak berafiliasi dengan DeepSeek atau penyedia model lainnya.

[MIT](../../LICENSE). Pemberitahuan pihak ketiga: [sumber bawaan](../../THIRD_PARTY_NOTICES.md) dan [desain adaptasi](../THIRD_PARTY_NOTICES.md).
