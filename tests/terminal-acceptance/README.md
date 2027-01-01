# Terminal acceptance suite

These cases start the real `codewhale` binary in a pseudo-terminal, send it the
bytes a terminal would send, and check what a person would see. They reuse the
PTY harness in [`crates/tui/tests/support/qa_harness`](../../crates/tui/tests/support/qa_harness/README.md).
The crate depends on no Codewhale crate, so it builds in seconds and can check
any build of the program.

## Run it

```sh
python3 scripts/e2e/terminal-acceptance.py fast --bin target/debug/codewhale
python3 scripts/e2e/terminal-acceptance.py extended --bin target/debug/codewhale
```

`fast` takes a couple of minutes and runs on the first Linux CI shard against the archived executable. `extended` covers every
size, language and theme, long conversations, thousands of saved sessions and
the whole completion tree, and runs on the Linux x64 binary before staging in the manual nightly workflow.

Add words after the options to run only matching cases, for example
`fast --bin PATH trust::`. `--results FILE` writes one result per case as JSON,
so two builds can be compared. `--diagnostics DIR` keeps the raw terminal
output, the final screen and the runtime log of a failed wait.

Both targets set `test = false`, so `cargo test --workspace` and nextest never
build or run them. Only the commands above do. The binary must be named with
`--bin` or `QA_TUI_BIN`; without one the runner stops before it builds anything.

## What a case gets

- `Sandbox` is a temporary HOME, a project folder inside it and a fixture model
  provider on loopback. `Sandbox::new()` leaves the folder untrusted.
- The environment is cleared. No case can read the real HOME, use a credential
  or reach a provider.
- `App` drives the terminal: keys, bracketed paste, SGR mouse, focus, resize.
- The process group and the temporary HOME are removed when a case ends, also
  when it fails.

A prompt tells the fixture provider what to do: `fixture:answer WORD` replies
`fixture answer WORD`, `fixture:stream N` streams N lines, `fixture:gate` waits
for `open_gate()`, `fixture:write FILE` calls the write tool and
`fixture:conflict` starts two agents that claim the same folder.

## Write a case

Wait for a condition with `expect`, `expect_text` or `expect_gone`. Check what a
person needs to see, not exact wording or positions, so a copy change does not
break the suite. Read what the program sent with `sandbox.provider` when the
screen cannot show the difference, such as a deleted emoji.
