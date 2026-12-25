---
section: Fixed
prs: #7965
credit: @NieZhuZhu
---
The WeCom bridge now keeps the partial text of a failed, canceled or interrupted turn. When a conversation is busy, it asks you to resend your message, and a message refused this way no longer runs later if WeCom delivers it again. Unsupported message types from people who are not on the allowlist get the pairing notice in direct chats and no reply in groups. `/compact` no longer creates a conversation.
