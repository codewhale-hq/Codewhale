---
section: Fixed
prs: #7885
credit: @NieZhuZhu
---
Adding a plugin marketplace is now refused when the saved marketplace list would exceed 1 MiB, instead of writing a list Codewhale could no longer read. Marketplaces already saved stay intact.
