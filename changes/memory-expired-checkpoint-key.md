---
section: Fixed
prs: #7884
credit: @NieZhuZhu
---
A working-state checkpoint that has expired can be saved again under the same key without its old revision. A save that still passes the expired checkpoint's revision is refused as a conflict; save without a revision instead.
