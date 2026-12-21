---
section: Fixed
prs: #7882
credit: @NieZhuZhu
---
Checking the same unchanged file for errors twice no longer times out when the language server has nothing new to report. C and C++ files get a fresh check from clangd, including after an included header changes. With other servers that stay silent, you get the last known results marked as unverified instead of an error.
