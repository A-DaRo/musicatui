## CI Checks (run before opening a PR)

`ci.yml` is the only workflow that builds the crate. It runs `check`, `test` and
`clippy` on the default features and on the slim set (`--no-default-features
--features tui`), plus a `macos` job that runs `check` and `clippy` with the
macOS feature list.

- Every leg passes `--locked`; the local commands do not. Regenerate
  `Cargo.lock` after any `Cargo.toml` edit or all legs fail at once.
- `cargo test` reproduces the default leg. The slim leg is
  `cargo test --no-default-features --features tui`.
- The `macos` feature list must stay a subset of `default` minus the Linux-only
  parts (`mpris`, the PipeWire `audio-viz`).
