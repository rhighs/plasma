export const meta = {
  name: "monocode-port",
  description:
    "Port the MonoCode GUI experience into the Supercode remote-control clients as a design port, not a code transplant.",
  phases: [{ title: "Recon" }, { title: "Design system" }, { title: "Screens" }, { title: "Verify" }],
}

const repo = "/Users/rhighs/repos/supercode-rc"
const reference = "/Users/rhighs/repos/monocode-reference"

const ground = `
You are working in the Supercode repository at ${repo} — a git worktree on branch
\`remote-control-plane\`. Do NOT switch branches, do NOT commit, do NOT push, and do NOT touch
/Users/rhighs/repos/supercode.

The two client packages already exist and typecheck:
- packages/remote-ui — the shared React Native component and screen layer. React Native primitives
  only: no Expo, no DOM, no Node or Bun builtins, no dependency on @supercode/core or @supercode/server.
  It type-imports @supercode/remote-client, which the app injects as data.
- packages/remote-app — the Expo Router app for web, iOS and Android, which owns everything
  platform-bound and renders remote-ui.

Read before you write anything:
- remote-control-clients/report.md — the UI/UX research, especially "Implications for our two
  clients". It is binding where it is specific, and it says plainly that split panes, hover, CSS grid
  and desktop keyboard models do not survive react-native-web: a desktop-first layout must be
  adapted, not transplanted.
- AGENTS.md — conventions. No \`any\`, no star or aliased imports, comments that explain why.
- The existing packages/remote-ui/src/{theme,components,screens} so you extend what is there.

The reference application to port from is cloned at ${reference}. It is MIT licensed, which is why
this port is allowed; the licence and attribution must be carried into the repository's NOTICE file.

Environment: \`bun install\` at the repository root; \`bun run check\` must stay green (24 packages);
\`cd packages/remote-ui && bun test\`. Tests need Postgres: \`docker start supercode-control-test\`.

Do not commit. Leave the tree with your changes and report what you changed and what you ran.
`

export default async (ctx) => {
  ctx.phase("Recon")
  const recon = await ctx.task({
    id: "recon-monocode",
    title: "Extract MonoCode's design system and information architecture",
    agent: "general",
    json: true,
    prompt: `${ground}

Nothing is cloned yet. Fetch the reference first:

    git clone --depth 1 https://github.com/hardbeat920/monocode.git ${reference}

Then read it — the frontend is under \`src/\`, with \`index.html\`, \`mono-chat.html\` and
\`quick-composer.html\` as entries, plus \`docs/\` and \`CHANGELOG.md\`. Read the licence too.

Produce, as JSON, a port spec another agent could build from without opening the reference:

{
  "license": "<the licence and exactly what attribution it requires>",
  "stack": "<what the reference is built with, frontend and shell>",
  "design_tokens": { "color": { "<role>": "<value>" }, "type": { "family": "...", "scale": ["<size/line-height per step>"] }, "space": ["<scale>"], "radius": ["<scale>"], "depth": ["<shadows or borders>"] },
  "information_architecture": ["<the screens and panes, and how a user moves between them>"],
  "signature_interactions": ["<the interactions that make it feel like itself, named precisely>"],
  "transcript_model": "<how a session's output is laid out, what a message row looks like, how tool use and diffs appear inline>",
  "composer_model": "<what the input is, what it offers, how it behaves while the agent runs>",
  "adaptable": ["<decisions worth taking as-is into a React Native + web client>"],
  "not_adaptable": ["<decisions that cannot cross into react-native-web or a phone, and what to do instead>"],
  "notes": "<anything else that would change the port>"
}

Be concrete: real colour values, real type sizes, real spacing numbers, named interactions. "Clean
and modern" is not a finding. If something is only visible in a screenshot you cannot see, say so
rather than inventing it.`,
  })
  ctx.log(`Monocode: ${String(recon.data.stack ?? "").slice(0, 160)}`)

  ctx.phase("Design system")
  await ctx.task({
    id: "tokens",
    title: "Fold MonoCode's design system into our theme",
    agent: "general",
    prompt: `${ground}

Port spec from recon: ${JSON.stringify(recon.data)}

Rewrite packages/remote-ui/src/theme (tokens, palettes, resolve) so the clients carry MonoCode's
visual language: its colour roles, type scale, spacing scale, radii and depth. Keep everything
already there that is structural — the token ROLES (text, background, border, action, feedback,
formfield) are this repository's convention and screens consume them, so you are moving values and
adding roles where MonoCode has one we lack, not renaming ours.

- Choose tokens by semantic role, never by current colour. If MonoCode has a role we lack, add it to
  the schema, defaults, resolution and types rather than repurposing a neighbour.
- Both a light and a dark palette must resolve, and a partial custom theme must fall back sensibly.
  Verify all three paths, not just the one you are looking at.
- Carry the licence: add MonoCode and its MIT licence to the repository's NOTICE file, naming what
  was taken (the design system and information architecture) and its source URL.

Gate: \`bun run check\` green; \`cd packages/remote-ui && bun test\` passing including the existing
theme tests; add a test that every token role resolves in both palettes and that a partial custom
theme falls back rather than rendering undefined.

Report: the roles you added, the values you took, the three resolution paths you verified, and the
NOTICE text.`,
  })

  const screenCommon = `
${ground}

Port spec from recon: ${JSON.stringify(recon.data)}
The theme work has landed: packages/remote-ui/src/theme now carries MonoCode's visual language.
Read it before styling anything; use token roles, never literal colours.

Own ONLY the files listed for your unit. Other agents are editing sibling screens in the same package
at the same time. If you need something from a shared file (src/components, an index), say so in your
report and do NOT edit it — one agent owns shared files. Do not touch src/theme,
src/components/primitives.tsx, src/components/states.tsx, or the data layer.

Each screen must keep the states that already exist and are asserted by tests: offline, empty,
reconnecting, failed, revoked, waiting-for-approval. A port that collapses two of those is worse than
no port.

Gate: \`cd packages/remote-ui && bun x tsgo --noEmit\` clean; \`cd packages/remote-ui && bun test\`
passing, including the tests that already cover your screens (update them for the new structure,
never delete an assertion to go green); \`bun run check\` green at the repository root.

Report: files, which part of the reference drove the layout, what you could not port and why, and the
gate output.`

  ctx.phase("Screens")
  await ctx.parallel([
    () =>
      ctx.task({
        id: "screens-auth",
        title: "Port: sign-in, pairing, machines",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/sign-in.tsx, pair.tsx, and the machine list surface
(packages/remote-ui/src/components/machines.tsx).

Port MonoCode's entry experience: how it invites a first action, how it presents a list of things you
own and their state, and how it makes a consequential action (pairing a machine, granting an account
access) feel deliberate. The machine list is our equivalent of its project list.`,
      }),
    () =>
      ctx.task({
        id: "screens-sessions",
        title: "Port: session list and shell",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/sessions.tsx, new-session.tsx.

Port MonoCode's project-and-session navigation: how a session row reads at a glance, how a list is
grouped, how starting a new one is framed. Note its "tabs are sessions, split panes side by side"
model explicitly in your report — say what carries into a list-plus-detail layout and what does not,
rather than faking split panes on a phone.`,
      }),
    () =>
      ctx.task({
        id: "screens-transcript",
        title: "Port: the live session transcript",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/session.tsx and the transcript components under
packages/remote-ui/src/components (sessions.tsx and any transcript-specific file you own).

This is the centre of the product. Port MonoCode's transcript model as recon describes it: the shape
of a message row, how user and agent turns are distinguished, how tool use is presented in place, how
diffs appear inline, how streaming output stays stable while it arrives. Read the research's finding
on scroll anchoring before choosing an approach.

This screen must keep handling a duplicate window without rendering messages twice, and a gap without
pretending continuity.`,
      }),
    () =>
      ctx.task({
        id: "screens-composer",
        title: "Port: the composer",
        agent: "general",
        prompt: `${screenCommon}

Your files: the composer component(s) you add under packages/remote-ui/src/components, plus the input
surface used by session.tsx if it is separate.

Port MonoCode's composer: what the input offers beyond text, how it behaves while the agent is
running, how it signals a queued message rather than a sent one, how it is dismissed or cleared. This
is the most-used control in the product, so its feel matters more than its feature count.`,
      }),
    () =>
      ctx.task({
        id: "screens-diff",
        title: "Port: diff review",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/diff.tsx.

Port MonoCode's in-app file review: how a changed file is listed, how a diff is presented, how
additions and deletions read at a glance, how navigation works when many files changed. The
research's finding on reviewing a diff on a phone is binding. Keep the existing honesty about which
turn range is shown and about binary files.`,
      }),
    () =>
      ctx.task({
        id: "screens-inbox",
        title: "Port: the approvals inbox",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/inbox.tsx.

Port how MonoCode surfaces something needing a decision: the weight of the affordance, how the
consequence is stated, how a resolved item differs from one still waiting. This is the screen a
notification opens, so it must also read correctly when filtered to one machine and one session.`,
      }),
    () =>
      ctx.task({
        id: "screens-settings",
        title: "Port: settings and machine detail",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/settings.tsx and any machine-detail screen you own.

Port MonoCode's settings and account surfaces: how it groups preferences, how it presents a connected
account, how it handles disconnect and revocation. Our machine detail carries pairing information, a
key fingerprint, the metadata-only switch and an audit trail.`,
      }),
    () =>
      ctx.task({
        id: "screens-search",
        title: "Port: search and navigation shell",
        agent: "general",
        prompt: `${screenCommon}

Your files: packages/remote-ui/src/screens/search.tsx and any navigation shell component you own under
packages/remote-ui/src/components (NOT the route files — those live in remote-app and another agent
owns them).

Port MonoCode's command palette and navigation model: what is reachable from the palette, how results
are ranked and shown, how the shell adapts between a wide window and a phone. The research is binding
on which of those interactions do not survive react-native-web.`,
      }),
  ])

  ctx.phase("Verify")
  const review = await ctx.task({
    id: "review",
    title: "Verify the port",
    agent: "review",
    json: true,
    prompt: `Review the uncommitted changes in ${repo}. \`git status\` and \`git diff\` show what eight agents produced in parallel, editing sibling files in one package at the same time. Look for what parallelism breaks as well as what the port got wrong.

Break it; do not approve it. With evidence:
1. BROKEN BY CONCURRENCY — two agents editing one file, one overwriting the other, a shared export removed, a component replaced rather than extended, an import pointing at something gone.
2. STATES MERGED — offline, empty, reconnecting, failed, revoked and waiting-for-approval must stay distinguishable. Find a screen where the port collapsed two.
3. LOST BEHAVIOUR — the existing tests assert real properties (a duplicate window not rendering twice, a queue overflow announcing the right subscription). Did any assertion get deleted, weakened or made vacuous to accommodate a restyle?
4. FALSE CLAIMS — comments and reports asserting behaviour the code does not have.
5. THE BOUNDARY — does packages/remote-ui still avoid Expo, DOM, Node and Bun? Prove it by adding a leak in a scratch copy and watching the test fail. An emptied file that still passes is a finding.
6. NOTICE AND LICENCE — is the MIT attribution correct and complete for what was taken?
7. Anything that breaks \`bun run check\`, the package tests, or the smoke script.

Return ONLY: { "verdict": "sound" | "issues", "findings": [ { "severity": "P0"|"P1"|"P2", "title": "<=10 words", "location": "file", "why_it_matters": "2-4 sentences, observable consequence first", "evidence": "a code quote or the command and its output", "confidence": 50|75|100, "suggested_fix": "one concrete recommendation" } ], "checked": ["what you executed, not what you read"], "testing_gaps": ["coverage still missing"] }
Only findings you have evidence for. Do not pad.`,
  })
  ctx.log(`Verify: ${review.data.verdict}, ${review.data.findings.length} findings`)

  const acceptance = await ctx.verify({
    id: "acceptance",
    commands: [
      "bun run check",
      "cd packages/remote-ui && bun test",
      "cd packages/remote-app && bun test",
      'cd packages/control && CONTROL_TEST_DATABASE_URL="postgres://postgres:test@127.0.0.1:55432/supercode_remote" bun test',
      "cd packages/remote-app && bun x expo export --platform web",
    ],
  })

  ctx.criterion({
    text: "The clients carry MonoCode's design language, with its licence attributed in NOTICE",
    status: review.data.verdict === "sound" ? "met" : "unmet",
    evidence: "packages/remote-ui/src/theme, the NOTICE file, and the verify findings.",
  })
  ctx.criterion({
    text: "Every screen still distinguishes its states and no existing assertion was weakened for the restyle",
    status: review.data.verdict === "sound" ? "met" : "unmet",
    evidence: "The package tests and the adversarial review's findings.",
  })

  return { verdict: review.data.verdict, findings: review.data.findings, acceptance }
}
