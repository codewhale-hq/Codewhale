# Beralih dari DeepSeek TUI ke Codewhale

[English](../REBRAND.md)

Gunakan perintah `codewhale`. DeepSeek tetap tersedia sebagai penyedia
model. Pertahankan `DEEPSEEK_API_KEY` dan konfigurasi penyedia Anda.

1. Tutup sesi lain. Cadangkan `~/.deepseek/` dan `~/.codewhale/` bila ada.
   Periksa apakah `CODEWHALE_HOME` sudah diatur.
2. Ikuti [panduan instalasi](INSTALL.md). Nama paketnya `codewhale` di npm
   dan `codewhale-cli` di Cargo.
3. Jalankan `codewhale --version` dan `codewhale doctor --installs` untuk
   memeriksa lokasi setiap salinan sebelum menghapus instalasi lama.
4. Ganti `deepseek` atau `deepseek-tui` di skrip dengan `codewhale`.
   Beberapa paket juga menyediakan
   `codew`. Berkas `codewhale-tui-*` hanya untuk pembaruan klien lama.

Sejak 0.10.6, saat pertama kali dijalankan secara normal, Codewhale
memindahkan data lama dari `~/.deepseek/` ke `~/.codewhale/` dan melaporkan
apa yang dipindahkan. Bila `CODEWHALE_HOME` diatur secara eksplisit,
Codewhale hanya menggunakan lokasi itu.

Jika sesi hilang, jalankan `codewhale doctor`. Setelah mencadangkan data,
jalankan `codewhale sessions`. Jika kedua direktori sesi ada, migrasi
menyalin entri yang belum ada tanpa menimpa sesi yang sudah ada atau
menggabungkan isi `checkpoints`. Lihat [aturan lokasi data](../LEGACY_PATHS.md).
