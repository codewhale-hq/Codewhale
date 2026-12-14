import type { DocsGuideDict } from "../types";

/**
 * Turkish dictionary for the docs "Getting started" page. Latin script —
 * the reference body typography is kept.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "Başlangıç · Codewhale Belgeleri",
  metaDescription:
    "Masaüstü uygulamasına ya da terminal uygulamasına ihtiyacın var. Birini kur, bir model bağla ve ilk görevine başla. Model ve rollerden oluşan bir kadro istediğinde Fleet ekle.",
  bodyClassName: "text-ink-soft leading-relaxed",
  overviewTitle: "Başlangıç",
  overviewLead:
    "Masaüstü uygulamasına ya da terminal uygulamasına ihtiyacın var. Birini kur, modelini bağla ve Codewhale'e bir görev ver. Fleet kurulumu isteğe bağlıdır.",
  sessionTitle: "Gerçek bir oturum izle",
  sessionLead:
    "Bir görevi ilk istekten tamamlanmış sonuca kadar takip et.",
  nextTitle: "Sıradaki adım",
  sourceNote:
    "Daha fazla bilgi için belgelerdeki kullanıcı kılavuzuna ve klavye kısayollarına bak.",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "Codewhale'i kur, bir model bağla ve ilk görevine başla. Model ve rollerden oluşan bir kadro istediğinde Fleet ekle.",
  overviewLead:
    "Codewhale'i kur, modelini bağla ve ona bir görev ver. Fleet kurulumu isteğe bağlıdır.",
};
