export const meta = {
  name: "rust-tui-build",
  description: "Implement the Rust TUI rewrite plan unit by unit, with tests, commits and a final review.",
  phases: [
    { title: "Baseline" },
    { title: "U1 extraction" },
    { title: "U2 protocol" },
    { title: "U3 core" },
    { title: "U4 transcript" },
    { title: "U5 composer" },
    { title: "U6 server parity" },
    { title: "U7 workflow UI" },
    { title: "U8 hardening" },
    { title: "U9 release gates" },
    { title: "Verification" },
    { title: "Review" },
  ],
}

const common =
  "You are implementing a plan in the Git worktree /Users/rhighs/repos/plasma-wt-rust-tui, branch rust-tui.\n\nRead AGENTS.md first, then the plan at docs/plans/2026-10-23-001-refactor-rust-tui-plan.md and the origin at docs/brainstorms/2026-10-23-rust-tui-requirements.md.\n\nRules:\n- Work only in this worktree. Do not touch /Users/rhighs/repos/plasma (the main checkout).\n- Implement exactly the unit named below. Do not start later units or refactor unrelated code.\n- Follow the plan's Key Technical Decisions. The plan wins on HOW; the origin wins on WHAT.\n- Write real code and real tests. Never stub a test, delete a failing test, or claim a command passed without running it.\n- Run focused commands from the right directories: tests from package dirs, cargo from the repo root.\n- If a command fails, fix the cause. If you cannot finish, stop and report precisely what is unfinished. Do not commit a broken tree.\n- When the unit's tests pass, commit everything with a conventional message and no AI attribution. No co-author lines.\n- Report: files changed, commands run and results, commit hash, anything still open."

function unitPrompt(id, title, body, extra = "") {
  return [common, "", "## Unit " + id + " — " + title, "", body, "", extra].join("\n")
}

export default async (ctx) => {
  ctx.phase("Baseline")
  await ctx.task({
    id: "baseline",
    title: "Baseline: tools, docs commit, dependencies",
    model: "standard",
    timeout: 900000,
    prompt:
      'You are preparing the worktree /Users/rhighs/repos/plasma-wt-rust-tui on branch rust-tui for a large Rust TUI rewrite.\n\nRead AGENTS.md and skim docs/plans/2026-10-23-001-refactor-rust-tui-plan.md.\n\nDo exactly this:\n1. Report the output of bun --version, cargo --version, rustc --version, and git status -sb.\n2. Commit the planning artifacts and this workflow script first so they survive the rewrite. If the last commit is already the docs commit, skip this step:\n   git add docs/brainstorms/2026-10-23-rust-tui-requirements.md docs/brainstorms/assets/2026-10-23-console.html docs/brainstorms/assets/2026-10-23-console.png docs/plans/2026-10-23-001-refactor-rust-tui-plan.md .plasma/workflows/rust-tui-build.ts\n   then git commit -m "docs: add rust tui requirements and plan".\n3. Run bun install and report whether it succeeds. Do not commit node_modules or lockfile churn unless bun.lock actually changed.\n4. Do not change source code.\n\nReport concisely. If a tool is missing, stop and say exactly what is missing.',
  })

  ctx.phase("U1 extraction")
  await ctx.task({
    id: "u1",
    title: "U1: extract shared modules, add the Rust workspace, delete the TS TUI",
    model: "strong",
    timeout: 3600000,
    prompt: unitPrompt(
      "U1",
      "U1: extract shared modules, add the Rust workspace, delete the TS TUI",
      "The working tree may already contain partial U1 work from an interrupted run. Inspect it first, keep what is correct, and complete what is missing rather than reverting. Implement U1 from the plan. This is destructive and intentional.\n\nRequired outcomes:\n- Move the non-rendering modules the CLI imports into surviving places exactly as U1 lists: config schema/keybinds/v1 into packages/cli/src/config, reload types into packages/cli/src/reload-state.ts, form and tool-display into packages/cli/src, plugin discovery into @plasma/plugin, config-directories into @plasma/util.\n- Update every import in packages/cli (default command, config, self-reload, auth form, plugin list, run and noninteractive) and remove the @plasma/tui dependency and turbo entry.\n- Add packages/cli/src/tui-process.ts: resolve the Rust binary from PLASMA_TUI_BIN, then a package-relative release path, then an explicit dev opt-in; never the current directory target. Hand endpoint, password and registration-file path over stdin, not argv or the environment; keep exit code 75 for reload and write the reload state file path through PLASMA_TUI_RELOAD_STATE.\n- Delete packages/tui, packages/merman, packages/plugin/src/tui, packages/cli/dev/vite.ts, packages/cli/dev/host.d.ts and packages/cli/dev/tui.ts. Remove their exports and dependencies.\n- Create the Cargo workspace at the repo root with crates/plasma-tui-protocol, crates/plasma-tui-core and crates/plasma-tui. The tui crate is a stub binary that prints one clear message and exits non-zero. Pin the toolchain and add the deny lints from the plan.\n- Add .github/workflows/rust-tui.yml with fmt, clippy, test and bun run --cwd packages/protocol check:generated. Add a keybind manifest generated from the definitions and a test that the manifest matches.\n- Keep plasma run and every non-TUI command working with no behaviour change.\n\nVerify: bun install, bun run typecheck, cargo test --workspace, and a manual check that plasma without the Rust binary prints one clear message. Then commit with a conventional message such as refactor(tui): replace the typescript renderer with a rust workspace.",
      "Do not implement Rust behaviour beyond the stub. U2 starts the protocol crate.",
    ),
  })

  ctx.phase("U2 protocol")
  await ctx.task({
    id: "u2",
    title: "U2: protocol client crate",
    model: "strong",
    timeout: 2700000,
    prompt: unitPrompt(
      "U2",
      "U2: protocol client crate",
      "Implement U2 from the plan.\n\nRequired outcomes:\n- Serde types only for the operations the TUI uses: server info, config, location, session info and messages, permissions, forms, commands, models, agents, tasks, workflows, VCS status.\n- HTTP client with Basic auth (username plasma), exact location[directory] deepObject encoding, https required for non-loopback endpoints unless explicitly allowed, and typed errors (unauthorized, not found, conflict, retryable).\n- SSE client for GET /api/event: parse data frames, ignore comments and heartbeat, 16 MiB cap, require server.connected first, expose connection state, re-read the registration file before reconnect.\n- A committed operation table and a contract test that reads ../../packages/protocol/openapi.json from the crate and fails when an operation, method, path or required field used by the client disappears.\n- Fixtures for types and SSE, including multi-line data, comments, retry, split frames, incomplete frames and oversized frames.\n\nVerify with cargo test -p plasma-tui-protocol and cargo clippy -p plasma-tui-protocol --all-targets -- -D warnings. Commit with a conventional message such as feat(tui): add the protocol client.",
      "",
    ),
  })

  ctx.phase("U3 core")
  await ctx.task({
    id: "u3",
    title: "U3: core state and event reducer",
    model: "strong",
    timeout: 2700000,
    prompt: unitPrompt(
      "U3",
      "U3: core state and event reducer",
      "Implement U3 from the plan.\n\nRequired outcomes:\n- AppState as a struct of structs (connection, location, sessions, active session, transcript, composer, overlays, requests, workflow), Msg, update() -> Vec<Effect>, and one writer.\n- Reduce the actual streaming event families: session.text.*, session.reasoning.*, session.tool.*, session.step.*, session.execution.*, session.usage.updated, session.retry.scheduled, plus permission/form/task/workflow/location/config/server.connected. Unknown events are ignored.\n- 200-message window, 20-message pages, held ranges, optimistic prompt admission with rejection that preserves text and shows retry.\n- Reconnect: freeze timers, clear the live line, append one notice, refetch active session, permissions, forms, tasks and current workflow, then resume.\n- Workflow projection: steps to phases/agents joined with tasks by taskID; status precedence; attempt from the step; usage joined from the child session.\n- Stable block IDs from (messageID, partIndex); tool runs grouped by adjacency; reasoning as its own block.\n- Fixture replays under testdata/events with deterministic state and no I/O, clock or random calls in update.\n\nVerify with cargo test -p plasma-tui-core and clippy. Commit with a conventional message such as feat(tui): add the core state reducer.",
      "",
    ),
  })

  ctx.phase("U4 transcript")
  await ctx.task({
    id: "u4",
    title: "U4: transcript rendering and the inline runtime",
    model: "strong",
    timeout: 3600000,
    prompt: unitPrompt(
      "U4",
      "U4: transcript rendering and the inline runtime",
      "Implement U4 from the plan.\n\nRequired outcomes:\n- A runnable binary: terminal lifecycle with Viewport::Inline, bracketed paste, no mouse, keyboard protocol probe before input, restore on panic and signals.\n- Commit eligibility: only finished blocks with no pending interactive affordance are written with insert_before. The open turn, newest tool run and pending requests stay in the viewport. Committed rows are read-only; run detail opens from source in an overlay.\n- No scroll detection and no commit pause: native scrollback preserves the reader position. A pending request rings the bell and sets a title marker.\n- Sanitise every untrusted string before it enters a cell: strip C0/C1 except newline/tab, OSC/DCS/APC/PM, and SGR the renderer did not emit. Fixtures for OSC 52, OSC 8 and ESC[201~.\n- Grapheme-safe wrapping with unicode-width and unicode-segmentation; code blocks not wrapped; horizontal overflow marker.\n- Markdown stable prefix plus open tail, table holdback, syntect highlighting only for visible blocks, cached by (block, width, theme, rev).\n- Compact tool runs, dim italic reasoning at column zero, inline subagent blocks; enter opens the newest child; an agents overlay lists every child.\n- Console theme with truecolor/256/16/mono and blocks/ASCII tiers, fixed emoji inventory at 2 cells, no spinner anywhere.\n- Live line, prompt, status line; segment drop order below 60 columns (not at 60).\n\nVerify with cargo test -p plasma-tui and clippy. Commit with a conventional message such as feat(tui): render the transcript inline.",
      "",
    ),
  })

  ctx.phase("U5 composer")
  await ctx.task({
    id: "u5",
    title: "U5: composer, overlays and session surfaces",
    model: "strong",
    timeout: 2700000,
    prompt: unitPrompt(
      "U5",
      "U5: composer, overlays and session surfaces",
      "Implement U5 from the plan.\n\nRequired outcomes:\n- Multiline editor with cursor, selection, history, paste (strip paste terminator and controls, normalise CR, cap size), shell mode and per-session drafts.\n- Slash and @ popups; unknown slash commands marked.\n- Overlay stack with only the top receiving input; key precedence popup -> request zone -> running turn -> draft clear.\n- Reserved request zone at the top of the viewport for permissions/forms: max six rows, scrolls, commits a one-line record only after an answer/deny/cancel; bell and title marker.\n- Session switcher with state, cost and last activity; switching clears scrollback, emits the last 50 messages plus the last turn with an omission line; hidden sessions keep streaming; drafts survive.\n- Child sessions inline behind a breadcrumb; escape re-emits the parent.\n- Model picker, help, command palette, agents and workflow list overlays, each with zero-row, no-match, loading and error states at fixed height.\n- Real permission flow; auto-accept has no path. Rejected prompts render with text, reason and retry.\n\nVerify with cargo test -p plasma-tui-core -p plasma-tui and clippy. Commit with a conventional message such as feat(tui): add the composer and session surfaces.",
      "",
    ),
  })

  ctx.phase("U6 server parity")
  await ctx.task({
    id: "u6",
    title: "U6: server parity additions",
    model: "strong",
    timeout: 3600000,
    prompt: unitPrompt(
      "U6",
      "U6: server parity additions",
      "Implement U6 from the plan.\n\nRequired outcomes:\n- Task.Info gains usage (joined from the child session), attempt (derived from the workflow step for workflow tasks), stalled and waitingUntil (runtime-only, cleared by restart). No database migration.\n- Workflow.Run gains projection { agents, tokens, projectedTokens } refreshed on step updates.\n- POST /api/task/:taskID/restart: for workflow tasks delegate to the workflow engine (cancel the step job, re-arm the wait, bump the step attempt, re-ask permissions); for plain subagent tasks cancel and start one new attempt. Siblings keep running. Settled tasks return 409.\n- Stall detection observes events, excludes tasks with a pending permission/form and tasks on a provider wait. Auto-restart only worktree-isolated tasks; non-isolated tasks are marked stalled and wait for the operator.\n- Retry-After sets waitingUntil; plain errors do not fabricate a wait.\n- Regenerate OpenAPI and clients: bun run generate from packages/protocol and packages/client per AGENTS.md. Commit generated files.\n\nVerify with the schema/server/core tests for tasks and workflows, bun run --cwd packages/protocol check:generated, bun run --cwd packages/client check:generated, and clippy. Commit with a conventional message such as feat(orchestration): expose task usage and restart.",
      "",
    ),
  })

  ctx.phase("U7 workflow UI")
  await ctx.task({
    id: "u7",
    title: "U7: workflow parity in the client",
    model: "strong",
    timeout: 2700000,
    prompt: unitPrompt(
      "U7",
      "U7: workflow parity in the client",
      "Implement U7 from the plan.\n\nRequired outcomes:\n- Live line above the input rule: name, phase, agents, measured bar, elapsed, cost; large-run warning replaces elapsed at threshold.\n- /workflows list across sessions; x stops from the list.\n- Progress view with phases and counts, drill into phase then agent, detail with prompt, recent calls, result and the child task list, f cycles status filters.\n- Keys select/drill/scroll/pause/stop/restart/save/back with the reference meanings, rebindable.\n- Save dialog project/personal; symlink target errors visibly.\n- Launch approval with phases, raw script, once/always/deny. Always writes project -> workflow -> script digest to the Rust-owned state.json at 0600; an edited script re-asks; approvals overlay lists and revokes.\n- Stalled agents show attempt N (stalled); waiting runs show the resume time; per-agent tokens appear as they settle.\n- Phase colour is a structural ramp only here; state keeps the five semantic hues. Selected rows use a margin marker plus bold.\n- Narrow widths drop time, then state, then agents before wrapping; agent detail stacks.\n\nVerify with cargo test -p plasma-tui-core -p plasma-tui and clippy, plus 60/80 column snapshots. Commit with a conventional message such as feat(tui): add workflow parity.",
      "",
    ),
  })

  ctx.phase("U8 hardening")
  await ctx.task({
    id: "u8",
    title: "U8: terminal capabilities, config and logging",
    model: "strong",
    timeout: 2700000,
    prompt: unitPrompt(
      "U8",
      "U8: terminal capabilities, config and logging",
      "Implement U8 from the plan.\n\nRequired outcomes:\n- Colour tier detection (truecolor/256/16/mono) with env precedence, NO_COLOR keeps attributes, TERM=dumb refuses with a plain message.\n- Glyph tier, emoji inventory, ASCII fallback, width corrections ported from packages/tui/src/util/string-width.ts.\n- Kitty keyboard probe before input, bracketed paste, OSC 52 clipboard with honest confirmation, focus events.\n- cli.json is read-only in Rust: keybinds with retired-id tombstones, theme name mapped to Console, session/model preferences, unknown keys ignored. All writes go to the Rust-owned state.json at 0600.\n- Logging: owner-only file, Authorization and secret-shaped strings redacted, size cap with rotation, transcript bodies off by default, crash message names the log path.\n- Version handshake; a mismatch prints both versions and exits non-zero.\n- Binary discovery order fixed in U1; the client proves itself with --version before use.\n\nVerify with cargo test -p plasma-tui and clippy, plus tier/config/logging fixtures. Commit with a conventional message such as feat(tui): harden terminals and config.",
      "",
    ),
  })

  ctx.phase("U9 release gates")
  await ctx.task({
    id: "u9",
    title: "U9: performance, documentation and release gates",
    model: "strong",
    timeout: 3600000,
    prompt: unitPrompt(
      "U9",
      "U9: performance, documentation and release gates",
      "Implement U9 from the plan.\n\nRequired outcomes:\n- Replay harness: recorded streams at 200 deltas/s into a 10k-line transcript; assert frame p99, RSS and queue bounds. Report measured numbers honestly; do not invent them.\n- CI: Rust fmt/clippy/test, OpenAPI drift, contract test, PTY smoke.\n- PTY smoke: launch, stream, approve, interrupt, quit, terminal restore. Screenshot script uses the same harness.\n- Docs: rewrite README interface/quickstart/settings/themes/benchmarks/workflows, AGENTS.md layout, docs/architecture.md, docs/tui-interfaces.md (new chapter), docs/cheatsheet.md from the manifest, docs/settings.md, docs/themes.md, docs/benchmarks.md, docs/workflows.md, packages/gui/README.md. Remove all claims that the TUI is TypeScript or that packages/tui exists.\n- Replace docs/screenshots with shots from the Rust binary; keep one ASCII and one 60-column shot.\n- Packaging notes for two binaries and PLASMA_TUI_BIN.\n\nVerify with cargo test --workspace, cargo clippy --workspace --all-targets -- -D warnings, bun run check (root), and the PTY smoke if it can run headless. Commit with a conventional message such as chore(tui): add release gates and rewrite docs.",
      "",
    ),
  })

  ctx.phase("Verification")
  await ctx.task({
    id: "verify",
    title: "Verify and repair the full tree",
    model: "strong",
    timeout: 3600000,
    prompt:
      "Work in /Users/rhighs/repos/plasma-wt-rust-tui on branch rust-tui.\n\nThe nine units are implemented. Your job is verification and repair only; do not add features.\n\n1. Run cargo test --workspace.\n2. Run cargo clippy --workspace --all-targets -- -D warnings.\n3. Run cargo fmt --all --check.\n4. Run bun run check from the repo root.\n5. Run the PTY smoke script if it exists and can run headless.\n6. Inspect git log --oneline main..HEAD and git status.\n7. Fix only what is necessary to make the gates pass. Keep changes inside the plan scope. Commit fixes with a conventional message such as fix(tui): repair verification failures.\n\nReport the exact command results, remaining failures (if any), commit hashes, and anything the operator must do manually. Do not claim a pass you did not observe.",
  })

  ctx.phase("Review")
  const review = await ctx.task({
    id: "review",
    title: "Independent review of the rewrite",
    model: "strong",
    timeout: 1800000,
    prompt:
      "Review the completed Rust TUI rewrite in /Users/rhighs/repos/plasma-wt-rust-tui on branch rust-tui.\n\nRead the plan docs/plans/2026-10-23-001-refactor-rust-tui-plan.md, the origin docs/brainstorms/2026-10-23-rust-tui-requirements.md, AGENTS.md, and the diff git diff main...HEAD.\n\nLook for correctness, security, terminal-behaviour and scope problems that would block daily use. Prioritise: destructive deletion mistakes, credential handling, untrusted text sanitisation, inline scrollback interaction loss, workflow restart side effects, and tests that do not actually prove the behaviour.\n\nReport P0/P1 findings only, each with file:line and a concrete failure scenario. Do not edit files. If there are no blocking findings, say so explicitly.",
  })

  return {
    summary: "Rust TUI rewrite implemented in units U1-U9, verified, and reviewed.",
    review,
    branch: "rust-tui",
    worktree: "/Users/rhighs/repos/plasma-wt-rust-tui",
  }
}
