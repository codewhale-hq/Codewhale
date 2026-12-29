import type { ComputerUseDict } from "../types";

/**
 * Turkish dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · Önizleme · Codewhale",
  metaDescription: "Ajanınız macOS ve Windows uygulamalarında çalışsın. Mac'te o çalışırken bilgisayarınızı kullanmaya devam edebilirsiniz. Computer Use yardımcısını indirin.",
  title: "Computer Use",
  lead: "Ajanınız macOS ve Windows uygulamalarında çalışsın. Mac'te o çalışırken bilgisayarınızı kullanmaya devam edebilirsiniz.",
  publisher: "Codewhale tarafından",
  download: "Mac için indir",
  downloadZip: "ZIP arşivi (uygulama içi güncelleyici kullanır)",
  downloadWindows: "Windows için indir (x64 önizleme)",
  windowsReceipt: "Windows SHA-256 sağlama toplamları",
  requirements: "macOS 13.5+ (Apple silicon ve Intel) · Windows 11 x64 önizleme",
  included: "Tek bir uygulama indirmesi. Ayrıca Node kurulumu veya derleyici gerekmez.",
  pendingTitle: "Mac indirmesi hazırlanıyor",
  pendingBody: "Apple notarizasyonu ve sürüm kontrolleri tamamlandığında herkese açık yükleyici burada görünecek.",
  unavailableTitle: "İndirme durumu kontrol edilemedi",
  unavailableBody: "Yeniden denemek için sayfayı yenile ya da aşağıdaki yayımlanmış sürümlere bak.",
  releases: "Yayımlanmış sürümler",
  receipt: "İndirme doğrulama bilgileri",
  whatsNewTitle: "{version} sürümündeki yenilikler",
  whatsNewScope: "macOS beta, imzasız Windows x64 önizlemesi ve deneysel Linux sürümlerindeki yenilikler.",
  whatsNewItems: [
    { title: "Yazmadan önce hedefi doğrulayın", body: "Metnin belirli bir alana veya tablo hücresine girilmesini şart koşabilirsiniz. Ajan hedefi doğrulayamazsa yazmadan durur." },
    { title: "Açılan uygulamayı inceleyin", body: "Uygulama açılırken ekran görüntüsüyle erişilebilirlik ağacını birlikte isteyebilirsiniz." },
    { title: "Mac izinlerini kontrol edin", body: "Ekran kaydı izni kontrol edilirken artık ekran görüntüsü alınmaz. macOS zamanında yanıt vermezse izin durumu bilinmiyor olarak gösterilir." },
    { title: "Windows’ta arka planda çalışın", body: "Computer Use önce erişilebilirlik denetimlerini dener. Bazı işlemler hâlâ farenizi veya klavyenizi kullanır." },
    { title: "Linux’ta elektronik tabloları okuyun", body: "Ajan görünür hücrelerin değerlerini, seçili alanı ve metin biçimlendirmesini okuyabilir." },
  ],
  whatsNewLimits: "Bir gruptaki tüm işlemler için tek bir süre sınırı vardır. Süre dolarsa yeniden denemeden önce hangi adımların tamamlandığını kontrol edin.",
  setup: "Computer Use'u kur",
  steps: [
    { title: "Uygulamayı kur", body: "Disk görüntüsünü aç ve Codewhale Computer Use'u Uygulamalar klasörüne sürükle. Uygulamalar'dan aç, ardından menü çubuğundaki balina simgesinden Computer Use'u seç. Windows'ta ZIP dosyasını ayıkla ve Codewhale Computer Use.exe dosyasını aç." },
    { title: "İzinleri gözden geçir", body: "Kurulum düğmeleriyle Sistem Ayarları'nda Erişilebilirlik ve Ekran Kaydı bölümlerini aç. Hangi izinleri vereceğine sen karar verirsin. Windows ek izin gerektirmez." },
    { title: "Ajanınızı bağlayın", body: "Codewhale terminalinde /plugin menüsünü açıp Computer Use’u etkinleştirin (Node.js 20 veya üstü gerekir). İlk kurulumda Codewhale indirmeyi doğruladıktan sonra erişim izinlerini inceleyin. Anahtar yoksa aşağıdaki doğrudan MCP bağlantısını kullanın." },
  ],
  controlsTitle: "Kontrol sende kalsın",
  controlsBody: "macOS izinleri verildikten sonra standart mod, her uygulama için izin istemeden çalışır. Engellediğiniz uygulamalar erişime kapalı kalır; Pause bilgisayar kullanımını duraklatır, Stop computer use mevcut oturumları sonlandırır. Sıkı onay modu isteğe bağlıdır. Çalışmayı izlemek istediğinizde canlı önizleme isteyin.",
  updateTitle: "Güncellemeler sen istediğinde",
  updateBody: "Uygulamadan Check for updates'i (Güncellemeleri denetle) seç. Bir güncellemeyi kurmadan önce indirmeyi, Codewhale imzasını ve Apple notarizasyonunu doğrular; kurtarma için önceki uygulamayı saklar. Windows'ta en yeni ZIP dosyasını indir ve SHA-256 sağlama toplamını kontrol et.",
  help: "Kurulum ve sorun giderme",
  notes: "Sürüm notları",
  demo: "Arka plan kontrolünü izle",
  source: "GitHub’da görüntüle",
  platforms: "macOS uygulaması Apple tarafından notarize edilmiştir. Windows 11 x64 önizlemesi imzasızdır. Linux deneyseldir; kaynak koddan veya Docker ile kullanılır. Windows ve Linux'ta bazı işlemler gerçek farenizi ve klavyenizi kullanır.",
  connectTitle: "Doğrudan MCP bağlantısı",
  connectVersion: "Codewhale 0.10.2 eski bir Computer Use eklentisi içerir. Katalog girdisini yüklemek bunu güncellemez. Yüklü Mac yardımcısına MCP üzerinden doğrudan bağlanın.",
  connectLimit: "Doğrudan MCP bağlantısı araçları eklenti becerileri olmadan ekler. Araçların iki kez görünmemesi için eklenti açıksa önce /plugin disable computer-use komutunu çalıştırın.",
  connectRuntime: "Uygulama Node içerir; ayrıca yüklemeniz gerekmez. Başka bir konuma yüklendiyse APP değerini gerçek uygulama paketi yoluna ayarlayın.",
  connectReload: "Açık bir terminal oturumunda /mcp reload çalıştırın ve şunu isteyin:",
  connectPrompt: "Computer Use izinlerini request_access ile kontrol et. Hiçbir giriş gönderme.",
  connectExpected: "Yanıtta via: app, yardımcı sürümü ve eksik izinleri kontrol edin. Yardımcı bulunamazsa durun ve kurulum ipucunu izleyin. Bu yalnızca bağlantıyı ve izinleri kontrol eder.",
  connectGuide: "MCP kurulum rehberi",
  contributeTitle: "Computer Use’u geliştirmeye katılın",
  contributeBody: "Belgeleri iyileştirin veya bir uygulama iş akışını test edip tekrarlanabilir sonuçları paylaşın.",
  contributeGuide: "Katkı rehberi",
  contributeIssue: "Sorun bildirin",
};
