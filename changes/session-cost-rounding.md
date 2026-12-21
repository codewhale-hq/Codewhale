---
section: Fixed
issues: #7886
prs: #7887
credit: @lisniuse
---
Saving a resumed session through the Runtime API no longer fails with a server error when the same request costs add up to a very slightly different total in a different order. The same rounding no longer blocks later cost updates after a large request's cost is corrected down.
