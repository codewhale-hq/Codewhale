---
section: Fixed
prs: #7964
credit: @NieZhuZhu
---
The Feishu bridge now tells you when a thread is busy and asks you to resend, instead of silently dropping your message. `/compact` no longer creates an empty thread, and `/interrupt` recovers a chat whose turn has already ended. Pictures and other non-text messages follow the same group and allowlist rules as text.
