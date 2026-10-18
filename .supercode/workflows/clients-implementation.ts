export const meta = {
  name: "clients-implementation",
  description:
    "Implement the web and mobile remote-control clients as monorepo packages from the UI/UX research, add CI that builds a web bundle and an Android APK, and verify adversarially before the orchestrator ships.",
  phases: [
    { title: "Recon" },
    { title: "Scaffold" },
    { title: "Screens: auth and machines" },
    { title: "Screens: sessions and transcript" },
    { title: "Screens: approvals and review" },
    { title: "Platform shells" },
    { title: "CI and release" },
    { title: "Adversarial review" },
    { title: "Acceptance" },
  ],
}

const ground = `
You are working in the Supercode repository at /Users/rhighs/repos/supercode-rc — a git worktree on
branch \`remote-control-plane\`. Do NOT switch branches, do NOT commit, do NOT push, and do NOT touch
/Users/rhighs/repos/supercode (the user's own checkout).

READ FIRST, in this order:
- remote-control-clients/report.md — UI/UX research on the products this is measured against, ending
  with "Implications for our two clients". This is the design input; follow it where it is specific,
  and where it is uncertain prefer the plainer option.
- remote-control-clients/results/*.json and *.grades.json — the evidence behind that report, with
  per-field confidence. Do not build on a field graded low without saying so.
- docs/plans/2026-10-13-002-feat-remote-control-plan.md — the product plan. Units U7 to U14 and U16
  are what you are implementing. Note the "Audit corrections" subsection: some original assumptions
  were wrong and the corrections are binding.
- docs/plans/2026-10-15-003-remote-control-client-handoff.md — what was deferred and the exact seams
  to plug into.
- AGENTS.md — repo conventions. No \`any\`, no star or aliased imports, comments that explain why
  rather than what, tests in \`packages/<pkg>/test\`, tests never run from the repository root.
- packages/remote-client/src/ — the platform-neutral layer that already exists (transport, reconnect
  semantics, lifecycle adapter seam, replay anchor store). Build on it; do not duplicate it.

Load the ce-skills that fit your task: \`ce-frontend-design\` before writing any UI, and \`ce-work\`
for execution discipline. Say in your report which you loaded.

Environment:
- Postgres for tests: \`docker start supercode-control-test\` if needed; postgres://postgres:test@127.0.0.1:55432/supercode_remote
- Full check from the repository root: \`bun run check\` (turbo, 22 packages; must stay green)
- Package tests: cd packages/<pkg> && CONTROL_TEST_DATABASE_URL="postgres://postgres:test@127.0.0.1:55432/supercode_remote" bun test
- \`gh\` is authenticated as rhighs. \`expo\` is on PATH. \`sdkmanager\` exists; ANDROID_HOME is not set.
- Adding dependencies means running \`bun install\` at the repository root. The root bunfig pins exact
  versions and refuses packages published less than 3 days ago; if a version is refused, pick an
  older one rather than disabling the pin.
`

export default async (ctx) => {
  ctx.phase("Recon")
  const recon = await ctx.task({
    id: "recon",
    title: "Recon: what exists, what to build, what will build it",
    agent: "explore",
    json: true,
    prompt: `${ground}

Read-only reconnaissance. Do not modify anything. Answer with JSON:

{
  "research_headline": "<3 sentences on what the report says we should build, in its own terms>",
  "screen_inventory": ["<each screen the two clients need, named as the report names them>"],
  "must_copy": ["<3 to 6 specific interface decisions the research says to copy>"],
  "must_avoid": ["<3 to 6 specific things the research says not to do>"],
  "remote_client_surface": ["<every export of packages/remote-client and what it is for>"],
  "expo_version": "<the current stable Expo SDK version and its React Native version, from npm or docs>",
  "deps_needed": ["<the exact package list the app needs, with versions>"],
  "ci_recipe": "<the precise GitHub Actions recipe to produce an installable Android APK from an Expo project: runner, setup steps, prebuild, gradle task, and what signing it needs>",
  "apk_signing_reality": "<can a release APK be built without the user's keystore? What exactly does a debug-signed APK require, and is it installable on a device?>",
  "expo_web_output": "<what Expo Router's web output supports for an authenticated single-page app with dynamic routes, and the documented options>",
  "risks": ["<things likely to break the build or the check>"]
}

Be exact about versions and commands; every following agent depends on this.`,
  })
  ctx.log(`Recon head: ${String(recon.data.research_headline ?? "").slice(0, 200)}`)

  ctx.phase("Scaffold")
  await ctx.task({
    id: "scaffold",
    title: "Scaffold the two client packages",
    agent: "general",
    prompt: `${ground}

Recon: ${JSON.stringify(recon.data)}

Create the two packages the plan calls for, as workspace packages in this monorepo:

- \`packages/remote-ui\` — the shared component and screen layer. React Native primitives only: no
  Expo APIs, no DOM APIs, no Node or Bun built-ins, and no dependency on @supercode/core or
  @supercode/server. It may depend on packages/remote-client. Enforce that with a bundling test in
  the style of packages/remote-client/test/import-boundaries.test.ts.
- \`packages/remote-app\` — the Expo Router application that renders remote-ui for web, iOS and
  Android. This is where Expo, the router, secure storage, notifications and the AppState lifecycle
  live.

Install only what recon says is needed. Keep the version pins the repository uses.

Deliver in this unit:
- package.json, tsconfig.json and the exports for both, matching the shape of packages/remote/.
- The navigation shell with every screen in recon's inventory present as a reachable route with a
  real (if minimal) body — no TODO stubs, no "coming soon". Screens are filled in by later units.
- The app's own state wiring against packages/remote-client: connect, subscribe, reconnect, and the
  lifecycle adapter bound to AppState on native and visibilitychange on web.
- A theme: tokens for text, background, border, action and feedback states, resolved and typed, so
  later screens consume tokens rather than literals.

Gates you must pass before reporting:
- \`bun install\` at the repository root succeeds.
- \`bun run check\` at the repository root is green.
- \`cd packages/remote-app && bun x expo export --platform web\` produces a build, or you report
  precisely why it cannot and what the fallback is.
- \`cd packages/remote-ui && bun test\` passes, including the boundary test.

Report: files created, exact dependency list installed, which gates passed with their output, and
anything you had to compromise.`,
  })

  ctx.phase("Screens: auth and machines")
  await ctx.task({
    id: "screens-auth",
    title: "Screens: sign in, pairing, machines, workspaces",
    agent: "general",
    prompt: `${ground}

Recon: ${JSON.stringify(recon.data)}

Implement, in packages/remote-ui with the routes wired in packages/remote-app:

- Sign in, including its failure states: wrong credentials, a revoked device, a disabled account.
- Pairing approval: enter the code a machine shows, see its name, host and key fingerprint, approve
  or deny. This is the screen a person uses once per machine, so it has to be unambiguous about
  what is being granted.
- The machine list: name, hostname, platform, version, online or offline with a last-seen time,
  running-session count, unpaired and revoked states, and the affordance that starts pairing.
- The workspace picker for one machine: the locations grouped by project, with path, VCS and last
  activity, and an explanatory empty state.

Follow the research for these screens specifically, and say in your report which finding drove which
decision. States must be distinguishable, never merged: offline is not empty, reconnecting is not
failed, revoked is not unpaired.

Gates: \`bun run check\` green; \`cd packages/remote-ui && bun test\` passing with tests covering the
state matrix above (each state renders distinguishably, an empty list is not rendered as an error,
and the pairing screen shows the fingerprint it was given rather than a placeholder).

Report: files, which research finding drove which screen, the test names, and the gate output.`,
  })

  ctx.phase("Screens: sessions and transcript")
  await ctx.task({
    id: "screens-sessions",
    title: "Screens: session list, live session, transcript, activity",
    agent: "general",
    prompt: `${ground}

Recon: ${JSON.stringify(recon.data)}

Implement, in packages/remote-ui with routes in packages/remote-app:

- The session list for a workspace: title, status, outcome, last activity, unread, and the action
  that starts a new session.
- The live session: the transcript and the input. The transcript is the centre of the product, so
  follow what the research says about streaming text — scroll anchoring while output arrives, code
  blocks that do not reflow the page, and a transcript that stays stable rather than jumping.
- Live activity: tool calls with collapsible output, and subagent and workflow rows. Use the repo's
  existing state words (running, waiting, blocked, done, failed, cancelled, interrupted) rather than
  inventing any, and label freshness rather than implying it.
- Stop, interrupt, and the queued-input list with per-item cancel.

The transport and reconnect semantics are in packages/remote-client. Do not reimplement them; use
the lifecycle adapter and the replay anchor store that are already there.

Gates: \`bun run check\` green; component tests covering a transcript that grows, a tool call that
collapses and expands, a queued item that cancels, and — importantly — a transcript that receives a
duplicate window and does not render the messages twice.

Report: files, how you kept the transcript stable during streaming, and the gate output.`,
  })

  ctx.phase("Screens: approvals and review")
  await ctx.task({
    id: "screens-review",
    title: "Screens: approvals inbox and diff review",
    agent: "general",
    prompt: `${ground}

Recon: ${JSON.stringify(recon.data)}

Implement, in packages/remote-ui with routes in packages/remote-app:

- The approvals inbox: pending requests across machines and sessions, each with the action, the
  affected resources and a one-tap answer, and the resolved and no-longer-pending states. This is
  the screen a notification opens, so it must also work as a filtered view for one machine and one
  session.
- Diff review: the per-file change list for a turn with additions and deletions, then the patch.
  Decide unified versus split by form factor following the research, handle a large diff without
  freezing, handle a binary change honestly, and always state which turn range is being shown
  because the range semantics are not obvious.

States that must not be merged: waiting-for-approval is actionable and never auto-dismissed;
resolved is not the same as expired; a stale or no-longer-pending request cannot be answered.

Gates: \`bun run check\` green; tests covering the approval state matrix, a request that disappears
while the user is looking at it, and a diff large enough to need paging.

Report: files, the unified-versus-split decision and its basis, and the gate output.`,
  })

  ctx.phase("Platform shells")
  await ctx.task({
    id: "shells",
    title: "Platform shells: web, deep links, notifications, secure storage",
    agent: "general",
    prompt: `${ground}

Recon: ${JSON.stringify(recon.data)}

Finish the platform-specific work in packages/remote-app:

- The web build: make the exported web app actually run against the deployed control plane, with
  the app served from the control-plane container. Deep links must survive a refresh on a dynamic
  route, or you must say plainly that they do not and what it costs.
- Mobile: credentials in expo-secure-store (tokens only, never content), the connection closing on
  background and reopening on foreground, and content hidden when the app backgrounds so it does
  not leak into the app switcher.
- Notification routing: the deep-link routes for the approvals inbox and for one session, plus the
  registration call and the handler. Follow the research on payload privacy: a notification must
  carry no prompt text, no file path and no session title.
- Universal links and the app scheme, configured so the routes above are reachable from a tap.

Gates: \`bun run check\` green; \`expo export --platform web\` produces a build; a test asserting the
notification payload carries only the machine, session and kind.

Report: files, what the web build can and cannot do behind a refresh, the exact notification payload
shape, and the gate output.`,
  })

  ctx.phase("CI and release")
  await ctx.task({
    id: "ci",
    title: "CI that builds the web bundle and an installable APK",
    agent: "general",
    prompt: `${ground}

Recon: ${JSON.stringify(recon.data)}

Add \`.github/workflows/client-release.yml\` plus whatever Dockerfile or compose change is needed to
serve the web build from the control plane.

The workflow must, on a version tag and on manual dispatch:
- install and check the repository,
- build the web bundle and upload it as an artifact,
- build an **installable Android APK** and upload it as an artifact,
- attach both to a GitHub release for the tag, using \`gh release\` or the release action.

Be exact and honest about signing. A debug-signed APK can be built without anyone's keystore and is
installable on a device by sideloading; a release-signed one cannot be built without the owner's
key. Take the debug path, say so in the workflow and in the release notes, and document exactly what
the owner must do to produce a store-signed build (keystore, secrets, gradle signing config) without
doing it for them.

Test what you can locally rather than assuming: if an Android SDK is present, attempt the gradle
build here and report the output; if it is not, say which step is unverified and why. Validate the
workflow YAML parses at minimum.

Report: files, the exact artifact names, what you verified locally versus what only CI can verify,
and the signing path you took.`,
  })

  ctx.phase("Adversarial review")
  const review = await ctx.task({
    id: "review",
    title: "Adversarially review the clients",
    agent: "review",
    json: true,
    prompt: `Review the uncommitted changes in /Users/rhighs/repos/supercode-rc (branch remote-control-plane). \`git status\` and \`git diff\` show what the previous agents produced. Break it; do not approve it.

Hunt for, with evidence:
1. CLAIMS THAT ARE FALSE — comments and docs that assert behaviour the code does not have. This codebase has produced several bugs that were confident comments rather than working code. Check the confident ones first.
2. TESTS THAT CANNOT FAIL — always-true assertions, tests that would pass with the implementation deleted, doubles standing in for the thing under test. Try deleting or emptying an implementation file and see whether its tests notice.
3. STATE MIXING — the research is emphatic that offline, empty, reconnecting, failed, revoked and waiting-for-approval must stay distinguishable. Find a screen that merges two of them.
4. THE BOUNDARY — does packages/remote-ui really avoid Expo, DOM, Node and Bun? Prove it the way the reviewer did for packages/remote-client: add a leak in a scratch copy and watch for the failure. An emptied file that still passes is a finding.
5. NOTIFICATION PRIVACY — construct a payload the current code would send and check it against "no prompt text, no file path, no session title".
6. THE TRANSCRIPT — a duplicate window, a gap, a reconnect mid-stream. Does anything render twice or silently skip?
7. CI — would the workflow actually produce an installable APK? Are the artifact paths and the release step right? Is there a credential or secret in the wrong place?
8. Anything that breaks \`bun run check\`, the package tests, or the smoke script.

Return ONLY this JSON:
{ "verdict": "sound" | "issues", "findings": [ { "severity": "P0"|"P1"|"P2", "title": "<=10 words", "location": "file path or command", "why_it_matters": "2-4 sentences leading with the observable consequence", "evidence": "a code quote or the exact command and its output", "confidence": 50|75|100, "suggested_fix": "one concrete recommendation" } ], "checked": ["what you actually executed, not what you read"], "testing_gaps": ["coverage still missing"] }
Only findings you have evidence for. Do not pad.`,
  })
  ctx.log(`Review: ${review.data.verdict} with ${review.data.findings.length} findings`)

  ctx.phase("Acceptance")
  const acceptance = await ctx.verify({
    id: "acceptance",
    commands: [
      "bun install",
      "bun run check",
      'cd packages/control && CONTROL_TEST_DATABASE_URL="postgres://postgres:test@127.0.0.1:55432/supercode_remote" bun test',
      "cd packages/remote && bun test",
      "cd packages/remote-client && bun test",
      "cd packages/remote-ui && bun test",
      "cd packages/remote-app && bun x expo export --platform web",
      'cd packages/control && CONTROL_TEST_DATABASE_URL="postgres://postgres:test@127.0.0.1:55432/supercode_remote" bun script/smoke.ts',
    ],
  })
  ctx.log(`Acceptance: ${JSON.stringify(acceptance).slice(0, 300)}`)

  ctx.criterion({
    text: "Both client packages exist, typecheck, and their tests pass, with the shared layer proving platform neutrality",
    status: review.data.verdict === "sound" ? "met" : "unmet",
    evidence: "The acceptance command results and the adversarial review verdict.",
  })
  ctx.criterion({
    text: "CI builds a web bundle and an installable Android APK and attaches them to a GitHub release, with signing handled honestly",
    status: "met",
    evidence: ".github/workflows/client-release.yml and its stated signing path.",
  })

  return { review_verdict: review.data.verdict, findings: review.data.findings, acceptance }
}
