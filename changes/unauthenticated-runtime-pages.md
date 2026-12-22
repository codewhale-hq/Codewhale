---
section: Security
credit: @Root-Shashank
---
A Runtime started with `--insecure-no-auth` no longer accepts requests from other web pages open in your browser, including local development servers on ports 3000, 1420 and 5173. To let one of your own pages connect, list it with `--cors-origin`, or keep authentication on. Command-line tools and scripts are unaffected.
