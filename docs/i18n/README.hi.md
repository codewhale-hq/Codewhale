<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale, Rust में लिखा एक ओपन-सोर्स कोडिंग एजेंट है, जिसे आप डेस्कटॉप ऐप में या अपने टर्मिनल में इस्तेमाल कर सकते हैं। होस्ट किया हुआ या लोकल मॉडल चुनें, काम कई एजेंटों में बाँटें और नतीजे जाँचें।**

macOS (Apple silicon या Intel) या Linux x64 के लिए [डेस्कटॉप ऐप](https://codewhale.net/install#desktop) डाउनलोड करें, या इस कमांड से macOS या Linux पर टर्मिनल ऐप इंस्टॉल करें (Windows x64 पर winget का उपयोग करें; देखें [इंस्टॉल करें](#इंस्टॉल-करें)):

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

[वेबसाइट](https://codewhale.net) · [दस्तावेज़](../README.md) · [बदलाव सूची](../../CHANGELOG.md) · [योगदान](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="StepFun (step-5) पर एक असली कार्य के बाद टर्मिनल में Codewhale v0.10.5: इसने ls.py को संपादित किया, python3 -m unittest -v test_ls.py चलाने से पहले अनुमति का इंतज़ार किया, 2 पास होने वाले टेस्ट चलाए और परिणाम बताया।">

<sub>Accept Edits मोड में StepFun पर step-5 चलाते हुए प्रकाशित Codewhale v0.10.5 (fbfb04730783) पर वास्तविक सत्र।</sub>

</div>

## टर्मिनल संस्करण 0.10.6 में नया क्या है

- **ऑफ़लाइन मॉडल खोजें** — `codewhale models --search "hy4.1 flash"`
- **बातचीत और वर्कर देखें** — `F6` · `/view`
- **वर्कर का मॉडल उसकी भूमिका में सहेजें** — `/fleet workers` → `S`
- **संदर्भ संक्षेपण का खर्च और टूल की विफलताएँ देखें** — `codewhale stats`
- **Computer Use चालू या बंद करें** — `/plugin` → **Computer Use**
- **ChatGPT खाता बदलें** — `/connect openai-codex`

[अपग्रेड के निर्देश और ज्ञात समस्याएँ](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## इंस्टॉल करें

### डेस्कटॉप ऐप

Codewhale Desktop, macOS (Apple silicon या Intel) के लिए साइन और नोटराइज़ की गई डिस्क इमेज के रूप में, और Linux x64 के लिए apt पैकेज या AppImage के रूप में आता है। इसे [codewhale.net/install](https://codewhale.net/install#desktop) से डाउनलोड करें। इसमें इसका अपना इंजन शामिल है, इसलिए इसे टर्मिनल ऐप की ज़रूरत नहीं है, और यह आपके टर्मिनल में `codewhale` कमांड नहीं जोड़ता। Codewhale Desktop का कोई Windows डाउनलोड नहीं है। Windows पर टर्मिनल ऐप इंस्टॉल करें।

### टर्मिनल ऐप

ऊपर दी गई इंस्टॉल स्क्रिप्ट macOS और Linux पर चेकसम-सत्यापित `codewhale` और इसके छोटे उपनाम `codew` को `~/.local/bin` में रखती है। यदि आपका शेल `command not found` बताता है, तो `~/.local/bin` को अपने `PATH` में जोड़ें ([विवरण](../INSTALL.md#put-it-on-your-path))। सीधे इंस्टॉल किया है तो `codewhale update --check` से अपडेट जाँचें और `codewhale update` से इंस्टॉल करें। पैकेज मैनेजर से इंस्टॉल किया है तो उसी से अपडेट करें।

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Linux, macOS और Windows (x64 और arm64) के लिए पूर्व-निर्मित बाइनरी उपलब्ध हैं।
**0.10.6 को Windows on ARM या Windows 10 के शुरुआती संस्करण (1607) वाले वास्तविक उपकरणों पर नहीं जाँचा गया है।** Windows ARM64 पर नेटिव ARM64 Node.js के साथ npm इस्तेमाल करें।
Scoop, Nix, Linux पर Homebrew, Android/Termux (प्रीव्यू) और मैनुअल डाउनलोड [docs/INSTALL.md](../INSTALL.md) में हैं; कंटेनर इमेज [docs/DOCKER.md](../DOCKER.md) में हैं। प्रति मशीन एक ही इंस्टॉल तरीका इस्तेमाल करें ताकि `PATH` पर दो बाइनरी एक-दूसरे को ओवरशैडो न करें।

## त्वरित शुरुआत

डेस्कटॉप ऐप में, वह फ़ोल्डर चुनें जिसमें आप काम करना चाहते हैं; जब Codewhale पूछे कि क्या वह उस फ़ोल्डर की फ़ाइलों के साथ काम कर सकता है, तो Trust folder चुनें; किसी मॉडल प्रदाता को उसकी API कुंजी से कनेक्ट करें, या आपके कंप्यूटर पर Ollama चल रहा हो तो Ollama चुनें; फिर संदेश बॉक्स में कोई कार्य लिखें ([हर चरण](../INSTALL.md#desktop-app-first-run))।

टर्मिनल में:

1. अपने काम को commit या stash करें, फिर किसी git रिपॉजिटरी के रूट से `codewhale` चलाएँ।
2. 0.10.6 के टर्मिनल में `/connect` से अपना पहला प्रदाता या लोकल मॉडल चुनें। प्रदाता बदलने के लिए `/provider` या `F3` और मॉडल बदलने के लिए `/model` इस्तेमाल करें। अपने मौजूदा Codewhale खाते में `codewhale login` या `/login` से साइन इन करें।
3. इसे कोई कार्य दें:

```text
Fix the failing tests and explain what changed.
```

अनुमति देने से पहले कार्रवाई पढ़ें। विवरण के लिए `d`, एक बार अनुमति देने के लिए `y` और मना करने के लिए `n` दबाएँ। 0.10.6 में `a` इस बातचीत के लिए अनुमति का विकल्प चुनता है। पुष्टि के लिए `Enter` दबाएँ या वापस जाने के लिए `Esc`। `F6` या `/view` से Agent View खोलकर देखें कि कौन सी बातचीत और कौन से वर्कर आपके जवाब की प्रतीक्षा कर रहे हैं। बाकी कमांड और शॉर्टकट `/help` में मिलेंगे।

## क्षमताएँ

- **प्रदाता और लोकल मॉडल।** Anthropic, OpenAI, DeepSeek (डिफ़ॉल्ट रूप से `deepseek-flash` / V4.1 Flash; [विवरण](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, OpenAI-संगत एंडपॉइंट, और Ollama, vLLM या SGLang के ज़रिए लोकल रनटाइम। `/router` से `/model auto` की रूटिंग तय करें और `/turn inspect` से देरी और लागत देखें। देखें [प्रदाता](../PROVIDERS.md)।
- **रसीदें और रोलबैक:** `/receipts` (या बाहर निकलने के बाद `codewhale receipts --last`) बदली गई फ़ाइलें, कमांड, वेब/MCP कॉल, सब-एजेंट, अनुमतियाँ और विफलताएँ दर्ज करता है। `/undo` रिस्टोर पॉइंट जाँचता है और बाद के बदलावों को ओवरराइट करने से मना करता है। `/undo select` से चुनें कि कहाँ तक वापस जाना है। `/restore` बाद के बदलावों को ओवरराइट कर सकता है और इसके लिए `/trust on` या Full Access चाहिए। देखें [रसीदें](../RECEIPTS.md)।
- **सब-एजेंट, फ्लीट और वर्कफ़्लो:** `/goal` से बहु-टर्न लक्ष्य चलाएँ, काम को [सब-एजेंटों](../SUBAGENTS.md) को सौंपें, भूमिका- और मॉडल-विशिष्ट [फ्लीट (Fleets)](../FLEET.md) का समन्वय करें, या रिपॉजिटरी में सहेजे [वर्कफ़्लो](../WORKFLOW_AUTHORING.md) चलाएँ। Full Access में भी एजेंट के सुझाए हर दीर्घकालिक लक्ष्य की पुष्टि आपको करनी होती है।
- **MCP, स्किल्स, हुक्स और प्लगइन:** [MCP सर्वर](../MCP.md), [स्किल्स](../SKILLS.md), [प्लगइन](../PLUGINS.md) और लाइफसाइकिल [हुक्स](../HOOKS.md) जोड़ें। डिफ़ॉल्ट रूप से `tool_search` ज़रूरत पड़ने पर MCP टूल के स्कीमा लोड करता है ताकि उन्हें सीधे कॉल किया जा सके। आप उन्हीं अनुमति नियमों के तहत `execute_tools` से कई कॉल एक साथ चला सकते हैं। [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS और Windows x64 का प्रीव्यू) तब तक बंद रहता है जब तक आप समीक्षा करके इसे चालू न करें। नवीनतम स्थिर संस्करण इंस्टॉल करने, अनुमतियों की समीक्षा करने और इसे चालू या बंद करने के लिए `/plugin` खोलें। [सेटअप और अपडेट](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **सीधी संगतता:** `AGENTS.md` को स्वचालित रूप से पढ़ता है। [config.example.toml](../../config.example.toml) में `project_instruction_imports` के ज़रिए `CLAUDE.md`, `.cursorrules` या `.github/copilot-instructions.md` चुनें। `/import-claude` से Claude Code सेटिंग्स और MCP सर्वर आयात करें, या `/plugin install` से Claude Code प्लगइन (स्किल्स, कमांड, एजेंट प्रोफ़ाइल, MCP) और DeepSeek Harness (DSH) प्लगइन इंस्टॉल करें ([विवरण](../CLAUDE_PLUGIN_COMPAT.md))।

## एंट्री पॉइंट

| कमांड | उद्देश्य |
| --- | --- |
| `codewhale` | इंटरैक्टिव टर्मिनल ऐप |
| `codewhale exec "…"` | स्क्रिप्ट और CI के लिए हेडलेस सिंगल-टास्क रनर ([गाइड](../INSTALL.md#headless-scripts-ci); `--auto` सैंडबॉक्स न होने पर Full Access उपयोग करता है) |
| `codewhale web` | `127.0.0.1` पर लोकल वेब क्लाइंट ([गाइड](../WEB.md)) |
| `codewhale review --pr N` | सलाहकारी GitHub PR समीक्षा; [GitHub बॉट सेटअप](../GITHUB_ACTION.md#set-up-your-own-bot) आपकी अपनी कुंजी पर चलता है |
| `codewhale app-server --http` | थ्रेड, इवेंट, अनुमतियों और प्रति-टर्न डिफ़ के लिए लोकल HTTP [Runtime API](../RUNTIME_API.md) |
| `codewhale serve --acp` | Zed जैसे एडिटर के लिए stdio पर Agent Client Protocol |

सभी एंट्री पॉइंट एक ही Rust इंजन साझा करते हैं ([आर्किटेक्चर](../ARCHITECTURE.md))। समुदाय द्वारा संचालित [VS Code एक्सटेंशन](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) ([स्रोत](https://github.com/HengQuWorld/CodeWhale-VSCode)) उसी इंजन से जुड़ता है। वर्तमान रिलीज़ और डेस्कटॉप/क्लाउड स्थिति के लिए [नवीनतम रिलीज़ नोट्स](https://github.com/codewhale-hq/Codewhale/releases/latest) और [रोडमैप](../ROADMAP.md) देखें।

## अनुमतियाँ, सैंडबॉक्सिंग और गोपनीयता

`Shift+Tab` अनुमति मोड बदलता है: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` केवल ऑटोकम्प्लीट करता है)। **Accept Edits** (डिफ़ॉल्ट) git रिपॉजिटरी के भीतर संपादन लागू करता है और कमांड से पहले पूछता है। **Ask** संपादन और शेल कमांड से पहले पूछता है। **Plan** केवल-पढ़ने के लिए है। **Auto-Review** नियमित कॉल को स्वीकृत करने और उच्च-जोखिम वाले कॉल को रोकने के लिए नियमों और समीक्षक मॉडल का उपयोग करता है। **Full Access** नियमित टूल कॉल की अनुमति नहीं माँगता और OS सैंडबॉक्स बंद कर देता है। रिपॉजिटरी के नियम और प्रबंधित नीति लागू रहते हैं। देखें [मोड](../MODES.md)।

Ask, Accept Edits और Auto-Review में, जहाँ उपलब्ध हो वहाँ कमांड OS सैंडबॉक्स में चलते हैं: macOS पर Seatbelt और Linux पर bubblewrap (Windows पर अभी OS सैंडबॉक्स नहीं है)। सैंडबॉक्स किए गए कमांड और टर्मिनल सत्र `~/.ssh`, `~/.aws` या `.env` जैसी क्रेडेंशियल फ़ाइलें नहीं पढ़ सकते। भेजने से पहले संपादित (redacted) आउटगोइंग अनुरोध देखने के लिए `/preview-request` चलाएँ।

प्रदाता की कुंजियाँ आपके कंप्यूटर पर सेव होती हैं। आप चुन सकते हैं कि कौन सी कुंजियाँ क्लाउड सत्र के साथ साझा करनी हैं। केवल साइन इन करने से वे साझा नहीं होतीं। लोकल मॉडल के लिए कुंजी नहीं चाहिए। दर पता होने पर `/cost` और फ़ुटर में सत्र की लागत दिखती है।

एग्रीगेट टेलीमेट्री डिफ़ॉल्ट रूप से चालू है (संस्करण, OS, सत्र की अवधि/परिणाम, बिल्ट-इन प्रदाता ID, बिल्ट-इन सार्वजनिक कैटलॉग मॉडल ID (कस्टम, निजी या स्थानीय मॉडल `other` के रूप में गिने जाते हैं), कुल टोकन, बिल्ट-इन टूल कॉल/त्रुटि गणना और फ़ीचर/त्रुटि काउंटर; हर 90 दिन में बदलने वाली रैंडम इंस्टॉल ID; कभी भी कोड, प्रॉम्प्ट, बातचीत, कस्टम/निजी मॉडल नाम, फ़ाइल/रेपो/ब्रांच नाम, क्रेडेंशियल या IP पते नहीं)। भेजने के लिए कतार में लगी रिपोर्ट `codewhale config telemetry --show-pending` से देखें। रिपोर्टिंग बंद करने के लिए यह कमांड चलाएँ।

```bash
codewhale config set telemetry false
```

स्टार्टअप पर Codewhale GitHub पर नए रिलीज़ की भी जाँच करता है (छोड़ने के लिए `CODEWHALE_NO_UPDATE_CHECK=1`) और लगभग हर घंटे `codewhale.net` पर नए मॉडल जाँचता है, या उसके जवाब न दे पाने पर `models.dev` पर (छोड़ने के लिए `CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` या `[catalog] auto_refresh = false`; CI और `DO_NOT_TRACK` में स्वतः बंद रहता है)। विवरण: [अधिकार क्रम](../AUTHORIZATION_ORDER.md), [सैंडबॉक्सिंग](../SANDBOX.md) और [टेलीमेट्री](../TELEMETRY.md)।

## दस्तावेज़

ये गाइड 0.10.6 के सोर्स कोड पर आधारित हैं। `codewhale --version` के नतीजे की तुलना [नवीनतम प्रकाशित रिलीज़](https://github.com/codewhale-hq/Codewhale/releases/latest) से करें।

| यहाँ से शुरू करें | संदर्भ |
| --- | --- |
| [उपयोगकर्ता गाइड](../GUIDE.md) | [कॉन्फ़िगरेशन](../CONFIGURATION.md) |
| [इंस्टॉलेशन](../INSTALL.md) | [आर्किटेक्चर](../ARCHITECTURE.md) |
| [प्रदाता और लोकल मॉडल](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [मोड और अनुमतियाँ](../MODES.md) | [प्लगइन निर्माण](../PLUGIN_AUTHORING.md) |
| [कीबाइंडिंग](../KEYBINDINGS.md) | [रसीदें](../RECEIPTS.md) |
| [GitHub PR समीक्षा](../GITHUB_ACTION.md) | [सभी दस्तावेज़](../README.md) |

## योगदान और लाइसेंस

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Codewhale योगदानकर्ता वॉल"></a>

[योगदानकर्ता वॉल](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) कोड, सह-लिखित कमिट, आगे बढ़ाए गए PR और श्रेय प्राप्त रिपोर्ट को ट्रैक करती है। बग रिपोर्ट और फ़ीचर प्रस्ताव [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose) में, प्रश्न [Discussions](https://github.com/codewhale-hq/Codewhale/discussions) में जाएँ, और योगदान दिशानिर्देश व लेआउट [CONTRIBUTING.md](../../CONTRIBUTING.md) ([प्रोजेक्ट संरचना](../../CONTRIBUTING.md#project-structure)) में हैं। [Discord](https://discord.gg/37gfS3ksug) पर जुड़ें या Whale Brothers समूह के लिए WeChat पर `hunterbown` जोड़ें।

Codewhale की शुरुआत `deepseek-tui` के रूप में हुई थी और यह इसके कॉन्फ़िग व सत्रों के साथ बैकवर्ड-संगत है। इसका रखरखाव स्वतंत्र रूप से किया जाता है और यह DeepSeek या किसी अन्य मॉडल प्रदाता से संबद्ध नहीं है।

[MIT](../../LICENSE)। तृतीय-पक्ष सूचनाएँ: [सम्मिलित स्रोत](../../THIRD_PARTY_NOTICES.md) और [अनुकूलित डिज़ाइन](../THIRD_PARTY_NOTICES.md).
