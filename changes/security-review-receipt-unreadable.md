---
section: Security
credit: @l1lk
---
`codewhale review --write-receipt` no longer records a clean result when the model's reply could not be read as a review. The receipt says the findings are unknown, and `--check-receipt` fails until you review again. Findings that follow other text or JSON in a reply are now read instead of lost. Plain-diff receipts from earlier versions do not record whether the reply was readable, so they need one new review.
