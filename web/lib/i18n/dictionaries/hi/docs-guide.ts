import type { DocsGuideDict } from "../types";

/**
 * Hindi dictionary for the docs "Getting started" page. Devanagari gets a
 * touch more leading than the Latin reference, short of the CJK treatment.
 */
export const docsGuide: DocsGuideDict = {
  metaTitle: "शुरुआत कैसे करें · Codewhale दस्तावेज़ीकरण",
  metaDescription:
    "आपको डेस्कटॉप ऐप या टर्मिनल ऐप चाहिए। इनमें से एक इंस्टॉल करें, एक मॉडल कनेक्ट करें और अपना पहला काम शुरू करें। मॉडल और भूमिकाओं की सूची बनाना चाहें तो Fleet जोड़ें।",
  bodyClassName: "text-ink-soft leading-loose",
  overviewTitle: "शुरुआत कैसे करें",
  overviewLead:
    "आपको डेस्कटॉप ऐप या टर्मिनल ऐप चाहिए। इनमें से एक इंस्टॉल करें, अपना मॉडल कनेक्ट करें और Codewhale को कोई काम दें। Fleet सेटअप वैकल्पिक है।",
  sessionTitle: "एक असली सेशन देखें",
  sessionLead:
    "किसी काम को पहले अनुरोध से अंतिम परिणाम तक देखें।",
  nextTitle: "आगे क्या",
  sourceNote:
    "अधिक जानकारी के लिए दस्तावेज़ों में उपयोगकर्ता गाइड और कीबोर्ड शॉर्टकट देखें।",
};

export const docsGuideTerminal: Pick<DocsGuideDict, "metaDescription" | "overviewLead"> = {
  metaDescription:
    "Codewhale इंस्टॉल करें, एक मॉडल कनेक्ट करें और अपना पहला काम शुरू करें। मॉडल और भूमिकाओं की सूची बनाना चाहें तो Fleet जोड़ें।",
  overviewLead:
    "Codewhale इंस्टॉल करें, अपना मॉडल कनेक्ट करें और उसे कोई काम दें। Fleet सेटअप वैकल्पिक है।",
};
