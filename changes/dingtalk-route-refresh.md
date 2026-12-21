---
section: Fixed
prs: #7883
credit: @NieZhuZhu
---
If a DingTalk reply link expires before a chunk is sent, the bridge waits for a fresh link and resumes at that chunk. An unconfirmed send is never automatically repeated.
