---
section: Fixed
issues: #6184
prs: #7863
credit: @NieZhuZhu
---
When a provider refuses a streaming request but stalls while sending its explanation, Codewhale stops reading the error after 15 seconds. It discards partial messages and keeps Retry-After guidance on rate-limit responses. Healthy streams keep their existing time limits.
