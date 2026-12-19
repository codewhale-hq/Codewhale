---
section: Fixed
issues: #7432
---
With the default skill listing budget, the skills catalogue now keeps a shortened description for every skill instead of falling back to names only when many skills are installed (up to the 40,000-character ceiling). An explicit `[skills] listing_budget_fraction` is still honored exactly.
