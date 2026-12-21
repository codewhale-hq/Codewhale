---
section: Fixed
prs: #7889
credit: @NieZhuZhu
---
In Feishu, sending `/interrupt` just as a reply finishes no longer leaves the chat refusing new messages because of a turn that is already over. Switching threads while the interrupt is on its way is safe too.
