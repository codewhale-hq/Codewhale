---
section: Security
credit: @manus-pi, @zachary-satterly
---
Auto-Review now runs a shell command without review only when it recognizes the whole argument list. Options that run other programs, package installers such as `npm install` and `pip install`, `cmake`, `ninja`, programs named by path, commands that change shell variables or settings, and options it does not know go to the reviewer. Ordinary reads, tests, builds and simple workspace writes still run on their own.
