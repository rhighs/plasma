/** @jsxImportSource @opentui/solid */
import { expect, test } from "bun:test"
import { testRender } from "@opentui/solid"
import type { Context } from "@supercode/plugin/tui/context"
import { resolveThemeDocument } from "@supercode/theme/tui"
import {
  diffInput,
  emptyStateText,
  patchLines,
  reviewPrompt,
  TurnReview,
} from "../../src/feature-plugins/system/turn-review"
import { builtinTheme } from "../../src/theme"
import { createAppFixture } from "../fixture/app"
import { tmpdir } from "../fixture/fixture"
import { directory, json } from "../fixture/tui-client"

const theme = resolveThemeDocument(builtinTheme("darkened"), "dark")

const PATCH = ["@@ -1,3 +1,4 @@", " line one", "-old line", "+new line", "+added line", " line two"].join("\n")

test("patchLines maps rows to file lines and skips headers", () => {
  const lines = patchLines(PATCH)
  expect(lines.map((line) => `${line.kind}:${line.line ?? "-"}:${line.text}`)).toEqual([
    "hunk:-:@@ -1,3 +1,4 @@",
    "context:1:line one",
    "remove:2:old line",
    "add:2:new line",
    "add:3:added line",
    "context:4:line two",
  ])
})

test("diffInput covers the newest turn or the whole session", () => {
  const messages = [
    { id: "msg_first", type: "user" },
    { id: "msg_mid", type: "user" },
    { id: "msg_last", type: "user" },
  ]
  expect(diffInput({ sessionID: "ses_1", scope: "turn", messages })).toEqual({ sessionID: "ses_1", context: 12 })
  expect(diffInput({ sessionID: "ses_1", scope: "session", messages })).toEqual({
    sessionID: "ses_1",
    from: "msg_first",
    to: "msg_last",
    context: 12,
  })
  expect(diffInput({ sessionID: "ses_1", scope: "session", messages: [] })).toBeUndefined()
})

test("reviewPrompt names files, line ranges and removed lines", () => {
  expect(
    reviewPrompt([
      { file: "src/a.ts", start: 2, end: 4, line: 12, endLine: 14, removed: false, text: "rename this" },
      { file: "src/b.ts", start: 6, end: 6, line: 3, removed: true, text: "drop the debug line" },
    ]),
  ).toBe(
    [
      "Review comments on this turn's changes:",
      "",
      "- src/a.ts:12-14 — rename this",
      "- src/b.ts:3 (removed line) — drop the debug line",
      "",
      "Fix or remove what these comments point at.",
    ].join("\n"),
  )
})

test("emptyStateText tells no changes apart from no repository", () => {
  const git = { provider: "git", branch: {} }
  expect(emptyStateText("turn", git)).toBe("This turn changed no files.")
  expect(emptyStateText("session", git)).toBe("This session changed no files.")
  expect(emptyStateText("turn", undefined)).toBe("This project is not a Git repository, so there is no diff to review.")
  expect(emptyStateText("session", { branch: {} })).toBe(
    "This project is not a Git repository, so there is no diff to review.",
  )
})

const session = {
  id: "ses_review",
  projectID: "project",
  title: "Review fixture",
  agent: "build",
  model: { providerID: "demo", id: "opus" },
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}

/**
 * The Review command lives in a builtin plugin, so its keymap layer exists only
 * after plugin activation; the prompt block renders in that same window.
 */
const pluginsReady = (frame: string) => /^(?:\s*│)?\s*› /m.test(frame)

async function renderReview(input: {
  diff: () => Response | Promise<Response>
  vcs: () => Response | Promise<Response>
}) {
  const state = await tmpdir()
  const setup = await createAppFixture({
    width: 100,
    height: 24,
    state: state.path,
    config: { animations: false, tabs: { enabled: false } },
    args: { sessionID: session.id },
    fetch: async (url) => {
      if (url.pathname === "/api/location")
        return json({ directory, project: { id: "project", directory, canonical: directory } })
      if (url.pathname === "/api/agent") return json({ location: { directory }, data: [] })
      if (url.pathname === "/api/provider")
        return json({ location: { directory }, data: [{ id: "demo", name: "Demo" }] })
      if (url.pathname === "/api/model") return json({ location: { directory }, data: [] })
      if (url.pathname === "/api/command") return json({ location: { directory }, data: [] })
      if (url.pathname === "/api/skill") return json({ location: { directory }, data: [] })
      if (url.pathname === `/api/session/${session.id}`) return json({ data: session })
      if (url.pathname === `/api/session/${session.id}/diff`) return input.diff()
      if (url.pathname === "/api/vcs") return input.vcs()
      if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
        return json({ data: [], cursor: {} })
      if (/^\/api\/session\/[^/]+\/(agent|model)$/.test(url.pathname)) return new Response(null, { status: 204 })
    },
  })
  return {
    setup,
    async [Symbol.asyncDispose]() {
      await setup[Symbol.asyncDispose]()
      await state[Symbol.asyncDispose]()
    },
  }
}

test("ctrl+x d opens the review view for the session's last turn", async () => {
  await using fixture = await renderReview({
    diff: () => json({ data: [{ file: "src/a.ts", patch: PATCH, additions: 2, deletions: 1, status: "modified" }] }),
    vcs: () => json({ location: { directory }, data: { provider: "git", branch: { current: "main" } } }),
  })
  await fixture.setup.ready
  await fixture.setup.waitForFrame(pluginsReady, { maxPasses: 400 })
  fixture.setup.mockInput.pressKey("x", { ctrl: true })
  fixture.setup.mockInput.pressKey("d")
  const frame = await fixture.setup.waitForFrame((f) => f.includes("Review") && f.includes("new line"), {
    maxPasses: 300,
  })
  expect(frame).toContain("src/a.ts")
  expect(frame).toContain("↑↓ line · v select · c comment")
  expect(frame).toContain("t last turn / session")
  expect(frame).toContain("s send review")
}, 20_000)

test("a project without a repository explains why the review is empty", async () => {
  await using fixture = await renderReview({
    diff: () => json({ data: [] }),
    vcs: () => json({ location: { directory }, data: { branch: {} } }),
  })
  await fixture.setup.ready
  await fixture.setup.waitForFrame(pluginsReady, { maxPasses: 400 })
  fixture.setup.mockInput.pressKey("x", { ctrl: true })
  fixture.setup.mockInput.pressKey("d")
  const frame = await fixture.setup.waitForFrame((f) => f.includes("not a Git repository"), { maxPasses: 300 })
  expect(frame).toContain("This project is not a Git repository, so there is no diff to review.")
  expect(frame).not.toContain("This turn changed no files.")
}, 20_000)

test("review view moves the cursor, comments on a line and sends the review", async () => {
  const sent: { text: string }[] = []
  const diffInputs: Record<string, unknown>[] = []
  const layers: (() => { commands?: { bind?: string; run: () => unknown }[] })[] = []
  const ctx = {
    theme,
    data: {
      session: {
        get: () => ({ location: { directory } }),
        message: {
          list: () => [
            { id: "msg_first", type: "user" },
            { id: "msg_last", type: "user" },
          ],
        },
      },
    },
    client: {
      vcs: {
        get: async () => ({ location: { directory }, data: { provider: "git", branch: {} } }),
      },
      session: {
        diff: async (input: Record<string, unknown>) => {
          diffInputs.push(input)
          return [
            { file: "src/a.ts", patch: PATCH, additions: 2, deletions: 1, status: "modified" },
            { file: "src/b.ts", patch: PATCH, additions: 2, deletions: 1, status: "modified" },
          ]
        },
        prompt: async (input: { text: string }) => void sent.push(input),
      },
    },
    ui: {
      dialog: { prompt: async () => "rename this helper" },
      toast: { show: () => {} },
      router: { navigate: () => {} },
    },
    keymap: { layer: (fn: () => unknown) => layers.push(fn as never) },
  } as unknown as Context

  const app = await testRender(() => <TurnReview context={ctx} sessionID="ses_1" onBack={() => {}} />, {
    width: 100,
    height: 20,
  })
  try {
    await app.waitForFrame((frame) => frame.includes("line one"), { maxPasses: 200 })
    const frame = app.captureCharFrame()
    expect(frame).toContain("Review")
    expect(frame).toContain("src/a.ts")
    expect(frame).toContain("new line")

    const press = (key: string) => {
      for (const layer of layers.toReversed()) {
        const command = layer().commands?.find((item) => item.bind?.split(",").includes(key))
        if (command) return command.run()
      }
    }
    press("down") // line one -> old line
    await app.renderOnce()
    press("c") // comment on the removed line
    await app.waitForFrame((f) => f.includes("1 comment"), { maxPasses: 200 })
    expect(app.captureCharFrame()).toContain("1 comment")

    press("l") // next file
    await app.waitForFrame((f) => f.includes("src/b.ts"), { maxPasses: 200 })

    press("t") // whole session
    await app.waitForFrame((f) => f.includes("whole session"), { maxPasses: 200 })
    expect(diffInputs.at(-1)).toMatchObject({ sessionID: "ses_1", from: "msg_first", to: "msg_last" })
    press("t") // back to the last turn
    await app.waitForFrame((f) => f.includes("last turn"), { maxPasses: 200 })

    press("s")
    await app.waitForFrame(() => sent.length > 0, { maxPasses: 200 })
    expect(sent[0]?.text).toContain("Review comments on this turn's changes:")
    expect(sent[0]?.text).toContain("src/a.ts")
    expect(sent[0]?.text).toContain("rename this helper")
  } finally {
    app.renderer.destroy()
  }
}, 20_000)
