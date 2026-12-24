---
section: Fixed
prs: #7943
credit: @NieZhuZhu
---
The Feishu chat bridge now recovers chats concurrently on startup instead of letting one slow chat delay the rest, and retires older recovery tasks when a chat is rebound.
