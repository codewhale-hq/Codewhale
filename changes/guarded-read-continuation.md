---
section: Added
prs: #6393
credit: @AdityaVG13
---
When Codewhale reads a long file in parts, each part now names the exact version it came from. If the file changes before the next part is read, the read is refused instead of mixing lines from two versions. A part cut short by the size limit also says how many of the requested lines remain.
