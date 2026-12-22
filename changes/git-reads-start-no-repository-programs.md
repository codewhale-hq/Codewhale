---
section: Security
credit: @zt2misay2, @NarenAdithya14
---
Git reads no longer start programs named in a repository's own settings. If those settings name a Git LFS program, Codewhale reads the repository's LFS files without your LFS filter, so they can show as changed. Git reads that are chained or run in the background ignore your global and system Git settings. Other commands in the same line, such as `git commit`, keep them. Auto-Review refuses a line when it cannot apply this protection to a Git read in it.
