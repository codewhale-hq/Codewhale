---
section: Added
issues: #7791
prs: #7833
credit: @SparkofSpike
---
Added opt-in keyless Baidu HTML search via `[search] provider = "baidu_html"` for Chinese queries. Codewhale does not send queries to `www.baidu.com` by default; when a Chinese-script query hits a DuckDuckGo failure, challenge, or empty result without opting in, the receipt note or error suggests enabling `provider = "baidu_html"` or configuring a keyed search provider. Baidu HTML counts as a third-party search service, so `[search] third_party = "off"` and pinned non-Baidu providers keep it off.
