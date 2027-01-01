---
section: Fixed
issues: #8060
---
Image searches keep completed results if a later query fails and show which queries were never sent. DuckDuckGo Images remains the no-key default. Choose paid DeepSeek image lookup separately with `search.image_provider = "deepseek_search"`. Source filters check the page before counting an image. One refused page no longer pushes down every search result from that site.
