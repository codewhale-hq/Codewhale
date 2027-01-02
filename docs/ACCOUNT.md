# Sign in to a Codewhale account

> 阅读简体中文版：[zh_hans/ACCOUNT.md](zh_hans/ACCOUNT.md)

You do not need an account to use Codewhale. Local use with your own provider
key or a local model works signed out; see [Providers](PROVIDERS.md). An
account adds things that live outside one machine: cloud computers, account
conversations, named agents, connectors, saved provider keys and machine tokens
for CI.
Which of these your account has depends on the account and the deployed
service.

## Sign in

0.10.6 restores terminal sign-in for existing accounts. On
0.10.5, sign in from Settings > Account in Codewhale Desktop instead.

Desktop and the terminal share a session on the same computer when the
profile and service match. The terminal uses `--profile` first, then
`CODEWHALE_PROFILE`, then the legacy `DEEPSEEK_PROFILE`, then `default`.
Signing out on either surface signs out that profile on both.

In the terminal UI:

```text
/login
```

From the shell:

```sh
codewhale login
```

Both open a browser page where you approve the sign-in. `codewhale login
--no-open` prints the address instead of opening a browser, for a remote
shell. The command waits up to 10 minutes; change that with
`--timeout-seconds`. In the terminal UI you can cancel the wait.

Signing in keeps your selected model. Use `/connect` to add a model.
If you run `codewhale login` in an interactive terminal, you may also see
[cloud key choices](#keys-for-cloud-computers). Press Enter to skip this step.
Signing in alone never uploads a model key.

Check who you are signed in as:

```sh
codewhale account status
```

## Sign out

```text
/logout
```

```sh
codewhale logout
```

Sign-out removes the account session for the current `--profile` and revokes
it with the service when the service is reachable. Your local model
connections, settings and conversations stay.

`codewhale logout --all` is different: it removes every saved provider key,
provider sign-in and account session on this machine. It asks first; `--yes`
skips the question and is required when the command is not run from a
terminal.

## Use your connectors here

Account connectors need an enrolled device and a separate approval for the
exact project configuration. Each action also asks for your approval. Turning
off the account connector with `codewhale mcp disable codewhale-account` stops
future calls on this computer. Enabling it again preserves the enrollment and
project checks. See
[Connectors on your Codewhale account](MCP.md#connectors-on-your-codewhale-account).

## What stays on this machine

| Item | Where it is |
| --- | --- |
| Account session | The private Codewhale secrets file (mode `0600`), scoped to the profile and the account service address. It is not written to `config.toml` and does not use the operating-system keychain. |
| Provider keys you set locally | Your local configuration and secret store. Sign-in never uploads them. |
| Conversations, memory | Local. The service stores conversations you start on a cloud computer. If you turn on [Remote Control](RUNTIME_API.md#remote-control-for-one-conversation) for a local conversation, the service also stores its recent messages, including some from before you turned it on, and the new messages and replies. Turning it off does not delete them. |
| Settings | Local. Five choices can follow your account if you turn on [settings sync](#settings-sync). |

## Settings sync

> Settings sync requires a compatible account service.
> When the service answers that it is missing or unavailable, the commands below
> say so and change nothing, and Codewhale does not ask about it.

Settings sync is off until you say yes. It can share your theme,
language, default model and provider, pinned models and per-provider model
preferences. Each device resolves automatic choices using its own accounts.
It never sends permission settings, provider keys, browser sign-ins, folder
trust, `.env` values, file paths, provider addresses or headers, or motion and
accessibility settings.

```sh
codewhale account pull --dry-run   # show what your account would change here
codewhale account pull             # bring those choices to this computer
codewhale account push --dry-run   # show what would change in your account
codewhale account push             # save this computer's choices
codewhale account sync on          # keep both in step
codewhale account sync off         # stop
```

`pull`, `push` and `sync on` show the changes and ask first. `--yes` skips
that question, but not the one about a new provider or a different account.
You can also answer the one question Codewhale may ask in the terminal app
after you sign in and finish a request. "Not now" is remembered;
`codewhale account sync on` turns it on later.

Until you answer that question, and while sync is on, a signed-in terminal asks
the account service for your synced settings once each time it opens, and again
after you sign in there. It does not ask after "Not now" or `sync off`. The
check does not renew your sign-in: if that has expired, the check is skipped and
is not tried again until you sign in or open Codewhale again.

While sync is on:

- Changes from your account wait until the next time you start Codewhale. They
  do not change a session that is running. They keep waiting when you start
  Codewhale to continue a saved conversation, with `--resume`, `--continue`,
  `codewhale resume` or the `session_auto_resume` setting. Once they are used,
  they are this computer's settings: a saved conversation you open later from
  inside Codewhale uses them too, as it would after you change them yourself.
- Codewhale sends only what it knows you chose. A default is not sent. Neither
  is a default model you did not pick with "Set startup" in the model
  picker, `/model save-default`, `codewhale model set` or
  `codewhale config set model`, or a theme that was the default in an earlier
  version. Going back to a default here does not change your account.
- To save one of those values anyway, run `codewhale account push` without
  `--yes`. It asks about each one.
- When the same setting changed in both places, both are left alone and
  Codewhale tells you. A value here that Codewhale does not know you chose does
  not count as a change, so your account's choice is used instead.
- A different provider is only offered. Run `codewhale account pull` to accept.
- A model stays on this computer when its provider has a custom address or
  headers here. Your account's theme is not used over your own
  `background_color`, and theme files are not sent.
- If the settings file cannot be read, nothing is synced.
- `codewhale account sync off` also stops a pull, a push or a check that is
  still going. A save that was already sent cannot be taken back.

A settings file belongs to one account. After you sign in to another account,
nothing is synced until you see the changes and agree. The record of this is
`settings.sync.json`, next to `settings.toml`; it holds the last synced
choices, the last default model you picked and a hash of the account ID, not
the ID. If that file is damaged, `codewhale account sync off` replaces it, and
the next pull or push asks before it uses the account you are signed in to.

Settings sync needs your own sign-in on the standard Codewhale service. It does
not run with `CODEWHALE_API_KEY`, another service address or a device sign-in.

## Keys for cloud computers

When your account supports this feature, run `codewhale login` to choose
which saved API keys or plan keys your cloud computers can use. Check the
destination account, enter the numbers you want separated by commas, then
type `save` to confirm. Browser sign-ins and environment variables stay
on your device. Check the confirmation for each key.

To stop sharing a key, run `codewhale login` again. Choose `remove`, select
the key and confirm. **A running computer can still have a copy in memory.**
For each running computer with a connected conversation, use that conversation
ID and the built-in provider ID shown after removal. For example, both Step billing routes use `stepfun`.

```sh
codewhale dispatch --thread CONVERSATION_ID --clear-key stepfun
```

This clears the current provider key for **every session on that computer**,
including a replacement entered manually for the same provider ID. It leaves other computers
and saved account keys alone. To stop compute, [pause the computer](CLOUD_DISPATCH.md).
To invalidate the original key everywhere, revoke it with the provider.

## Provider keys saved in the account

The commands below manage a separate set of keys. They do not list or
remove the cloud computer connections saved during `codewhale login`.

An account that supports saved provider keys can hold a key so that cloud
conversations can use it. These are keys Codewhale presents to a model
provider.

```sh
codewhale account keys list
codewhale account keys set deepseek --api-key-stdin
codewhale account keys set deepseek --from-local
codewhale account keys remove deepseek
```

- `list` shows which providers are configured. It never prints a key.
- `set` saves a key. `--api-key-stdin` reads it from standard input, so it
  does not appear in your shell history; `--from-local` uploads the key this
  machine already resolves for that provider.
- `remove` deletes the account's copy. It does not change the local copy or
  revoke the key at the provider.

## Machine tokens for CI

A machine token lets a script or CI job act as your account without a browser
sign-in. These are keys a caller presents to Codewhale.

```sh
codewhale account api-keys create --name "ci"
codewhale account api-keys list
codewhale account api-keys revoke TOKEN_ID
```

`create` prints the secret once; store it in your CI secret manager. Limit it
with `--expires-in-days` and one or more `--scope` values (`account:read`,
`agent:run`, `models:infer`; all three when omitted). `list` shows names and
ids, never the secret.

Set the token as `CODEWHALE_API_KEY` in the job. While it is set it is used
instead of the browser session, and `codewhale account whoami` reports the
account it authenticates as. Commands that manage computers, projects, GitHub
access and agents need an interactive sign-in and refuse a machine token.

The GitHub review workflow uses a machine token; see
[GitHub review bot](GITHUB_ACTION.md).

## More account commands

| Command | Use |
| --- | --- |
| `codewhale account computers` | List, create, start, pause and manage cloud computers. See [where they run](CLOUD_DISPATCH.md#create-and-start-a-cloud-computer). |
| `codewhale dispatch`, `codewhale account session` | Start or continue a conversation on a cloud computer. See [Cloud computer dispatch](CLOUD_DISPATCH.md). |
| `codewhale account agents` | Manage named agents and their saved model. |
| `codewhale account projects`, `codewhale account github` | List projects and the GitHub repositories the account may use. |

`codewhale cloud ...` is an older spelling of `codewhale account ...` and
still works. Run any command with `--help` for its options.
