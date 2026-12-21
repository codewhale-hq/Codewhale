---
section: Fixed
prs: #7892
credit: @NieZhuZhu
---
Importing notes from a Markdown file no longer ends a code block early when it shows another code block inside. Before, lines from such an example could become memory suggestions, and a note that began with triple backticks could hide the notes after it.
