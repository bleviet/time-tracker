---
trigger: always_on
---

# Rust Rules

- **Toolchain:** pinned in `rust-toolchain.toml`; run `cargo` from the workspace root.
- **Before every commit:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- **Layering:** `tt-core` holds the domain logic and does no I/O; `tt-store`, `tt-os` and `tt-app` do I/O.
- **Errors:** no `unwrap`/`expect` on I/O paths in `tt-app`; release builds abort on panic.
- **Behavior changes:** never edit `tests/golden/expected/`; add an overlay in `tests/golden/expected-rust/` and a row in `tests/golden/DEVIATIONS.md`.
