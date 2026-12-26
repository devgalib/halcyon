# Halcyon: open-source Android emulator in Rust

State: `docs/PROGRESS.md`. Choices: `docs/DECISIONS.md`.

## Goals, in priority order
Safety of the PC and data; performance; low RAM and disk; features; looks. Linux first, Windows required.

## Architecture
Workspace crates in `crates/`: `app` (UI), `core` (instances, config), `vm` (backend trait and VM monitors),
`display` (frames, wgpu), `input` (mapping, macros), `images` (Android images), `bench`.
UI and core use only the backend trait, never a specific VM monitor.

## Commands
Always `source scripts/env.sh` first.
- Build: `cargo build --workspace`
- Test: `cargo test --workspace`
- Lint: `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check`

## Rules
- Our code is Rust, Apache-2.0. Each dependency gets a line in `docs/DEPENDENCIES.md`.
- No allocation or blocking work on the per-frame and per-input paths. Measure before optimizing.
- Errors tell the user what happened and what to do.
- Never claim something works without having run it. Mark untested parts as untested.

## Limits
- Never format or wipe a drive, delete or overwrite files we did not create, buy anything, create accounts,
  enter passwords, disable security software or bypass a permission prompt. Log it in `docs/BLOCKERS.md` instead.
- Keep all large files in `.local/`. Check free space before large downloads.
- Web work goes through the user's Chrome; official sources only.
- Commit after each working step. Push, tag and release only when the owner asks. `CONTRIBUTING.md` applies here too.

## Done means
Clean build without warnings, tests pass, the feature was run and seen working, docs updated, committed.
