import type { DocsGuideDict } from "../types";

/**
 * Arabic dictionary for the docs "Getting started" page. Arabic script
 * needs roomier leading than the Latin reference — loose, short of the
 * CJK treatment.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "البداية · توثيق Codewhale",
  metaDescription:
    "تحتاج إلى تطبيق سطح المكتب أو تطبيق الطرفية. ثبّت أحدهما، واربط نموذجًا، وابدأ مهمتك الأولى. أضف Fleet عندما تريد قائمة من النماذج والأدوار.",
  bodyClassName: "text-ink-soft leading-loose",
  overviewTitle: "البداية",
  overviewLead:
    "تحتاج إلى تطبيق سطح المكتب أو تطبيق الطرفية. ثبّت أحدهما، واربط نموذجك، وأعطِ Codewhale مهمة. إعداد Fleet اختياري.",
  sessionTitle: "شاهد جلسة حقيقية",
  sessionLead:
    "تابع مهمة من الطلب الأول إلى النتيجة النهائية.",
  nextTitle: "إلى أين بعد ذلك",
  sourceNote:
    "للمزيد من التفاصيل، راجع دليل المستخدم واختصارات لوحة المفاتيح في التوثيق.",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "ثبّت Codewhale، واربط نموذجًا، وابدأ مهمتك الأولى. أضف Fleet عندما تريد قائمة من النماذج والأدوار.",
  overviewLead:
    "ثبّت Codewhale، واربط نموذجك، وأعطه مهمة. إعداد Fleet اختياري.",
};
