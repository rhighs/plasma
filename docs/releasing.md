# Releasing

Plasma follows [Semantic Versioning](https://semver.org/). All crates share the workspace version in `Cargo.toml` and pin internal dependencies with `=` so every published crate stays locked to the same release. While below `1.0`, minor bumps (`0.2.0` to `0.3.0`) may include breaking changes and patch bumps contain fixes. Pre-releases append `-rc.N`.

Build versions derive automatically from git via `crates/plasma-cli/build.rs`: tagged `vX.Y.Z` commits report `X.Y.Z`, and untagged commits report `X.Y.Z-dev.<commit-count>+<short-sha>`. Nothing needs a manual version bump between releases.

Commit titles use `type(scope): summary` (see [AGENTS.md](../AGENTS.md)), and `git cliff` generates `CHANGELOG.md` from `cliff.toml`.

## Release checklist

1. Update `[workspace.package].version` in the root `Cargo.toml` and all exact internal dependency pins (`version = "=X.Y.Z"`) in `crates/*/Cargo.toml`. A crate's dev-dependency on itself stays path-only, since its new version is not on crates.io yet.
2. Regenerate the changelog: `git cliff --tag vX.Y.Z -o CHANGELOG.md`.
3. Verify tests, lints, comments, and packaging: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `ast-grep scan -c .ast-grep/sgconfig.yml --no-ignore hidden`, and `cargo package --workspace`.
4. Commit with `chore(release): vX.Y.Z`, create tag `vX.Y.Z`, and push both `main` and the tag.
5. Publish workspace crates in dependency order with your crates.io token:

   ```sh
   CARGO_REGISTRY_TOKEN="<your-crates-io-token>" cargo publish --workspace
   ```

6. Refresh your local install with `./install.sh`.

## Installing from crates.io

```sh
cargo install --locked plasma-cli --bin plasma
```
