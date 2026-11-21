---
name: init
description: Guided AGENTS.md setup
argument-hint: "[focus]"
disable-model-invocation: true
---
Create or update `AGENTS.md` at the project root.

The goal is a compact instruction file that helps future sessions avoid mistakes and ramp up quickly. Every line should answer: would an agent likely miss this without help? If not, leave it out.

User-provided focus or constraints (honor these): $ARGUMENTS

## How to investigate

Read the highest-value sources first: `README*`, root manifests, workspace config and lockfiles; build, test, lint, format, typecheck and codegen config; CI workflows and pre-commit or task runner config; existing instruction files (`AGENTS.md`, `.cursor/rules/`, `.cursorrules`, `.github/copilot-instructions.md`) and `.plasma/`.

If the architecture is still unclear, read a few representative files that show the real entrypoints, package boundaries and execution flow. Prefer executable sources of truth over prose: when docs conflict with config or scripts, trust the executable source and keep only what you can verify.

## What to extract

- exact developer commands, especially non-obvious ones, and how to run one test, one package or one focused check
- required command order, such as lint, then typecheck, then test
- package boundaries, ownership of major directories, and the real entrypoints
- toolchain quirks: generated code, migrations, codegen, build artifacts, env loading, dev servers, deploy flow
- testing quirks: fixtures, prerequisites, snapshots, required services, flaky or expensive suites
- constraints from existing instruction files worth keeping

## Questions

Ask only what the repository cannot answer, in one short batch with the `question` tool: undocumented team conventions, branch, PR or release expectations, known but unwritten setup prerequisites.

## Writing rules

Include only high-signal, repository-specific guidance: commands an agent would otherwise guess wrong, architecture that file names do not reveal, conventions that differ from defaults, setup and environment gotchas, and pointers to instruction sources that matter. Leave out generic advice, tutorials, exhaustive file trees, obvious language conventions and anything you could not verify. When in doubt, omit.

Prefer short sections and bullets; a simple repository gets a simple file. If `AGENTS.md` exists, improve it in place: keep verified guidance, drop stale or fluffy claims, and reconcile it with the current code.
