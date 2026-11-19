# Releasing

Plasma follows [Semantic Versioning](https://semver.org/). Every crate shares the workspace version in `Cargo.toml`, and workspace crates pin each other with `=` so a published set always matches. Before 1.0, a minor bump (`0.2.0` → `0.3.0`) may break things and a patch bump only fixes. Pre-releases use `-rc.N`.

Development builds carry the version automatically: a build of a tagged `vX.Y.Z` commit reports `X.Y.Z`, and any other commit reports `X.Y.Z-dev.<rev-list-count>+<short-sha>` (derived from the repository at build time by `plasma-version`, shared by the `plasma` and `plasma-tui` binaries). No manual bump is needed between releases, and `plasma update` installs the latest development commit this way.

Commits follow `type(scope): summary` (see `AGENTS.md`); `git cliff` turns them into `CHANGELOG.md` using `cliff.toml`.

## Cutting a release

1. Set `version` in `[workspace.package]` and every `version = "=X.Y.Z"` on workspace dependencies to the new version.
2. Regenerate the changelog: `git cliff --tag vX.Y.Z -o CHANGELOG.md`.
3. Run `script/affected test` and `script/affected clippy`, then `cargo package --workspace`.
4. Commit as `chore(release): vX.Y.Z`, tag `vX.Y.Z`, and push `main` and the tag.
5. Publish in dependency order with the token from 1Password:

   ```sh
   CARGO_REGISTRY_TOKEN="$(op read 'op://Superaligned Team/crates.io publishing token/credential')" \
     cargo publish --workspace
   ```

6. Reinstall locally with `./install.sh`.

## Installing from crates.io

`plasma` runs the terminal UI as a separate `plasma-tui` binary next to it, so install both:

```sh
cargo install plasma-cli plasma-tui
```
