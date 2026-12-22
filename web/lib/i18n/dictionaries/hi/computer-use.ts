import type { ComputerUseDict } from "../types";

/**
 * Hindi dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as
 * the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · पूर्वावलोकन · Codewhale",
  metaDescription: "अपने एजेंट को macOS और Windows ऐप्स में काम करने दें। Mac पर उसके काम करते समय भी आप कंप्यूटर इस्तेमाल कर सकते हैं। Computer Use सहायक डाउनलोड करें।",
  title: "Computer Use",
  lead: "अपने एजेंट को macOS और Windows ऐप्स में काम करने दें। Mac पर उसके काम करते समय भी आप कंप्यूटर इस्तेमाल कर सकते हैं।",
  publisher: "Codewhale द्वारा",
  download: "Mac के लिए डाउनलोड करें",
  downloadZip: "ZIP आर्काइव (ऐप के भीतर अपडेटर इसका उपयोग करता है)",
  downloadWindows: "Windows के लिए डाउनलोड करें (x64 प्रीव्यू)",
  windowsReceipt: "Windows SHA-256 चेकसम",
  requirements: "macOS 13.5+ (Apple silicon और Intel) · Windows 11 x64 प्रीव्यू",
  included: "एक ही ऐप डाउनलोड। Node या कंपाइलर अलग से इंस्टॉल करने की ज़रूरत नहीं।",
  pendingTitle: "Mac डाउनलोड तैयार किया जा रहा है",
  pendingBody: "Apple नोटराइज़ेशन और रिलीज़ जाँच पूरी होने के बाद सार्वजनिक इंस्टॉलर यहाँ दिखाई देगा।",
  unavailableTitle: "डाउनलोड की उपलब्धता जाँची नहीं जा सकी",
  unavailableBody: "फिर से कोशिश करने के लिए इस पेज को रीफ़्रेश करें, या नीचे प्रकाशित रिलीज़ देखें।",
  releases: "प्रकाशित रिलीज़",
  receipt: "डाउनलोड सत्यापन विवरण",
  whatsNewTitle: "{version} में नया क्या है",
  whatsNewScope: "ये बदलाव Mac ऐप के लिए हैं।",
  whatsNewItems: [
    { title: "वेब पेज और Electron ऐप्स पढ़ना", body: "आपका एजेंट Chrome और VS Code में पेज को पहली बार देखते ही पढ़ लेता है।" },
    { title: "और ज़्यादा ऐप्स में ड्रैग करना", body: "उदाहरण के लिए, आपका एजेंट अब शतरंज ऐप में मोहरा ड्रैग कर सकता है।" },
    { title: "लंबी सूचियों में और नीचे तक पहुँचना", body: "आपका एजेंट सूची के दिखने वाले हिस्से से नीचे की पंक्तियाँ नाम से खोलता है, सिस्टम सेटिंग में भी।" },
    { title: "मिनिमाइज़ की गई विंडो देखना", body: "आपका एजेंट मिनिमाइज़ की गई विंडो को मिनिमाइज़ रखते हुए ही देख सकता है।" },
    { title: "और ज़्यादा खरीदारियों से पहले पूछना", body: "जिस खरीदारी बटन का नाम सिर्फ़ उसके अंदर के टेक्स्ट से पता चलता है, उसे दबाने से पहले भी आपका एजेंट पूछता है।" },
  ],
  whatsNewLimits: "LibreOffice में ड्रैग करना अब भी काम नहीं करता, और Chrome, VS Code और ऐसे ही ऐप्स में इसके लिए डीबगिंग पोर्ट पहले से खुला होना चाहिए। खरीदारी बटन तभी पहचाने जाते हैं, जब उनका लेबल अंग्रेज़ी में हो।",
  setup: "Computer Use सेट अप करें",
  steps: [
    { title: "ऐप इंस्टॉल करें", body: "डिस्क इमेज खोलें और Codewhale Computer Use को “ऐप्लिकेशन” में खींचकर छोड़ें। इसे “ऐप्लिकेशन” से खोलें, फिर मेनू बार में व्हेल के आइकन से Computer Use चुनें। Windows पर ZIP को एक्सट्रैक्ट करें और Codewhale Computer Use.exe खोलें।" },
    { title: "अनुमतियों की समीक्षा करें", body: "सेटअप बटनों से सिस्टम सेटिंग्ज़ में “ऐक्सेसिबिलिटी” और “स्क्रीन रिकॉर्डिंग” खोलें। कौन-सी अनुमतियाँ देनी हैं, यह आप तय करते हैं। Windows को किसी अतिरिक्त अनुमति की ज़रूरत नहीं है।" },
    { title: "अपना एजेंट कनेक्ट करें", body: "नीचे दिया गया macOS या Windows का MCP सेटअप कमांड चलाएँ।" },
  ],
  controlsTitle: "नियंत्रण आपके हाथ में",
  controlsBody: "macOS की अनुमतियाँ देने के बाद मानक मोड हर ऐप के लिए अनुमति माँगे बिना काम करता है। आपके प्रतिबंधित ऐप पहुँच से बाहर रहते हैं; Pause कंप्यूटर का इस्तेमाल रोकता है और Stop computer use मौजूदा सेशन समाप्त करता है। सख्त स्वीकृति मोड वैकल्पिक है। काम देखना चाहें, तो लाइव प्रीव्यू माँगें।",
  updateTitle: "अपडेट तब, जब आप चाहें",
  updateBody: "ऐप में Check for updates चुनें। अपडेट इंस्टॉल करने से पहले यह डाउनलोड, Codewhale हस्ताक्षर और Apple नोटराइज़ेशन की जाँच करता है, और रिकवरी के लिए पिछला ऐप सुरक्षित रखता है। Windows पर नवीनतम ZIP डाउनलोड करें और उसका SHA-256 चेकसम जाँचें।",
  help: "सेटअप और समस्या-समाधान",
  notes: "रिलीज़ नोट्स",
  demo: "बैकग्राउंड जाँच देखें",
  source: "GitHub पर देखें",
  platforms: "macOS ऐप नोटराइज़्ड है। Windows 11 x64 प्रीव्यू पर हस्ताक्षर नहीं हैं। Linux प्रायोगिक है, सोर्स या Docker से। Windows और Linux पर कुछ क्रियाएँ आपके असली माउस और कीबोर्ड का इस्तेमाल करती हैं।",
  connectTitle: "Codewhale कनेक्ट करें",
  connectVersion: "Codewhale 0.10.2 में Computer Use का पुराना प्लगइन शामिल है। कैटलॉग की प्रविष्टि इंस्टॉल करने से वह अपडेट नहीं होता। इंस्टॉल किए गए Mac सहायक से सीधे MCP के ज़रिए कनेक्ट करें।",
  connectLimit: "सीधा MCP कनेक्शन टूल जोड़ता है, प्लगइन स्किल नहीं। इसे पुराने अंतर्निर्मित प्लगइन के साथ न चलाएँ। यदि वह सक्षम है, तो पहले /plugin disable computer-use चलाएँ।",
  connectRuntime: "ऐप में Node शामिल है; उसे अलग से इंस्टॉल करने की ज़रूरत नहीं है। यदि ऐप कहीं और इंस्टॉल है, तो APP में ऐप बंडल का वास्तविक पथ दें।",
  connectReload: "चल रहे टर्मिनल सत्र में /mcp reload चलाएँ और यह कहें:",
  connectPrompt: "request_access से Computer Use की अनुमतियाँ जाँचें। कोई इनपुट न भेजें।",
  connectExpected: "जवाब में via: app, सहायक का संस्करण और अनुपलब्ध अनुमतियाँ देखें। यदि सहायक नहीं मिलता, तो रुकें और सेटअप संकेत का पालन करें। इससे केवल कनेक्शन और अनुमतियाँ जाँची जाती हैं।",
  connectGuide: "MCP सेटअप मार्गदर्शिका",
  contributeTitle: "Computer Use को बेहतर बनाने में मदद करें",
  contributeBody: "दस्तावेज़ सुधारें या किसी ऐप की कार्यप्रणाली जाँचें और दोहराए जा सकने वाले परिणाम साझा करें।",
  contributeGuide: "योगदान मार्गदर्शिका",
  contributeIssue: "समस्या रिपोर्ट करें",
};
