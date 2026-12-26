# Contributing

Code you send is taken under the project's [MIT licence](LICENSE).

- Run `cargo fmt --all`, `cargo clippy --workspace --all-targets` (no warnings) and `cargo test --workspace`.
- Every timeline edit must be an `EditCommand`; add a test in `crates/timeline/tests/editing.rs`.
- No fake functionality: unavailable features are disabled with an explanation, and DEVELOPMENT_STATUS.md
  is updated in the same change.
- Never use floating-point seconds as authoritative time; use `Rational`/frames.
- Keep blocking work off the UI thread.
