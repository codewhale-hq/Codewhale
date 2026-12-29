import type { ComputerUseDict } from "../types";

/**
 * Arabic (Modern Standard) dictionary for `app/[locale]/computer-use/page.tsx`
 * and the Computer Use section of the install page. Product names, the menu
 * items Pause, Stop and Check for updates, and the macOS setting names stay
 * as the app shows them; the macOS names use the Arabic system UI labels.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · معاينة · Codewhale",
  metaDescription: "دع وكيلك يعمل في تطبيقات macOS وWindows. على Mac، يمكنك مواصلة استخدام الكمبيوتر أثناء عمل الوكيل. نزّل مساعد Computer Use.",
  title: "Computer Use",
  lead: "دع وكيلك يعمل في تطبيقات macOS وWindows. على Mac، يمكنك مواصلة استخدام الكمبيوتر أثناء عمل الوكيل.",
  publisher: "من Codewhale",
  download: "نزّل لنظام Mac",
  downloadZip: "أرشيف ZIP (يستخدمه محدّث التطبيق الداخلي)",
  downloadWindows: "تنزيل لنظام Windows (معاينة x64)",
  windowsReceipt: "مجاميع التحقق SHA-256 لنظام Windows",
  requirements: "macOS 13.5 أو أحدث (Apple silicon وIntel) · معاينة Windows 11 x64",
  included: "تنزيل تطبيق واحد فقط. لا حاجة إلى تثبيت Node أو مترجم بشكل منفصل.",
  pendingTitle: "تنزيل Mac قيد التحضير",
  pendingBody: "سيظهر المثبّت العام هنا بعد اكتمال توثيق Apple وفحوصات الإصدار.",
  unavailableTitle: "تعذّر التحقق من توفر التنزيل",
  unavailableBody: "حدّث هذه الصفحة للمحاولة مجددًا، أو راجع الإصدارات المنشورة أدناه.",
  releases: "الإصدارات المنشورة",
  receipt: "تفاصيل التحقق من التنزيل",
  whatsNewTitle: "الجديد في {version}",
  whatsNewScope: "هذه التغييرات خاصة بتطبيق Mac.",
  whatsNewItems: [
    { title: "قراءة صفحات الويب وتطبيقات Electron", body: "يرى وكيلك الصفحة في Chrome وVS Code من النظرة الأولى." },
    { title: "السحب في تطبيقات أكثر", body: "يستطيع وكيلك الآن مثلًا سحب قطعة في تطبيق الشطرنج." },
    { title: "الوصول إلى أسفل القوائم الطويلة", body: "يفتح وكيلك بالاسم الصفوف الواقعة أسفل الجزء الظاهر من القائمة، بما في ذلك في إعدادات النظام." },
    { title: "رؤية النوافذ المصغّرة", body: "يستطيع وكيلك الاطلاع على نافذة مصغّرة مع إبقائها مصغّرة." },
    { title: "السؤال قبل مزيد من عمليات الشراء", body: "يسألك وكيلك أيضًا قبل الضغط على زر شراء لا يُعرف اسمه إلا من النص الموجود داخله." },
  ],
  whatsNewLimits: "ما زال السحب لا يعمل في LibreOffice، ويتطلب في Chrome وVS Code والتطبيقات المشابهة منفذ تصحيح أخطاء مفتوحًا مسبقًا. ولا يتم التعرّف على أزرار الشراء إلا إذا كانت تسميتها بالإنجليزية.",
  setup: "إعداد Computer Use",
  steps: [
    { title: "ثبّت التطبيق", body: "افتح صورة القرص واسحب Codewhale Computer Use إلى مجلد «التطبيقات». افتحه من «التطبيقات»، ثم اختر Computer Use من أيقونة الحوت في شريط القوائم. على Windows، فكّ ضغط ملف ZIP وافتح Codewhale Computer Use.exe." },
    { title: "راجع الأذونات", body: "استخدم أزرار الإعداد لفتح «تسهيلات الاستخدام» و«تسجيل الشاشة» في إعدادات النظام. أنت من يقرر الأذونات التي تمنحها. لا يحتاج Windows إلى أذونات إضافية." },
    { title: "اربط وكيلك", body: "في طرفية Codewhale، افتح /plugin وشغّل Computer Use (يتطلب Node.js 20 أو أحدث). عند التثبيت لأول مرة، راجع صلاحيات الوصول بعد أن يتحقق Codewhale من التنزيل. إن لم يظهر المفتاح، استخدم اتصال MCP المباشر أدناه." },
  ],
  controlsTitle: "التحكم بيدك",
  controlsBody: "بعد منح أذونات macOS، يعمل الوضع القياسي دون طلب إذن لكل تطبيق. تظل التطبيقات التي تحظرها خارج نطاق الوصول؛ يعلّق Pause استخدام الكمبيوتر، وينهي Stop computer use الجلسات الحالية. وضع الموافقة الصارم اختياري. اطلب معاينة مباشرة عندما تريد متابعة العمل.",
  updateTitle: "تحديثات في الوقت الذي تختاره",
  updateBody: "اختر Check for updates (التحقق من التحديثات) من التطبيق. قبل تثبيت أي تحديث، يتحقق من ملف التنزيل وتوقيع Codewhale وتوثيق Apple، ويحتفظ بالنسخة السابقة من التطبيق للاسترداد. على Windows، نزّل أحدث ملف ZIP وراجع مجموع التحقق SHA-256 الخاص به.",
  help: "الإعداد واستكشاف الأخطاء وإصلاحها",
  notes: "ملاحظات الإصدار",
  demo: "شاهد فحص الخلفية",
  source: "عرض على GitHub",
  platforms: "تطبيق macOS موثّق من Apple. معاينة Windows 11 x64 غير موقّعة. دعم Linux تجريبي، من المصدر أو عبر Docker. على Windows وLinux، تستخدم بعض الإجراءات الفأرة ولوحة المفاتيح الفعليتين لديك.",
  connectTitle: "إعداد اتصال MCP المباشر",
  connectVersion: "يتضمن Codewhale 0.10.2 إضافة Computer Use قديمة. تثبيت مدخل الكتالوج لا يحدّثها. اتصل بمساعد Mac المثبّت مباشرة عبر MCP.",
  connectLimit: "يضيف اتصال MCP المباشر أدوات من دون مهارات الإضافة. لتجنب تكرار الأدوات، إذا كانت الإضافة مفعّلة فنفّذ أولًا /plugin disable computer-use.",
  connectRuntime: "يتضمن التطبيق Node؛ لا حاجة إلى تثبيته بشكل منفصل. إذا كان التطبيق مثبّتاً في مكان آخر، فاضبط APP على المسار الفعلي لحزمة التطبيق.",
  connectReload: "في جلسة طرفية قيد التشغيل، نفّذ /mcp reload ثم اطلب:",
  connectPrompt: "تحقّق من أذونات Computer Use باستخدام request_access. لا ترسل أي إدخال.",
  connectExpected: "تحقّق من via: app وإصدار المساعد والأذونات الناقصة في الرد. إذا كان المساعد غير موجود، فتوقّف واتبع إرشادات الإعداد. يتحقّق هذا من الاتصال والأذونات فقط.",
  connectGuide: "دليل إعداد MCP",
  contributeTitle: "ساهم في تحسين Computer Use",
  contributeBody: "حسّن التوثيق أو اختبر سير عمل في أحد التطبيقات وشارك نتائج قابلة لإعادة الإنتاج.",
  contributeGuide: "دليل المساهمة",
  contributeIssue: "الإبلاغ عن مشكلة",
};
