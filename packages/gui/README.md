# @supercode/gui

The Supercode desktop client. This package is a fork of [Monocode](https://github.com/hardbeat920/monocode), imported as a snapshot into this monorepo (see [UPSTREAM.md](UPSTREAM.md) for the pinned commit, the license, and the divergence ledger).

The desktop client is a supported client of this repository, not the reference one: the TUI remains the reference interface (see `AGENTS.md`).

## Status

The import landed with upstream's own agent surface intact. Replacing it with the Supercode agent surface — sessions, providers and models from the Supercode server through `@supercode/client` — is follow-up work (`docs/plans/2026-10-16-001-feat-supercode-gui-monocode-fork-plan.md`, units U2-U5, six of them). Until then the package still drives Monocode's CLI harnesses (`claude`, `codex`, and the providers the trim removes) and still contains the parts the plan removes (`host/`, remote SSH, the extras).

## Working in this package

Run from the repository root first (`bun install` resolves the whole workspace, including this package):

```bash
bun run --cwd packages/gui dev        # Vite dev server for the web half
bun run --cwd packages/gui typecheck  # tsgo --noEmit (never tsc)
bun run --cwd packages/gui test       # Vitest; the full upstream suite is large
bun run --cwd packages/gui build      # vite build
bun run --cwd packages/gui tauri dev  # native shell (needs a Rust toolchain)
```

The native half (`src-tauri/`, `Cargo.toml`) is built by Cargo/Tauri and sits outside the Bun and turbo pipelines: `bun install` does not own it, `bun turbo typecheck`/`test` do not reach it.

## Boundaries

This package is client code: it may depend on `@supercode/schema`, `@supercode/protocol` and `@supercode/client`, and never on `@supercode/core`, `@supercode/server` or `@supercode/cli`. `test/import-boundaries.test.ts` enforces this.

The `test` script runs Vitest rather than `bun test`, a deliberate deviation from this repository's other packages so the upstream suite (484 test files) stays runnable; it is recorded in the ledger.
