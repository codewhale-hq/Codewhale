# Sign in to a Codewhale account

> 阅读简体中文版：[zh_hans/ACCOUNT.md](zh_hans/ACCOUNT.md)

You do not need an account to use Codewhale. Local use with your own provider
key or a local model works signed out; see [Providers](PROVIDERS.md). An
account adds things that live outside one machine: cloud computers, account
conversations, named agents, saved provider keys and machine tokens for CI.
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

## What stays on this machine

| Item | Where it is |
| --- | --- |
| Account session | The private Codewhale secrets file (mode `0600`), scoped to the profile and the account service address. It is not written to `config.toml` and does not use the operating-system keychain. |
| Provider keys you set locally | Your local configuration and secret store. Sign-in never uploads them. |
| Conversations, settings, memory | Local, unless you start a conversation on a cloud computer. |

Nothing is copied to the account automatically. `codewhale account push` is
never automatic and currently requires `--dry-run`, which shows what would be
pushed without writing it. `codewhale account pull --dry-run` shows the
account's copy without writing local files; importing it into local settings
is not available yet.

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

## Hand off a Git workspace to the cloud

Use `codewhale account handoff` from a Git checkout to send a task to a
Codewhale Cloud workspace. This requires a signed-in account, a deployment
with workspace handoff enabled, and a model connection the cloud can use.
For an existing repository, connect its GitHub origin as the first repository
in a cloud environment. Use `environments` to find its ID:

```sh
codewhale account handoff environments
codewhale account handoff start local-fix 'Fix the failing build' \
  --environment ENVIRONMENT_ID --provider deepseek --model deepseek-chat \
  --operation-key local-fix-1 --confirm --allow-allocation
codewhale account handoff status local-fix
codewhale account handoff logs local-fix --follow
codewhale account handoff export local-fix --output cloud.patch
codewhale account handoff stop local-fix
```

- Use an existing local thread ID, or choose a stable label such as
  `local-fix`. `start` sends the task you supply; it does not upload your
  conversation, attachments, or untracked files. The branch's current commit
  must be available in GitHub; the CLI does not push.
- `--confirm` approves EU or UK cloud compute, the only place a handoff runs.
  When your account's computers run in the United States, `start` stops before
  sending anything; use [`codewhale dispatch`](CLOUD_DISPATCH.md) instead.
- Omit `--allow-allocation` to refuse starting a new computer; you can still use
  compatible running capacity. Review any tracked diff locally and pass
  `--include-edits` to approve sending it. Patches cannot include paths with Git
  filter attributes such as Git LFS; commit and push those changes first. For a
  Git branch without a first commit, omit `--environment` and use
  `--snapshot --include-edits --allow-allocation` to send staged text files only.
- `status` (also `list`) accepts one or more known local thread IDs; the
  service does not list all handoffs. `resume` is shorthand for `logs --follow`.
  It reattaches without restarting a computer or starting another turn.
  Ctrl-C exits the follower, not the cloud run. Check status after a lost
  start reply; retry with the same operation key and unchanged input. To
  start a new run after a stop or failure, use a new operation key.
- Export before stopping. Export requires a committed source and the same
  local revision and edits you sent; first snapshots cannot be exported.
  The CLI verifies the returned patch and saves it to a new file without
  applying it. Review it before importing any changes.
- Use `preferences set 1.85.1` to keep a supported Rust release ready for the
  account, or add `--project OWNER/REPO` to set it for one repository. Use
  `preferences move-to-project OWNER/REPO` to narrow the existing account
  preference and `preferences clear` (optionally with `--project`) to remove it.

## More account commands

| Command | Use |
| --- | --- |
| `codewhale account computers` | List, create, start, pause and manage cloud computers. See [where they run](CLOUD_DISPATCH.md#create-and-start-a-cloud-computer). |
| `codewhale dispatch`, `codewhale account session` | Start or continue a conversation on a cloud computer. See [Cloud computer dispatch](CLOUD_DISPATCH.md). |
| `codewhale account agents` | Manage named agents and their saved model. |
| `codewhale account projects`, `codewhale account github` | List projects and the GitHub repositories the account may use. |

`codewhale cloud ...` is an older spelling of `codewhale account ...` and
still works. Run any command with `--help` for its options.
