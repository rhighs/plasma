import { expect, test } from "bun:test"
import { Keymap } from "../src/context/keymap"
import { createAppFixture } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { directory, json } from "./fixture/tui-client"

const session = {
  id: "ses_keymap",
  projectID: "project",
  title: "Keymap fixture",
  agent: "build",
  model: { providerID: "demo", id: "opus" },
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}

const queued = {
  id: "message-queued",
  sessionID: session.id,
  time: { created: 1 },
  type: "user",
  payload: { text: "Queued prompt" },
  delivery: "queue",
}

type StrokeBinding = {
  readonly command?: unknown
  readonly sequence: readonly { readonly tokenName?: string; readonly display: string }[]
}

/**
 * Active bindings grouped by stroke: two different commands on one stroke mean the engine
 * shadows one of them silently, so a key the keybind table advertises no longer works.
 */
function strokeConflicts(bindings: readonly StrokeBinding[]) {
  // Inline commands are functions wrapped per definition, so reference identity separates them
  // even though Function.prototype.toString returns the same wrapper text for every one.
  const byStroke = new Map<string, Map<unknown, string>>()
  for (const binding of bindings) {
    if (binding.command === undefined) continue
    const stroke = binding.sequence.map((part) => part.tokenName ?? part.display).join(" ")
    const commands = byStroke.get(stroke) ?? new Map<unknown, string>()
    commands.set(binding.command, typeof binding.command === "string" ? binding.command : "inline command")
    byStroke.set(stroke, commands)
  }
  return [...byStroke]
    .filter(([, commands]) => commands.size > 1)
    .map(([stroke, commands]) => ({ stroke, commands: [...commands.values()] }))
}

test("two commands cannot share one active stroke", () => {
  const stroke: readonly { readonly tokenName?: string; readonly display: string }[] = [
    { tokenName: "leader", display: "ctrl+x" },
    { display: "d" },
  ]
  expect(
    strokeConflicts([
      { command: "review.open", sequence: stroke },
      { command: "conversations.open", sequence: stroke },
    ]),
  ).toEqual([{ stroke: "leader d", commands: ["review.open", "conversations.open"] }])
  // Mirrored bindings for the same command are not a conflict.
  expect(
    strokeConflicts([
      { command: "review.open", sequence: stroke },
      { command: "review.open", sequence: stroke },
    ]),
  ).toEqual([])
  // Two inline commands collide even though their source text is identical.
  const collisions = strokeConflicts([
    { command: () => {}, sequence: stroke },
    { command: () => {}, sequence: stroke },
  ])
  expect(collisions).toHaveLength(1)
  expect(collisions[0]?.commands).toHaveLength(2)
})

test(
  "an app with queued prompts has no shadowed or unresolved active bindings",
  async () => {
    await using state = await tmpdir()
    await using setup = await createAppFixture({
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
        if (url.pathname === `/api/session/${session.id}/inbox`) return json({ data: [queued] })
        if (url.pathname === `/api/session/${session.id}/message`) return json({ data: [], cursor: {} })
        if (/^\/api\/session\/[^/]+\/(permission|agent|model)$/.test(url.pathname))
          return new Response(null, { status: 204 })
      },
    })

    await setup.ready
    // The Review command lives in a builtin plugin, so its layer exists only after plugin activation.
    await setup.waitForFrame((frame) => frame.includes("ctrl+x o agents"))

    const graph = Keymap.graph({ includeTargets: false })
    const active = graph.bindings.filter((binding) => binding.active)
    expect(active.length).toBeGreaterThan(0)

    // A binding that references an id no command registered is a ghost key; the keybind table
    // keeps deprecated ids out of the graph, so nothing here may be unresolved.
    const unresolved = graph.bindings
      .filter((binding) => binding.inactiveReasons.includes("command-unresolved"))
      .map((binding) => ({
        sequence: binding.sequence.map((part) => part.tokenName ?? part.display).join(" "),
        command: binding.command,
      }))
    expect(unresolved).toEqual([])

    // Two application commands must not claim one active stroke: the engine shadows the lower
    // binding without an error. The managed textarea is the exception: its input.* bindings
    // yield to the host layer that embeds it, so only application commands are checked.
    const application = active.filter((binding) => !String(binding.command ?? "").startsWith("input."))
    expect(application.length).toBeGreaterThan(0)
    expect(strokeConflicts(application)).toEqual([])

    const queuedBindings = active.filter((binding) => binding.command === "session.queued_prompts")
    expect(queuedBindings).toHaveLength(1)
    const [leader, stroke] = queuedBindings[0]!.sequence
    expect(leader?.tokenName).toBe("leader")
    expect(stroke?.display).toBe("shift+p")
    expect(graph.commands.find((command) => command.name === "session.queued_prompts")?.enabled).toBe(true)
  },
  20_000,
)
