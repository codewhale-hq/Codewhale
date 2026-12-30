import type { ComputerUseDict } from "../types";

/**
 * Indonesian dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them; formal "Anda" address matches the rest of the site.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Pratinjau · Codewhale",
  metaDescription: "Biarkan agen Anda bekerja di aplikasi macOS dan Windows. Di Mac, Anda tetap dapat memakai komputer selama agen bekerja. Unduh aplikasi pembantu Computer Use.",
  title: "Computer Use",
  lead: "Biarkan agen Anda bekerja di aplikasi macOS dan Windows. Di Mac, Anda tetap dapat memakai komputer selama agen bekerja.",
  publisher: "Oleh Codewhale",
  download: "Unduh untuk Mac",
  downloadZip: "Arsip ZIP (digunakan oleh pembaru dalam aplikasi)",
  downloadWindows: "Unduh untuk Windows (pratinjau x64)",
  windowsReceipt: "Checksum SHA-256 Windows",
  requirements: "macOS 13.5+ (Apple silicon & Intel) · Pratinjau Windows 11 x64",
  included: "Cukup satu unduhan aplikasi. Tidak perlu memasang Node atau kompiler secara terpisah.",
  pendingTitle: "Unduhan Mac sedang disiapkan",
  pendingBody: "Pemasang publik akan muncul di sini setelah notarisasi Apple dan pemeriksaan rilis selesai.",
  unavailableTitle: "Ketersediaan unduhan tidak dapat diperiksa",
  unavailableBody: "Muat ulang halaman ini untuk mencoba lagi, atau lihat rilis yang sudah diterbitkan di bawah.",
  releases: "Rilis yang diterbitkan",
  receipt: "Detail verifikasi unduhan",
  whatsNewTitle: "Yang baru di {version}",
  whatsNewScope: "Sorotan untuk macOS beta, pratinjau Windows x64 tanpa tanda tangan digital, dan versi eksperimental Linux.",
  whatsNewItems: [
    { title: "Periksa tujuan sebelum mengetik", body: "Anda dapat mewajibkan agen mengetik di kolom atau sel tertentu. Jika tujuan tidak dapat dipastikan, agen berhenti sebelum mengetik." },
    { title: "Periksa aplikasi saat dibuka", body: "Minta tangkapan layar dan struktur aksesibilitas sekaligus saat aplikasi dibuka." },
    { title: "Periksa izin Mac", body: "Pemeriksaan izin perekaman layar kini tidak lagi mengambil tangkapan layar. Jika macOS terlambat merespons, status izin tetap tidak diketahui." },
    { title: "Bekerja di latar belakang di Windows", body: "Computer Use mencoba kontrol aksesibilitas terlebih dahulu. Beberapa tindakan masih menggunakan mouse atau papan ketik Anda." },
    { title: "Baca lembar kerja di Linux", body: "Agen dapat membaca nilai sel yang terlihat, pilihan saat ini, dan format teks." },
  ],
  whatsNewLimits: "Semua tindakan dalam satu kelompok berbagi satu batas waktu. Jika waktu habis, periksa langkah yang sudah dijalankan sebelum mencoba lagi.",
  setup: "Siapkan Computer Use",
  steps: [
    { title: "Instal aplikasi", body: "Buka disk image, lalu seret Codewhale Computer Use ke folder “Aplikasi”. Buka aplikasinya dari “Aplikasi”, kemudian pilih Computer Use dari ikon paus di bar menu Anda. Di Windows, ekstrak berkas ZIP lalu buka Codewhale Computer Use.exe." },
    { title: "Tinjau izin", body: "Gunakan tombol penyiapan untuk membuka “Aksesibilitas” dan “Perekaman Layar” di Pengaturan Sistem. Anda yang menentukan izin mana yang diberikan. Windows tidak memerlukan izin tambahan." },
    { title: "Hubungkan agen Anda", body: "Di terminal Codewhale, buka /plugin dan aktifkan Computer Use (Node.js 20 atau lebih baru). Saat pertama kali memasang, tinjau akses setelah Codewhale memverifikasi unduhan. Jika sakelar tidak tersedia, gunakan koneksi MCP langsung di bawah." },
  ],
  controlsTitle: "Kendali tetap di tangan Anda",
  controlsBody: "Setelah izin macOS diberikan, mode standar bekerja tanpa meminta izin untuk setiap aplikasi. Aplikasi yang Anda blokir tetap tidak dapat diakses; Pause menjeda penggunaan komputer dan Stop computer use mengakhiri sesi saat ini. Persetujuan ketat bersifat opsional. Minta pratinjau langsung saat Anda ingin melihat prosesnya.",
  updateTitle: "Perbarui saat Anda mau",
  updateBody: "Pilih Check for updates di aplikasi. Sebelum memasang pembaruan, aplikasi memeriksa berkas unduhan, tanda tangan Codewhale, dan notarisasi Apple, serta menyimpan versi sebelumnya untuk pemulihan. Di Windows, unduh ZIP terbaru lalu periksa checksum SHA-256-nya.",
  help: "Penyiapan dan pemecahan masalah",
  notes: "Catatan rilis",
  demo: "Lihat pemeriksaan latar belakang",
  source: "Lihat di GitHub",
  platforms: "Aplikasi macOS sudah dinotarisasi. Pratinjau Windows 11 x64 belum ditandatangani. Linux masih eksperimental, dari kode sumber atau Docker. Di Windows dan Linux, sebagian tindakan memakai mouse dan keyboard Anda yang sebenarnya.",
  connectTitle: "Koneksi MCP langsung",
  connectVersion: "Codewhale 0.10.2 menyertakan plugin Computer Use versi lama. Memasang entri katalog tidak memperbaruinya. Hubungkan langsung aplikasi pembantu Mac yang terpasang melalui MCP.",
  connectLimit: "Koneksi MCP langsung menambahkan alat tanpa keterampilan plugin. Agar alat tidak muncul dua kali, jalankan /plugin disable computer-use terlebih dahulu jika plugin aktif.",
  connectRuntime: "Aplikasi sudah menyertakan Node; tidak perlu pemasangan terpisah. Jika terpasang di lokasi lain, isi APP dengan jalur bundel aplikasi yang sebenarnya.",
  connectReload: "Dalam sesi terminal yang sedang berjalan, jalankan /mcp reload, lalu minta:",
  connectPrompt: "Periksa izin Computer Use dengan request_access. Jangan kirim input.",
  connectExpected: "Periksa via: app, versi aplikasi pembantu, dan izin yang belum diberikan dalam respons. Jika aplikasi pembantu tidak ditemukan, berhenti dan ikuti petunjuk pengaturan. Ini hanya memeriksa koneksi dan izin.",
  connectGuide: "Panduan pengaturan MCP",
  contributeTitle: "Bantu tingkatkan Computer Use",
  contributeBody: "Perbaiki dokumentasi atau uji alur kerja aplikasi dan bagikan hasil yang dapat direproduksi.",
  contributeGuide: "Panduan kontribusi",
  contributeIssue: "Laporkan masalah",
};
