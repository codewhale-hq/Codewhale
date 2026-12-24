---
section: Changed
issues: #7908
prs: #7947
credit: @NieZhuZhu
---
Long terminal transcripts and live overlays now scroll and stream more smoothly by caching syntax-highlighted code blocks across width changes, invalidating only changed active cells, and rebuilding flattened transcript lines incrementally.
