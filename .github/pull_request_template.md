## Summary

<!-- Briefly explain what this PR changes and why. -->

## Verification Checklist

- [ ] `cargo fmt --check` passes (inside `desktop/`)
- [ ] `cargo clippy --locked --all-targets -- -D warnings` passes
- [ ] `cargo test --locked` passes (including new/updated unit tests for bug fixes or parsers)
- [ ] `cargo check --locked --features demo-capture` passes
- [ ] If `desktop/Cargo.toml` changed: `desktop/Cargo.lock` is synced (`cargo metadata --locked --format-version 1 >/dev/null`) and `panic = "unwind"` is preserved

## RAM, Concurrency & Security Guardrails

- [ ] No `ControlFlow::Poll` or background polling timers introduced
- [ ] Any new visual/optional feature is toggleable in **Settings -> Performance** and drops GPU/memory buffers when minimized to tray
- [ ] Audio mutex lock order (`active` -> `player` -> `fading_out`) is respected
- [ ] No plaintext OAuth tokens/cookies written to disk; all new outbound endpoints (if any) are documented in `PRIVACY.md`
- [ ] New user-visible UI strings are updated across all 6 languages in `desktop/src/i18n/`
