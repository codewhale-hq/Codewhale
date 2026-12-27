---
section: Added
---
A complete, dated copy of the public model catalog is now compiled into
Codewhale. On first run without a saved list, or when a saved list is older than
this built-in copy, the full public model list seeds the pickers immediately
without waiting for the network; a newer saved or downloaded list still wins,
and `CODEWHALE_MODELS_DEV_URL` / `CODEWHALE_MODELS_DEV_PATH` overrides keep
their own source and cache. The built-in copy shows its actual fetch date and is
reported as a bundled snapshot, never as live, and turns stale after the usual
TTL. Maintainers refresh and validate it before a release build with
`python3 scripts/refresh-public-catalog.py`, which downloads the catalog,
rejects incomplete lists and writes the compressed asset plus its ETag,
timestamps, source URL and checksum.
