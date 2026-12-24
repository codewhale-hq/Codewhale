---
section: Fixed
prs: #7948
credit: @ksuvar
---
`grep_files` now matches glob patterns that combine a wildcard prefix with `**`, such as `*foo**/*.rs`, without failing or backtracking excessively.
