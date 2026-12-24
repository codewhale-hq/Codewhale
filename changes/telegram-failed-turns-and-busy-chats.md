---
section: Fixed
prs: #7955
credit: @NieZhuZhu
---
The Telegram bridge now keeps the partial text of a failed, canceled or interrupted turn. A prompt that arrives just as another turn starts is now rejected with a request to resend it, instead of running later without notice. `/compact` no longer creates a conversation, and blank message parts are no longer sent.
