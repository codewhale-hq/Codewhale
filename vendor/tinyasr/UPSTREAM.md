# Vendored TinyASR

Source: <https://github.com/dkaraush/tinyasr>, commit
`388ffb2eb7d3ba39d9c6b39272f2d6a47b1dc454`, by Dmytro Karaush and the TinyASR
contributors. License: Apache-2.0 (`LICENSE`). Upstream changed its license from
GPL-3.0-or-later at `ded454fb883c967cbb970a866170ada4b7f85fc9`; the `tinyasr` 0.1.0
package on crates.io predates that change and must not be used.

This directory holds Rust source only. Codewhale uses it for finished recordings
(`Transcription`). No model file is stored here: `codewhale voice setup`
downloads one.

## Changes made by Codewhale

Files we changed say so in their first line. Everything else in `src/` is identical
to upstream.

- Left out: the C API (`ffi.rs`, `include/`), language identification (`lid/`),
  the no-std runtime, the web demo, benchmarks, training code and models.
- `src/lib.rs`: the module list and documentation no longer mention the parts
  left out.
- `src/model.rs` omits the NUL-terminated language code used by the C API.
  `src/kernels.rs` omits the unused LayerNorm kernels and builds GELU only
  for the numerical tests.
- `src/model.rs`: the decoder context starts with a zero row before the blank, as
  in training. Short phrases otherwise often return no text. Diagnosis and diff by
  @ilyakabakov in <https://github.com/dkaraush/tinyasr/issues/165>.
- `src/model.rs`: limits on file size, language count and the per-language joiner
  copies, and no `MAX_SYMBOLS` environment override. These cover the parser items of
  <https://github.com/dkaraush/tinyasr/issues/176> that a Rust caller can reach.
- `src/kernels.rs`: the bias length is asserted before the unsafe kernels read it.
- `src/kernels.rs`: the i8mm two-panel path adds the column offset before it
  subtracts the group start. Upstream's order wraps around in release builds and
  panics in builds with overflow checks; its own `threads_same_bits` test fails there.
- The kernel equivalence test lists the paths supported on the current CPU
  without a mutable vector that triggers a warning on non-ARM hosts.
- `Cargo.toml` is ours. `rustfmt.toml` turns formatting off so the files can be
  compared with upstream.

## Updating

Copy the same files from the new commit, reapply the changes above unless upstream
has them, update the commit here, and check that the pinned model revision in
`crates/engine/src/voice/pack_index.rs` still loads.
