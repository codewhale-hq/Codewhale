---
section: Added
---
The Runtime API's plugin trust, enable, disable, recover, revoke, update and
uninstall calls accept the content hash and state generation the caller
reviewed. A plugin that changed or was replaced is left alone and the call
returns `409 Conflict` (`plugin_changed`). Update and uninstall also refuse a
plugin replaced after it was read, from every client.
