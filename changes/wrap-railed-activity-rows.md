---
section: Fixed
issues: #7813
prs: #7820
credit: @azharpratama
---
Railed transcript rows now wrap under the group rail on narrow terminals instead of clipping to a single line. Wrapped continuation rows keep their rail glyph (and inner rail in calm mode), copy cleanly without losing leading columns, and preserve split clickable links. Successful tool output previews that keep paths intact stay on one line.
