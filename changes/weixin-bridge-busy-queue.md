---
section: Fixed
prs: #7952
credit: @NieZhuZhu
---
A message you send on WeChat while Codewhale is busy is now queued, with one short notice, and runs in order when the current turn finishes, including after a bridge restart. `/interrupt` no longer brings back a finished turn, `/compact` says so when work is still active or there is no conversation yet, and failed turns now show their error.
