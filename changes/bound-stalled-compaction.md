---
section: Fixed
prs: #7870
credit: @NieZhuZhu
---
Making room (`/compact` and automatic compaction) no longer waits forever when something it depends on gets stuck, such as a busy provider slot, a locked To-do list or a blocked disk write. After about 30 minutes with no progress at all it stops, keeps your conversation as it was, and says why. Slow models are not cut off while each request is still within its own time limit.
