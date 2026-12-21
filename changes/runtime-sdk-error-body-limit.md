---
section: Fixed
prs: #7890
credit: @NieZhuZhu
---
The Runtime SDK stops reading an error response once it has the 4,096 characters it keeps, instead of downloading all of it first. If the connection drops partway, the error includes the text that had arrived.
