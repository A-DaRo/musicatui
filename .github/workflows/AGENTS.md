## CI

`ci.yml` has two jobs:

- `cargo`: `cargo fmt --all -- --check`, `cargo clippy --locked -- -D warnings` and
  `cargo test --locked` on the default features, on `ubuntu-latest`.
- `nix`: `nix flake check`, which builds the package and runs the test suite in the
  Nix sandbox (`checks.tests` in `flake.nix`).

Both pass `--locked` (Nix always does), so regenerate `Cargo.lock` in the same commit as any
`Cargo.toml` edit. Actions are pinned to commit SHAs; `dependabot.yml` proposes updates.
