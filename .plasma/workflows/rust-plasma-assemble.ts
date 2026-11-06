export const meta = {
  name: "rust-plasma-assemble",
  description:
    "The approved sf:assemble run for the Rust Plasma rewrite: plan, build, four-way review, fix, verify, merge and ship END-1761 to END-1768.",
  phases: [
    { title: "Wave 1: store" },
    { title: "Wave 2: kernel" },
    { title: "Wave 3: tools and providers" },
    { title: "Wave 4: hooks" },
    { title: "Wave 5: orchestration" },
    { title: "Wave 6: server and TUI" },
    { title: "Wave 7: cutover" },
    { title: "Ship" },
  ],
}

const TRACE = "f10ebc59-8fd9-4769-b0cf-d61883363de4"
const INTEGRATION = "/Users/rhighs/repos/supercode-wt-rust-kernel"
const WORKTREES = `${INTEGRATION}/.superflow/worktrees`
const BRANCH = "rust-kernel"
const PLAN = "docs/plans/2026-10-26-001-refactor-rust-plasma-core-plan.md"
const ORIGIN = "docs/brainstorms/2026-10-26-rust-plasma-requirements.md"
const PROFILES = {
  lead: "sha256:f7bc24dd6bcd6bee4291e034b1331a540e5f12691e66e5efa634c0da6ab2ffb9",
  builder: "sha256:926af7bf3ab8ea67c2fdc249b54a616898a7f503038f43efd43923c40c4decf4",
  correctness: "sha256:e060653190878316aef34177a4936390c036766b77043234af6ea125e2ecd599",
  architecture: "sha256:d7147a7e972567055f19d6f8b3f006faf94502c9a13a74b5c5633b2f8391c933",
  standards: "sha256:f79679ecd1dd7f86ed8b9c2b87d72a0590fcf4fa1e6b11bf681ff3da54b93323",
  security: "sha256:b22e47a3fe094c7b6179249fbbcb0d4c700d2460cd21d8515a7b3ac5899c1f0d",
}
const REVIEWERS = [
  { role: "correctness", agent: "ce-correctness-reviewer" },
  { role: "architecture", agent: "ce-architecture-strategist" },
  { role: "standards", agent: "ce-project-standards-reviewer" },
  { role: "security", agent: "ce-security-reviewer" },
]
const CARDS = [
  {
    id: "END-1761",
    slug: "store",
    title: "Durable SQLite store, event log and projections",
    scope: "crates/plasma-store, migrations, replay, projections and the single-writer lock",
    done: "Replay is deterministic; projections rebuild; a second writer is refused; a cursor below retention returns a reset.",
  },
  {
    id: "END-1762",
    slug: "kernel",
    title: "Session kernel: admission, step loop and restart recovery",
    scope: "crates/plasma-kernel: session, turn, step, admission, recovery and hook traits",
    done: "One turn per session; queued prompts; idempotent request IDs; interrupt; restart marks in-flight work interrupted.",
  },
  {
    id: "END-1763",
    slug: "tools",
    title: "Tools, permissions, forms, shell, files, diff and VCS",
    scope: "crates/plasma-tools: read, write, edit, glob, grep, shell, permissions, forms, filesystem, diff and VCS",
    done: "Deny rules win; parallel permission requests are answerable; form cancel is typed; shell timeout kills; paths are scoped.",
  },
  {
    id: "END-1764",
    slug: "providers",
    title: "Providers, streaming, usage and first-run credentials",
    scope:
      "crates/plasma-provider: OpenAI Chat, OpenAI Responses, Anthropic, streaming, catalogue, usage and credentials",
    done: "Both wire shapes produce the same kernel events; usage is counted once; a missing provider returns an actionable error.",
  },
  {
    id: "END-1765",
    slug: "hooks",
    title: "Cells hook chain and native kernel policies",
    scope: "crates/plasma-kernel hooks and policies: compaction, titles, goals, permissions and routing",
    done: "A probe hook observes, rewrites and denies; every non-noop decision is durable; a hook over its deadline is skipped.",
  },
  {
    id: "END-1766",
    slug: "orchestration",
    title: "Agents, tasks, goals and declarative workflows",
    scope: "crates/plasma-kernel: agent, task, goal, workflow and the built-in declarative definition",
    done: "Child permissions are answerable in the child; parent cancel cascades; pause lands at a step boundary; retry re-runs only the failed step.",
  },
  {
    id: "END-1767",
    slug: "server",
    title: "HTTP + SSE server, cursor and TUI rewiring",
    scope: "crates/plasma-server, the protocol client, plasma-tui and plasma-tui-core",
    done: "The TUI runs against the Rust server; reconnect is gap-free at the watermark; the palette equals the surface manifest.",
  },
  {
    id: "END-1768",
    slug: "cutover",
    title: "Delete TypeScript, rewrite install, CI and docs",
    scope: "delete the TypeScript tree and Bun toolchain; rewrite install, CI, README, AGENTS and docs",
    done: "A clean checkout installs with no Bun; no TypeScript remains; the operator completes the acceptance flow.",
  },
]

const cardByID = Object.fromEntries(CARDS.map((card) => [card.id, card]))
const branch = (card) => `run-${TRACE.slice(0, 8)}-${card.slug}`
const worktree = (card) => `${WORKTREES}/${card.id}`
const span = (card, phase, role, round) => `${TRACE}:${card.id}:${phase}:${role}:${round ?? 0}`

const report = (card, phase, role, round) =>
  `Before any work, call Endurance assembly_report with kind="step_started", trace_id="${TRACE}", ticket="${card.id}", span_id="${span(card, phase, role, round)}", parent_span_id="root", payload={role:"${role}",agent:"${role}",model:"current",profile:"${PROFILES[role] ?? ""}",harness:"plasma",phase:"${phase}"${round ? `,round:${round}` : ""}}, idempotency_key="${span(card, phase, role, round)}:start". As your last action, call kind="step_finished" with the same span and idempotency_key="${span(card, phase, role, round)}:finish", adding outcome ("done", "changes_requested", "failed" or "skipped") and findings when you reviewed.`

const rules = `Apply general/rust GEN-RS-001..020, general/code-style and general/engineering-practices. Read ${PLAN} and ${ORIGIN}. Keep docs/v1-surface.md true. Never push, never merge, never touch another card's worktree. Report precisely; never claim a command passed without running it.`

const prepPrompt = (card, prior = "") => `You are the conductor's prep seat for ${card.id}, ${card.title}.
Integration worktree: ${INTEGRATION} on branch ${BRANCH}.
Card worktree: ${worktree(card)} on branch ${branch(card)}.
${prior ? `Resume note: ${prior}\n` : ""}
Do exactly this:
1. If ${worktree(card)} exists, remove it with "git -C ${INTEGRATION} worktree remove --force ${worktree(card)}" and prune. If ${branch(card)} exists, delete it only when it has no unmerged review work; otherwise reuse it.
2. Create the worktree from ${BRANCH}: git -C ${INTEGRATION} worktree add -b ${branch(card)} ${worktree(card)} ${BRANCH}
3. Use the Endurance MCP tools when they are available: ticket_unblock ${card.id} if needed, then ticket_claim ${card.id}. If the MCP tools are unavailable, continue and say so in the note; do not block the card on bookkeeping.
4. ${report(card, "prep", "lead")}
5. Return JSON {ready:true, branch:"${branch(card)}", path:"${worktree(card)}", note:"<anything unusual>"}.
Do not edit source. Do not run the gate.`

const planPrompt = (card, prep) => `You are the squad lead for ${card.id}, ${card.title}.
Worktree: ${prep.path}. Branch: ${prep.branch}.
Read ${PLAN} (unit for ${card.id}) and ${ORIGIN}, plus AGENTS.md and docs/v1-surface.md.
Card scope: ${card.scope}
Acceptance: ${card.done}
${report(card, "plan", "lead")}
Return JSON with: summary (one paragraph), steps (ordered concrete steps), acceptance (checkable checks), files (repo-relative files or directories the card owns), slug (${card.slug}).
Do not implement. Do not edit files. Flag overlapping files or a missing prerequisite in summary.`

const buildPrompt = (card, prep, plan) => `You are the squad builder for ${card.id}, ${card.title}.
Work in ${prep.path} (branch ${prep.branch}). The integration worktree is ${INTEGRATION}; never edit it directly.
Plan:
${JSON.stringify(plan)}
Card scope: ${card.scope}
Acceptance: ${card.done}
${rules}
${report(card, "build", "builder")}
Implement the card in the worktree. Add the tests the plan's unit names. Keep the diff inside the card scope. Run ./script/gate from ${prep.path}. Write the review diff with: git -C ${prep.path} diff ${BRANCH}...HEAD > ${prep.path}/.review.diff
Commit with a conventional message and no AI attribution. Do not push or merge.
Return JSON {blocked, reason, summary, tests, commit}. Set blocked=true and explain if the card cannot be completed; do not commit a broken tree.`

const reviewPrompt = (
  card,
  prep,
  role,
  verdictOnly = false,
) => `You are the ${role} reviewer for ${card.id}, ${card.title}.
Worktree: ${prep.path}. Diff: ${prep.path}/.review.diff.
Card scope: ${card.scope}
Acceptance: ${card.done}
Read the diff, the changed files and the plan. Cite file:line for every finding.
${report(card, verdictOnly ? "recheck" : "review", role)}
Return JSON {verdict:"approve"|"changes", findings:[{severity:"blocker"|"major"|"minor", citation, summary}]}.
${role === "security" ? "Check trust boundaries, auth, secrets, path traversal, command injection and local-server exposure." : role === "standards" ? "Check AGENTS.md, docs/v1-surface.md and the cited guideline rule IDs." : role === "architecture" ? "Check the smallest complete solution and crate/module boundaries." : "Check logic, state transitions, edge cases and intent-versus-implementation."}`

const fixPrompt = (card, prep, findings, round) => `You are the squad builder fixing ${card.id}, ${card.title}.
Worktree: ${prep.path}. Branch: ${prep.branch}.
Review findings:
${JSON.stringify(findings)}
Fix only the blocker and major findings. Keep minor findings only when they are cheap and in scope. Re-run ./script/gate. Refresh the diff: git -C ${prep.path} diff ${BRANCH}...HEAD > ${prep.path}/.review.diff
Commit the fix with a conventional message.
${report(card, "fix", "builder", round)}
Return JSON {fixed, summary, tests, commit}.`

const mergePrompt = (card, prep) => `You are the conductor's merge seat for ${card.id}, ${card.title}.
Worktree: ${prep.path}. Branch: ${prep.branch}. Integration: ${INTEGRATION} on ${BRANCH}.
Do exactly this:
1. Run ./script/gate from ${prep.path}. If it fails, return {merged:false, reason:"gate failed", summary, commit:""}.
2. Merge with: git -C ${INTEGRATION} merge --no-ff ${prep.branch} -m "merge: ${card.id} ${card.title}"
3. Remove the worktree, then delete the branch: git -C ${INTEGRATION} worktree remove --force ${prep.path}; git -C ${INTEGRATION} branch -d ${prep.branch}
4. Use Endurance MCP when available: ticket_comment ${card.id} with the commit and gate result; ticket_ready_for_review ${card.id} with a summary. If the MCP tools are unavailable, continue and note it; the merge must not depend on bookkeeping.
5. ${report(card, "merge", "lead")}
Return JSON {merged:true, reason:"", summary, commit:"<integration HEAD>"}. Do not push.`

const shipPrompt = () => `You are the conductor's ship seat for the Rust Plasma run ${TRACE}.
Integration: ${INTEGRATION} on ${BRANCH}.
All eight cards are merged and in review. Do exactly this:
1. Run ./script/gate from ${INTEGRATION}.
2. Push the branch: git -C ${INTEGRATION} push -u origin ${BRANCH}
3. Call Endurance assembly_report with kind="finished", mission="MIS-101", trace_id="${TRACE}", span_id="root", payload={outcome:"done", summary:"END-1761 to END-1768 implemented, reviewed and merged; cards in review."}, idempotency_key="${TRACE}:finished".
Return JSON {pushed, gate, summary}. If the push fails, return pushed:false with the exact error; do not force-push.`

async function buildCard(ctx, card) {
  const prep = await ctx.task({
    id: `${card.id}:prep`,
    title: `${card.id}: prepare worktree and claim`,
    timeout: 900000,
    json: true,
    schema: {
      type: "object",
      properties: {
        ready: { type: "boolean" },
        branch: { type: "string" },
        path: { type: "string" },
        note: { type: "string" },
      },
      required: ["ready", "branch", "path", "note"],
    },
    prompt: prepPrompt(card),
  })
  if (!prep.data?.ready) ctx.fail(`${card.id}: prep failed: ${JSON.stringify(prep.data)}`)

  const plan = await ctx.task({
    id: `${card.id}:plan`,
    title: `${card.id}: plan`,
    agent: "ce-architecture-strategist",
    timeout: 900000,
    json: true,
    schema: {
      type: "object",
      properties: {
        summary: { type: "string" },
        steps: { type: "array", items: { type: "string" } },
        acceptance: { type: "array", items: { type: "string" } },
        files: { type: "array", items: { type: "string" } },
        slug: { type: "string" },
      },
      required: ["summary", "steps", "acceptance", "files", "slug"],
    },
    prompt: planPrompt(card, prep.data),
  })

  const build = await ctx.task({
    id: `${card.id}:build`,
    title: `${card.id}: build`,
    timeout: 3600000,
    json: true,
    schema: {
      type: "object",
      properties: {
        blocked: { type: "boolean" },
        reason: { type: "string" },
        summary: { type: "string" },
        tests: { type: "string" },
        commit: { type: "string" },
      },
      required: ["blocked", "reason", "summary", "tests", "commit"],
    },
    prompt: buildPrompt(card, prep.data, plan.data),
  })
  if (build.data?.blocked) ctx.fail(`${card.id}: builder blocked: ${build.data.reason}`)

  let findings = []
  let round = 0
  while (round <= 2) {
    const phase = round === 0 ? "review" : "recheck"
    const reviews = await ctx.parallel(
      REVIEWERS.map(
        (reviewer) => () =>
          ctx.task({
            id: `${card.id}:${phase}:${reviewer.role}:${round}`,
            title: `${card.id}: ${reviewer.role} ${phase}`,
            agent: reviewer.agent,
            timeout: 1200000,
            json: true,
            schema: {
              type: "object",
              properties: {
                verdict: { type: "string", enum: ["approve", "changes"] },
                findings: {
                  type: "array",
                  items: {
                    type: "object",
                    properties: {
                      severity: { type: "string", enum: ["blocker", "major", "minor"] },
                      citation: { type: "string" },
                      summary: { type: "string" },
                    },
                    required: ["severity", "citation", "summary"],
                  },
                },
              },
              required: ["verdict", "findings"],
            },
            prompt: reviewPrompt(card, prep.data, reviewer.role, round > 0),
          }),
      ),
    )
    findings = reviews.flatMap((review, index) =>
      (review.data?.findings ?? []).map((finding) => ({ ...finding, reviewer: REVIEWERS[index].role })),
    )
    const actionable = findings.filter((finding) => finding.severity !== "minor")
    if (actionable.length === 0) break
    if (round === 2) {
      ctx.fail(`${card.id}: ${actionable.length} blocker/major findings remain after two fix rounds`)
    }
    round += 1
    const fix = await ctx.task({
      id: `${card.id}:fix:${round}`,
      title: `${card.id}: fix round ${round}`,
      timeout: 2700000,
      json: true,
      schema: {
        type: "object",
        properties: {
          fixed: { type: "boolean" },
          summary: { type: "string" },
          tests: { type: "string" },
          commit: { type: "string" },
        },
        required: ["fixed", "summary", "tests", "commit"],
      },
      prompt: fixPrompt(card, prep.data, actionable, round),
    })
    if (!fix.data?.fixed) ctx.fail(`${card.id}: fix round ${round} did not land`)
  }

  return { card, prep: prep.data, build: build.data, findings, fixes: round }
}

async function mergeCard(ctx, item) {
  const { card, prep, build, findings, fixes } = item
  const merge = await ctx.task({
    id: `${card.id}:merge`,
    title: `${card.id}: verify and merge`,
    timeout: 1800000,
    json: true,
    schema: {
      type: "object",
      properties: {
        merged: { type: "boolean" },
        reason: { type: "string" },
        summary: { type: "string" },
        commit: { type: "string" },
      },
      required: ["merged", "reason", "summary", "commit"],
    },
    prompt: mergePrompt(card, prep),
  })
  if (!merge.data?.merged) ctx.fail(`${card.id}: merge failed: ${merge.data?.reason}`)
  ctx.log(`${card.id} merged at ${merge.data.commit}`)
  return {
    id: card.id,
    title: card.title,
    commit: merge.data.commit,
    summary: build.summary,
    tests: build.tests,
    findings: findings.length,
    fixes,
  }
}

export default async (ctx) => {
  const results = []
  const WAVES = [
    { name: "Wave 1: store", cards: ["END-1761"] },
    { name: "Wave 2: kernel", cards: ["END-1762"] },
    { name: "Wave 3: tools and providers", cards: ["END-1763", "END-1764"] },
    { name: "Wave 4: hooks", cards: ["END-1765"] },
    { name: "Wave 5: orchestration", cards: ["END-1766"] },
    { name: "Wave 6: server and TUI", cards: ["END-1767"] },
    { name: "Wave 7: cutover", cards: ["END-1768"] },
  ]

  for (const wave of WAVES) {
    ctx.phase(wave.name)
    ctx.log(`Wave ${wave.name}: ${wave.cards.join(", ")}`)
    const built = await ctx.parallel(wave.cards.map((id) => () => buildCard(ctx, cardByID[id])))
    for (const item of built) {
      results.push(await mergeCard(ctx, item))
    }
  }

  ctx.phase("Ship")
  const ship = await ctx.task({
    id: "ship",
    title: "Ship: gate, push and finish the run",
    timeout: 1800000,
    json: true,
    schema: {
      type: "object",
      properties: {
        pushed: { type: "boolean" },
        gate: { type: "string" },
        summary: { type: "string" },
      },
      required: ["pushed", "gate", "summary"],
    },
    prompt: shipPrompt(),
  })
  if (!ship.data?.pushed) ctx.fail(`ship failed: ${ship.data?.summary}`)

  return {
    summary: `Rust Plasma assemble run ${TRACE}: ${results.length} cards merged into ${BRANCH}, pushed, and left in review. Waves: ${WAVES.map((wave) => wave.cards.join("+")).join(" -> ")}.`,
    cards: results,
    ship: ship.data,
  }
}
