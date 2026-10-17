# Contributing to Supercode GUI

Start with the [GUI setup guide](README.md) and the repository's [AGENTS.md](../../AGENTS.md). Use Bun from the monorepo root and keep the desktop client behind the generated client boundary.

```sh
bun install --frozen-lockfile
bun run --cwd packages/gui tauri dev
```

The frontend lives in `src/app`, `src/features`, `src/integrations/harness`, `src/platform/tauri`, and `src/shared`. Native windows, PTYs, filesystem operations, and desktop storage live in `src-tauri/src`. Supercode sessions execute on the separately running server.

Before pushing, run `bun run check` at the root and `bun run --cwd packages/gui test`. For native changes, run `cargo fmt --all -- --check` and `cargo test --locked` from `packages/gui`. Browser layout checks use `bun run --cwd packages/gui test:browser` after installing the browser dependencies.

Use conventional commit messages, explain the resulting behavior and validation, and keep source provenance in [UPSTREAM.md](UPSTREAM.md). For packaging and release automation, see [releasing](docs/releasing.md).

Be respectful: [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems through the repository's [security process](SECURITY.md).
