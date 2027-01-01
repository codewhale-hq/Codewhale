---
section: Fixed
issues: #8062, #8064, #8065
---
Content searches report files skipped because of size, encoding or read errors.
The read tool can inspect ranges in UTF-8 files larger than 16 MiB. Directory
listings and file name searches can continue past their first page and warn
when the results change between pages.
