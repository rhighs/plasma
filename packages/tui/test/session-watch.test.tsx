import { expect, test } from "bun:test"
import { createAppFixture, terminalFor } from "./fixture/app"
import { tmpdir } from "./fixture/fixture"
import { directory, json } from "./fixture/tui-client"

const sessionID = "ses_watch_fixture"

const session = {
  id: sessionID,
  title: "Watchers",
  projectID: "proj_test",
  location: { directory },
  cost: 0,
  tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
  time: { created: 0, updated: 0 },
}

const watch = {
  id: "wch_1",
  sessionID,
  command: "tail -f app.log",
  cwd: directory,
  state: "running" as const,
  idleTimeoutMs: 0,
  maxRuntimeMs: 0,
  restarts: 0,
  injections: 0,
  maxInjections: 100,
  workflowRuns: 0,
  matched: 0,
  suppressed: 0,
  started: 1,
}

test("/watch starts a watcher for the session and /watch stop ends it", async () => {
  await using state = await tmpdir()
  const started: unknown[] = []
  const stopped: string[] = []
  let current: typeof watch | { state: string } = watch
  await using setup = await createAppFixture({
    width: terminalFor(100),
    state: state.path,
    args: { sessionID },
    config: { animations: false, tabs: { enabled: false } },
    fetch: async (url, request) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === `/api/session/${sessionID}`) return json({ data: session })
      if (url.pathname === `/api/session/${sessionID}/message`) return json({ data: [], cursor: {} })
      if (url.pathname === `/api/session/${sessionID}/inbox` || url.pathname === `/api/session/${sessionID}/permission`)
        return json({ data: [] })
      if (url.pathname === "/api/watch" && request.method === "POST") {
        started.push(await request.json())
        current = watch
        return json({ data: watch })
      }
      if (url.pathname === "/api/watch") return json({ data: [current] })
      if (url.pathname === `/api/watch/${watch.id}/stop`) {
        stopped.push(watch.id)
        current = { ...watch, state: "stopped" }
        return json({ data: current })
      }
      return undefined
    },
  })
  await setup.ready
  await setup.waitForFrame((frame) => /^(?:\s*│)?\s*› /m.test(frame))

  await setup.mockInput.typeText("/watch tail -f app.log")
  await setup.waitForFrame((frame) => frame.includes("/watch tail -f app.log"))
  setup.mockInput.pressEnter()
  const watching = await setup.waitForFrame((frame) => frame.includes("watching tail -f app.log"))
  expect(started).toEqual([{ sessionID, command: "tail -f app.log" }])
  // The watcher is visible above the composer and in the sidebar.
  expect(watching).toContain("watching tail -f app.log")
  expect(watching.split("\n").filter((line) => line.includes("tail -f app.log")).length).toBeGreaterThan(1)

  await setup.mockInput.typeText("/watch stop")
  await setup.waitForFrame((frame) => frame.includes("/watch stop"))
  setup.mockInput.pressEnter()
  await setup.waitFor(() => stopped.length > 0)
  expect(stopped).toEqual([watch.id])

  // A stopped watcher leaves the live rows; the process keeps its record until it drops it.
  setup.events.emit({
    id: "evt_watch_stopped",
    created: 3,
    type: "session.watch.updated",
    data: { sessionID, watch: { ...watch, state: "stopped" } },
  })
  await setup.waitForFrame((frame) => !frame.includes("watching tail -f app.log"))
})

test("a watched batch reads as a watch row in the transcript", async () => {
  await using state = await tmpdir()
  const messages = [
    { id: "user-0", type: "user", text: "Watch the log", time: { created: 0 } },
    {
      id: "watch-0",
      type: "synthetic",
      text: "listening on 3000\nerror: boom",
      description: "watch wch_1: tail -f app.log",
      metadata: { source: "watch", watchID: "wch_1", command: "tail -f app.log", lines: 42 },
      time: { created: 1 },
    },
  ]
  await using setup = await createAppFixture({
    width: terminalFor(100),
    state: state.path,
    args: { sessionID },
    config: { animations: false, tabs: { enabled: false } },
    fetch: (url) => {
      if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
      if (url.pathname === `/api/session/${sessionID}`) return json({ data: session })
      if (url.pathname === `/api/session/${sessionID}/message`) return json({ data: messages.toReversed(), cursor: {} })
      if (url.pathname === `/api/session/${sessionID}/inbox` || url.pathname === `/api/session/${sessionID}/permission`)
        return json({ data: [] })
      return undefined
    },
  })
  await setup.ready
  const frame = await setup.waitForFrame((candidate) => candidate.includes("Watch 42 lines"))
  expect(frame).toContain("↳ Watch 42 lines · tail -f app.log")
})

const idle = (held: () => unknown[]) => ({
  fetch: (url: URL) => {
    if (url.pathname === "/api/session") return json({ data: [session], cursor: {} })
    if (url.pathname === `/api/session/${sessionID}`) return json({ data: session })
    if (url.pathname === `/api/session/${sessionID}/message`) return json({ data: [], cursor: {} })
    if (url.pathname === `/api/session/${sessionID}/inbox` || url.pathname === `/api/session/${sessionID}/permission`)
      return json({ data: [] })
    if (url.pathname === "/api/watch") return json({ data: held() })
    return undefined
  },
})

test("a running watcher shows its injection count and turns paused when the session goes idle", async () => {
  await using state = await tmpdir()
  await using setup = await createAppFixture({
    width: terminalFor(100),
    state: state.path,
    args: { sessionID },
    config: { animations: false, tabs: { enabled: false } },
    fetch: idle(() => [watch]).fetch,
  })
  await setup.ready
  setup.events.emit({
    id: "evt_watch_started",
    created: 2,
    type: "session.watch.started",
    data: { sessionID, watch },
  })
  const running = await setup.waitForFrame((frame) => frame.includes("watching tail -f app.log · 0"))
  expect(running).not.toContain("paused tail -f app.log")

  setup.events.emit({
    id: "evt_watch_injected",
    created: 3,
    type: "session.watch.updated",
    data: { sessionID, watch: { ...watch, injections: 3, matched: 120 } },
  })
  await setup.waitForFrame((frame) => frame.includes("watching tail -f app.log · 3"))

  setup.events.emit({
    id: "evt_watch_paused",
    created: 4,
    type: "session.watch.updated",
    data: { sessionID, watch: { ...watch, injections: 3, state: "paused", reason: "session idle for 1800s" } },
  })
  const paused = await setup.waitForFrame((frame) => frame.includes("paused tail -f app.log · 3"))
  expect(paused).not.toContain("watching tail -f app.log")
})

test("a watcher the restarted server no longer holds is shown as lost, not running", async () => {
  await using state = await tmpdir()
  let held: unknown[] = [watch]
  await using setup = await createAppFixture({
    width: terminalFor(100),
    state: state.path,
    args: { sessionID },
    config: { animations: false, tabs: { enabled: false } },
    fetch: idle(() => held).fetch,
  })
  await setup.ready
  setup.events.emit({
    id: "evt_watch_started",
    created: 2,
    type: "session.watch.started",
    data: { sessionID, watch },
  })
  await setup.waitForFrame((frame) => frame.includes("watching tail -f app.log"))

  setup.events.emit({ id: "evt_reconnect_same", type: "server.connected", data: {} })
  await Bun.sleep(300)
  const same = setup.captureCharFrame()
  expect(same).toContain("watching tail -f app.log")
  expect(same).not.toContain("lost on restart")

  held = []
  setup.events.emit({ id: "evt_reconnect_restarted", type: "server.connected", data: {} })
  const lost = await setup.waitForFrame((frame) => frame.includes("watcher lost on restart: tail -f app.log"))
  expect(lost).not.toContain("watching tail -f app.log")
})
