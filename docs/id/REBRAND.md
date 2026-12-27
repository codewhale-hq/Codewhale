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

Jika sesi hilang, jalankan `codewhale doctor`. Setelah mencadangkan data,
jalankan `codewhale sessions`. Direktori sesi lama dapat dipindahkan bila
direktori baru belum ada. Jika keduanya ada, entri yang belum ada disalin
dengan melewati `checkpoints`, berkas dan subdirektori yang sudah ada. `CODEWHALE_HOME` yang diatur secara eksplisit
menonaktifkan pencarian di direktori lama bawaan. Lihat
[aturan lokasi data](../LEGACY_PATHS.md).
