---
section: Fixed
prs: #7967
credit: @NieZhuZhu
---
Webhooks stop retrying permanent HTTP errors and still retry temporary failures, including HTTP 425.
