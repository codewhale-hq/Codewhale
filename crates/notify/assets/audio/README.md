# Codewhale call

`codewhale-whale-call.wav` is the shared original brand audio candidate from
`codewhale-ops/design/brand/audio/codewhale-whale-call.wav`. It uses original
additive sine synthesis with no third-party samples or recordings. It is a
whale-inspired cue, not a biological recording. Listening approval is pending.

SHA-256: `65783e7d810ca8649f900de9ed46c5d6ab2e3c86431f9300aa9ee5990d1c8aad`.
1.55 seconds, mono PCM16 at 44,100 Hz; peak -13.15 dBFS, no clipped samples.
The notify crate bundles these exact bytes (`include_bytes!` in
`crates/notify/src/audio.rs`). Sound remains opt-in.
