---
status: complete
---

# Apply the Superaligned code and engineering guidelines

## Requirements

1. **R1 — shared formatting ownership.** Biome is the repository formatter and
   linter for tracked JavaScript, TypeScript, and JSON sources. Generated client
   output and environment declarations remain excluded because their producers
   own those files.
2. **R2 — one repository gate.** `bun run check` runs formatting/lint, static
   rules, type checks, the supported CLI build, generated-client checks, and the
   workspace test lane in a fixed order.
3. **R3 — reproducible installs.** The repository, local installer, and CI use
   the pinned Bun and Node versions and frozen lockfile installs.
4. **R4 — readable code.** Package changes remove dead scaffolding and
   restatement comments, preserve comments that explain external constraints or
   deliberate tradeoffs, and keep public boundaries and return types explicit.
5. **R5 — honest strictness debt.** The remaining TypeScript strict-profile gaps
   are recorded with a reason and an exit condition rather than silently hidden.

## Decisions

Biome now covers the source tree through the root configuration. The old
`plugins/**` script names remain as compatibility aliases, but they call the
shared Biome commands. The root formatting script no longer invokes Prettier.

Prettier remains a runtime and generation dependency where the application
explicitly invokes its parser or standalone formatter (`packages/gui`, the
protocol/code generator, the core migration formatter, and the user-configured
formatter). Those uses do not own repository-wide formatting and are not
replaced by a broad formatting rewrite.

The gate keeps the repository's existing Oxlint and ast-grep checks, then adds
the client generated-surface check and the existing workspace test lane. The
CLI build is the supported root build; GUI native packaging and provider
recording lanes remain in their dedicated workflows.

## Strict TypeScript debt

The Bun base configuration already enables `strict`, `noUncheckedIndexedAccess`,
`noImplicitOverride`, and `verbatimModuleSyntax`, but several package configs
explicitly disable `noUncheckedIndexedAccess`, and `exactOptionalPropertyTypes`
is not enabled. Focused runs with both flags enabled produce errors across
public option objects, indexed collections, tests, and package boundaries.

The exit condition for R5 is: remove each package-level
`noUncheckedIndexedAccess: false`, enable `exactOptionalPropertyTypes` in the
shared configuration, resolve the resulting diagnostics package by package,
and keep `bun run check` green after each package migration. Until then, the
explicit package overrides are a tracked migration boundary, not an implicit
exception.

## Verification

The canonical command is `bun run check`. Focused package typechecks and tests
may be run from their package directories while iterating, but a skipped gate
step is not reported as green.
