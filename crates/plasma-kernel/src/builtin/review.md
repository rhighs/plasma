---
name: review
description: Review changes; defaults to uncommitted changes
argument-hint: "[commit|branch|pr]"
disable-model-invocation: true
---
Review code changes and give actionable feedback.

Input: $ARGUMENTS

## What to review

- No input: every uncommitted change. Run `git diff`, `git diff --cached` and `git status --short`, and read untracked files whole.
- A commit hash: run `git show <hash>`.
- A branch name: run `git diff <branch>...HEAD`.
- A PR URL or number: run `gh pr view <pr>` and `gh pr diff <pr>`.

## Context

A diff alone is not enough. Read each changed file whole to understand its control flow, error handling and patterns, and check the project's instruction files (AGENTS.md, CONVENTIONS.md, .editorconfig).

## What to look for

- Bugs first: logic errors, off-by-one mistakes, wrong or missing guards, unhandled edge cases (empty input, errors, races), security issues, swallowed or mishandled errors.
- Fit: does the change follow the codebase's existing patterns and abstractions? Is nesting deeper than it needs to be?
- Performance, only when clearly problematic: unbounded quadratic work, N+1 queries, blocking I/O on hot paths.
- Behaviour changes, especially unintended ones.

## Before you flag something

Be certain. Review only the changed code. Investigate instead of guessing, and describe the realistic scenario in which a problem occurs. Do not be a zealot about style: flag a convention only when the code actually violates it. If you cannot verify something, say you are not sure rather than calling it a bug.

## Output

State each issue directly with why it is one, its severity without overstating it, and the inputs or environments it needs. Keep the tone matter-of-fact, skip praise, and write so a reader understands each point at a glance.
