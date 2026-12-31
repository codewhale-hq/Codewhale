<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale وكيل برمجة مفتوح المصدر، مكتوب بلغة Rust، يمكنك استخدامه في تطبيق سطح مكتب أو في طرفيتك. اختر نموذجًا مستضافًا أو محليًا، ووزّع العمل على عدة وكلاء ثم راجع النتائج.**

نزّل [تطبيق سطح المكتب](https://codewhale.net/install#desktop) لنظام macOS (Apple silicon أو Intel) أو Linux x64، أو ثبّت تطبيق الطرفية على macOS أو Linux بهذا الأمر (على Windows x64 استخدم winget؛ راجع [التثبيت](#التثبيت)):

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

[الموقع](https://codewhale.net) · [التوثيق](../README.md) · [سجل التغييرات](../../CHANGELOG.md) · [المساهمة](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [Català](README.ca.md)

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 في الطرفية بعد مهمة حقيقية على StepFun (step-5): عدّل ملف ls.py، وانتظر الموافقة قبل تشغيل python3 -m unittest -v test_ls.py، وشغّل اختبارين ناجحين ثم عرض النتيجة.">

<sub>جلسة حقيقية على الإصدار المنشور Codewhale v0.10.5 (fbfb04730783) باستخدام step-5 على StepFun في وضع Accept Edits.</sub>

</div>

## الجديد في إصدار الطرفية 0.10.6

- **البحث عن النماذج دون اتصال** — `codewhale models --search "hy4.1 flash"`
- **عرض المحادثات والوكلاء** — `F6` · `/view`
- **حفظ نموذج الوكيل في دوره** — `/fleet workers` → `S`
- **مراجعة تكاليف ضغط السياق وإخفاقات الأدوات** — `codewhale stats`
- **تشغيل Computer Use أو إيقافه** — `/plugin` → **Computer Use**
- **التبديل بين حسابات ChatGPT** — `/connect openai-codex`

[ملاحظات الترقية والمشكلات المعروفة](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## التثبيت

### تطبيق سطح المكتب

يأتي Codewhale Desktop بصورة قرص موقّعة وموثّقة (notarized) لنظام macOS (Apple silicon أو Intel)، وبحزمة apt أو AppImage لنظام Linux x64. نزّله من [codewhale.net/install](https://codewhale.net/install#desktop). يتضمن محركه الخاص، فلا يحتاج إلى تطبيق الطرفية، ولا يضيف الأمر `codewhale` إلى طرفيتك. لا يتوفر تنزيل من Codewhale Desktop لنظام Windows. على Windows، ثبّت تطبيق الطرفية.

### تطبيق الطرفية

يضع سكربت التثبيت أعلاه الملف التنفيذي `codewhale` المتحقق من بصمته والاختصار `codew` في `~/.local/bin` على macOS وLinux. إذا أبلغت الصدفة عن `command not found`، فأضف `~/.local/bin` إلى `PATH` ([التفاصيل](../INSTALL.md#put-it-on-your-path)). إذا ثبّت التطبيق مباشرةً، فتحقق من التحديثات عبر `codewhale update --check` وثبّتها عبر `codewhale update`. إذا ثبّتّه بمدير حزم فحدّثه بالمدير نفسه.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

تتوفر ملفات تنفيذية جاهزة لأنظمة Linux وmacOS وWindows (معماريتي x64 وarm64).
**لم نختبر 0.10.6 على أجهزة فعلية تعمل بنظام Windows على ARM أو بالإصدارات المبكرة من Windows 10 (الإصدار 1607).** على Windows ARM64 استخدم npm مع نسخة Node.js الأصلية لمعمارية ARM64.
تجد طرق Scoop وNix وHomebrew على Linux وAndroid/Termux (معاينة) والتنزيل اليدوي في [docs/INSTALL.md](../INSTALL.md)، وصور الحاويات في [docs/DOCKER.md](../DOCKER.md). استخدم طريقة تثبيت واحدة لكل جهاز حتى لا يحجب ملفان تنفيذيان بعضهما في `PATH`.

## البدء السريع

في تطبيق سطح المكتب، اختر المجلد الذي تريد العمل فيه، واختر Trust folder عندما يسألك Codewhale هل يمكنه العمل مع الملفات في ذلك المجلد، ثم اربط مزوّد نماذج بمفتاح API الخاص به أو اختر Ollama أثناء تشغيله على حاسوبك، ثم اكتب مهمة في مربع الرسالة ([كل خطوة](../INSTALL.md#desktop-app-first-run)).

في الطرفية:

1. احفظ عملك عبر commit أو stash، ثم شغّل `codewhale` من جذر مستودع git.
2. في طرفية 0.10.6، اختر بنفسك المزوّد الأول أو نموذجًا محليًا عبر `/connect`. غيّر المزوّد عبر `/provider` أو `F3` والنموذج عبر `/model`. سجّل الدخول إلى حساب Codewhale موجود عبر `codewhale login` أو `/login`.
3. أعطه مهمة:

```text
Fix the failing tests and explain what changed.
```

اقرأ الإجراء المطلوب قبل الموافقة. اضغط `d` للتفاصيل، أو `y` للسماح مرة واحدة، أو `n` للرفض. في 0.10.6 يحدّد `a` خيار السماح لهذه المحادثة. اضغط `Enter` للتأكيد أو `Esc` للرجوع. افتح عرض الوكلاء عبر `F6` أو `/view` لمعرفة المحادثات والعمّال الذين ينتظرونك. راجع `/help` لبقية الأوامر والاختصارات.

## القدرات

- **المزوّدون والنماذج المحلية.** Anthropic وOpenAI وDeepSeek (`deepseek-flash` / V4.1 Flash افتراضيًا؛ [التفاصيل](../PROVIDERS.md#deepseek-v41-flash)) وGoogle وMistral وMoonshot وOpenRouter وxAI، ونقاط نهاية متوافقة مع OpenAI، وبيئات التشغيل المحلية عبر Ollama أو vLLM أو SGLang. اضبط توجيه `/model auto` عبر `/router`، وتحقق من زمن الاستجابة والتكلفة عبر `/turn inspect`. راجع [المزوّدون](../PROVIDERS.md).
- **الإيصالات والتراجع:** يسجّل `/receipts` (أو `codewhale receipts --last` بعد الخروج) الملفات المعدّلة والأوامر واستدعاءات الويب/MCP والوكلاء الفرعيين والموافقات والإخفاقات. يتحقق `/undo` من نقاط الاستعادة ويرفض الكتابة فوق التعديلات اللاحقة. اختر نقطة الرجوع عبر `/undo select`. قد يكتب `/restore` فوق التعديلات اللاحقة ويتطلب `/trust on` أو Full Access. راجع [الإيصالات](../RECEIPTS.md).
- **الوكلاء الفرعيون والأساطيل وسير العمل:** نفّذ أهدافًا متعددة الدورات عبر `/goal`، وفوّض المهام إلى [وكلاء فرعيين](../SUBAGENTS.md)، ونسّق [أساطيل (Fleets)](../FLEET.md) بأدوار ونماذج محددة، أو شغّل [مسارات عمل](../WORKFLOW_AUTHORING.md) محفوظة داخل المستودع. تؤكّد بنفسك كل هدف مستمر يقترحه الوكيل، حتى في Full Access.
- **MCP والمهارات والخطافات والإضافات:** اربط [خوادم MCP](../MCP.md) و[المهارات](../SKILLS.md) و[الإضافات](../PLUGINS.md) و[خطافات](../HOOKS.md) دورة الحياة. بشكل افتراضي، تحمّل `tool_search` مخططات أدوات MCP المؤجلة لاستدعائها مباشرة. ويمكنك تجميع الاستدعاءات باستخدام `execute_tools` وفق قواعد الموافقة نفسها. تظل إضافة [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (لنظام macOS ونسخة معاينة لنظام Windows x64) معطّلة حتى تراجعها وتفعّلها. افتح `/plugin` لتثبيت أحدث إصدار مستقر ومراجعة صلاحياته وتشغيله أو إيقافه. [الإعداد والتحديثات](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **توافق مباشر:** يقرأ `AGENTS.md` تلقائيًا. ويمكنك تفعيل `CLAUDE.md` أو `.cursorrules` أو `.github/copilot-instructions.md` عبر `project_instruction_imports` في [config.example.toml](../../config.example.toml). استورد إعدادات Claude Code وخوادم MCP عبر `/import-claude`، أو ثبّت إضافات Claude Code (المهارات والأوامر وملفات الوكلاء وMCP) وإضافات DeepSeek Harness (DSH) عبر `/plugin install` ([التفاصيل](../CLAUDE_PLUGIN_COMPAT.md)).

## نقاط الدخول

| الأمر | الغرض |
| --- | --- |
| `codewhale` | تطبيق الطرفية التفاعلي |
| `codewhale exec "…"` | مشغّل مهمة واحدة دون واجهة للسكربتات وCI ([الدليل](../INSTALL.md#headless-scripts-ci)؛ يستخدم `--auto` وضع Full Access ما لم يكن معزولًا) |
| `codewhale web` | عميل ويب محلي على `127.0.0.1` ([الدليل](../WEB.md)) |
| `codewhale review --pr N` | مراجعة استشارية لطلبات السحب على GitHub؛ [إعداد بوت GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) يعمل بمفتاحك الخاص |
| `codewhale app-server --http` | واجهة HTTP محلية لـ [Runtime API](../RUNTIME_API.md) للمحادثات والأحداث والموافقات وفروقات كل دورة |
| `codewhale serve --acp` | بروتوكول Agent Client Protocol عبر stdio لمحررات مثل Zed |

تشترك جميع نقاط الدخول في محرك Rust واحد ([البنية المعمارية](../ARCHITECTURE.md)). وتتصل [إضافة VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) التي يرعاها المجتمع ([المصدر](https://github.com/HengQuWorld/CodeWhale-VSCode)) بالمحرك نفسه. راجع [ملاحظات أحدث إصدار](https://github.com/codewhale-hq/Codewhale/releases/latest) و[خارطة الطريق](../ROADMAP.md) لحالة الإصدار وسطح المكتب والسحابة.

## الأذونات والعزل والخصوصية

يدوّر `Shift+Tab` بين أوضاع الأذونات: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` للإكمال التلقائي فقط). يطبّق **Accept Edits** (الافتراضي) التعديلات داخل مستودع git ويسأل قبل تنفيذ الأوامر. يسأل **Ask** قبل التعديل وتنفيذ أوامر الصدفة. ويعمل **Plan** للقراءة فقط. يستخدم **Auto-Review** قواعد ونموذج مراجعة للموافقة على الاستدعاءات الروتينية ومنع عالية الخطورة. ويتجاوز **Full Access** طلبات الموافقة العادية على الأدوات ويعطّل عزل نظام التشغيل. تظل قواعد المستودع والسياسات المُدارة سارية. راجع [الأوضاع](../MODES.md).

في أوضاع Ask وAccept Edits وAuto-Review، تعمل الأوامر داخل بيئة عزل لنظام التشغيل حيثما توفرت: Seatbelt على macOS وbubblewrap على Linux (لا يتوفر عزل نظام تشغيل على Windows بعد). لا تستطيع الأوامر المعزولة وجلسات الطرفية قراءة مسارات بيانات الاعتماد مثل `~/.ssh` أو `~/.aws` أو ملفات `.env`. شغّل `/preview-request` لفحص الطلب الصادر بعد تنقيحه قبل إرساله.

تُحفظ مفاتيح المزوّد محليًا. يمكنك تحديد المفاتيح التي تشاركها مع الجلسات السحابية. تسجيل الدخول وحده لا يشاركها. لا تحتاج النماذج المحلية إلى مفتاح. يعرض `/cost` والشريط السفلي تكلفة الجلسة عند معرفة الأسعار.

القياس عن بُعد المجمّع مفعّل افتراضيًا (الإصدار، نظام التشغيل، مدة الجلسة ونتيجتها، معرّفات المزودين المدمجين، معرّفات النماذج في الكتالوج العام المدمج (تُسجَّل النماذج المخصّصة أو الخاصة أو المحلية كـ `other`)، إجمالي الرموز، عدّادات استدعاء وأخطاء الأدوات المدمجة، وعدّادات الميزات والأخطاء؛ معرّف تثبيت عشوائي يتغيّر كل 90 يومًا؛ لا يُرسل أبدًا الكود أو المطالبات أو المحادثات أو أسماء النماذج المخصّصة/الخاصة أو أسماء الملفات/المستودعات/الفروع أو بيانات الاعتماد أو عناوين IP). اعرض التقارير بانتظار الإرسال عبر `codewhale config telemetry --show-pending`. لإيقاف التقارير شغّل الأمر التالي.

```bash
codewhale config set telemetry false
```

عند التشغيل يتحقق Codewhale أيضًا من وجود إصدار جديد على GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` للتخطي) ويتحقق كل ساعة تقريبًا من وجود نماذج جديدة على `codewhale.net`، أو `models.dev` عندما يتعذر عليه الرد (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` أو `[catalog] auto_refresh = false` للتخطي؛ ويُعطّل تلقائيًا في بيئات CI وعند تفعيل `DO_NOT_TRACK`). التفاصيل: [ترتيب التفويض](../AUTHORIZATION_ORDER.md)، [العزل](../SANDBOX.md)، و[القياس عن بُعد](../TELEMETRY.md).

## التوثيق

تغطي هذه الأدلة الشفرة المصدرية للإصدار 0.10.6. قارن نتيجة `codewhale --version` مع [أحدث إصدار منشور](https://github.com/codewhale-hq/Codewhale/releases/latest).

| ابدأ هنا | المرجع |
| --- | --- |
| [دليل المستخدم](../GUIDE.md) | [الإعدادات](../CONFIGURATION.md) |
| [التثبيت](../INSTALL.md) | [البنية المعمارية](../ARCHITECTURE.md) |
| [المزوّدون والنماذج المحلية](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [الأوضاع والأذونات](../MODES.md) | [تطوير الإضافات](../PLUGIN_AUTHORING.md) |
| [اختصارات المفاتيح](../KEYBINDINGS.md) | [الإيصالات](../RECEIPTS.md) |
| [مراجعة طلبات السحب على GitHub](../GITHUB_ACTION.md) | [جميع الوثائق](../README.md) |

## المساهمة والترخيص

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="جدار المساهمين في Codewhale"></a>

يتابع [جدار المساهمين](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) الكود والمساهمات المشتركة وطلبات السحب المرحلة والبلاغات المعتمدة. تُرسل بلاغات الأخطاء ومقترحات الميزات إلى [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose)، والأسئلة إلى [Discussions](https://github.com/codewhale-hq/Codewhale/discussions)، وتجد إرشادات المساهمة وهيكلة المشروع في [CONTRIBUTING.md](../../CONTRIBUTING.md) ([بنية المشروع](../../CONTRIBUTING.md#project-structure)). انضم إلينا على [Discord](https://discord.gg/37gfS3ksug) أو أضف `hunterbown` على WeChat للانضمام إلى مجموعة Whale Brothers.

بدأ Codewhale باسم `deepseek-tui` ويحافظ على التوافق الرجعي مع إعداداته وجلساته. يُصان المشروع بشكل مستقل ولا يرتبط بـ DeepSeek أو أي مزوّد نماذج آخر.

[MIT](../../LICENSE). إشعارات الطرف الثالث: [المصادر المضمّنة](../../THIRD_PARTY_NOTICES.md) و[التصاميم المكيّفة](../THIRD_PARTY_NOTICES.md).
