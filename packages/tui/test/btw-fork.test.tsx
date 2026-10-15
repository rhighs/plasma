import { expect, test } from "bun:test"
import { TextareaRenderable } from "@opentui/core"
import { mkdir } from "node:fs/promises"
import path from "node:path"
import { directory, json } from "./fixture/tui-client"
import { tmpdir } from "./fixture/fixture"
import { createAppFixture } from "./fixture/app"

test.each(["f", "ctrl+x f"])(
  "%s forks /btw through the captured parent boundary and focuses the child prompt",
  async (key) => {
    await using state = await tmpdir()
    const parentID = `ses_${crypto.randomUUID()}`
    const childID = `ses_${crypto.randomUUID()}`
    const model = { providerID: "demo", id: "first" }
    const base = {
      projectID: "project",
      agent: "build",
      model,
      location: { directory },
      cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      time: { created: 0, updated: 0 },
    }
    const parent = { ...base, id: parentID, title: "Parent session" }
    const child = {
      ...base,
      id: childID,
      title: "Fork child",
      fork: { sessionID: parentID, boundary: { type: "empty" } },
    }
    let payload: unknown
    let generated = 0
    const location = { directory, project: { id: "project", directory, canonical: directory } }
    await using app = await createAppFixture({
      state: state.path,
      config: { animations: false },
      args: { sessionID: parentID },
      fetch: async (url, request) => {
        if (url.pathname === "/api/location") return json(location)
        if (url.pathname === "/api/agent")
          return json({ location, data: [{ id: "build", mode: "primary", hidden: false, permissions: [] }] })
        if (url.pathname === "/api/provider") return json({ location, data: [{ id: "demo", name: "Demo" }] })
        if (url.pathname === "/api/model")
          return json({
            location,
            data: [{ ...model, name: "first model", variants: [], cost: [], time: { released: 0 } }],
          })
        if (url.pathname === `/api/session/${parentID}`) return json({ data: parent })
        if (url.pathname === `/api/session/${childID}`) return json({ data: child })
        if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
          return json({ data: [], cursor: {} })
        if (url.pathname === `/api/session/${parentID}/generate`) {
          generated++
          return json({ data: { text: "The answer", agent: "build", model } })
        }
        if (url.pathname === `/api/session/${parentID}/fork`) {
          payload = await request.json()
          return json({ data: child })
        }
      },
    })
    await app.ready
    await app.waitForFrame(
      (frame) =>
        frame.includes("Parent session") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
    )
    await app.mockInput.typeText("/btw Why this way?")
    app.mockInput.pressEscape()
    app.mockInput.pressEnter()
    await app.waitForFrame((frame) => frame.includes("The answer") && frame.includes("f fork"))
    if (key === "ctrl+x f") app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("f")
    await app.waitForFrame(
      (frame) => frame.includes("Fork child") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
    )
    expect(generated).toBe(1)
    expect(payload).toEqual({
      through: null,
      appended: { question: "Why this way?", answer: "The answer", agent: "build", model },
    })
  },
)

test("?/fork displays only fork help without executing the command", async () => {
  await using state = await tmpdir()
  const sessionID = `ses_${crypto.randomUUID()}`
  const session = {
    id: sessionID,
    projectID: "project",
    title: "Help fixture",
    location: { directory },
    cost: 0,
    tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
    time: { created: 0, updated: 0 },
  }
  let forks = 0
  const location = { directory, project: { id: "project", directory, canonical: directory } }
  await using app = await createAppFixture({
    state: state.path,
    config: { animations: false },
    args: { sessionID },
    fetch: (url) => {
      if (url.pathname === "/api/location") return json(location)
      if (url.pathname === `/api/session/${sessionID}`) return json({ data: session })
      if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
        return json({ data: [], cursor: {} })
      if (url.pathname === `/api/session/${sessionID}/fork`) {
        forks++
        return json({ data: session })
      }
    },
  })
  await app.ready
  await app.waitForFrame(
    (frame) => frame.includes("Help fixture") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
  )
  await app.mockInput.typeText("?/fork")
  app.mockInput.pressEnter()
  await app.waitForFrame((frame) => frame.includes("help · /fork") && frame.includes("Fork session"))
  expect(forks).toBe(0)
  app.mockInput.pressEscape()
  await app.waitForFrame(
    (frame) => !frame.includes("help · /fork") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
  )
})

test.each(["pending", "shown", "settings"] as const)(
  "%s side answer stays in its original session",
  async (phase) => {
    await using state = await tmpdir()
    const firstID = `ses_${crypto.randomUUID()}`
    const secondID = `ses_${crypto.randomUUID()}`
    const location = { directory, project: { id: "project", directory, canonical: directory } }
    const first = {
      id: firstID,
      projectID: "project",
      title: "First tab",
      location: { directory },
      cost: 0,
      tokens: { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } },
      time: { created: 0, updated: 0 },
    }
    const second = { ...first, id: secondID, title: "Second tab" }
    await mkdir(path.join(state.path, "test", "tui"), { recursive: true })
    await Bun.write(
      path.join(state.path, "test", "tui", "tabs.json"),
      JSON.stringify({
        global: { tabs: [], unread: {} },
        cwd: { [process.cwd()]: { tabs: [{ sessionID: firstID }, { sessionID: secondID }], unread: {} } },
      }),
    )
    const generated = Promise.withResolvers<void>()
    const release = Promise.withResolvers<void>()
    await using app = await createAppFixture({
      state: state.path,
      config: { animations: false, tabs: { mode: "on" } },
      args: { sessionID: firstID },
      fetch: async (url) => {
        if (url.pathname === "/api/location") return json(location)
        if (url.pathname === `/api/session/${firstID}`) return json({ data: first })
        if (url.pathname === `/api/session/${secondID}`) return json({ data: second })
        if (/^\/api\/session\/[^/]+\/(message|inbox|permission)$/.test(url.pathname))
          return json({ data: [], cursor: {} })
        if (url.pathname === `/api/session/${firstID}/generate`) {
          generated.resolve()
          await release.promise
          return json({
            data: { text: "Stale side answer", agent: "build", model: { providerID: "demo", id: "first" } },
          })
        }
      },
    })
    await app.ready
    await app.waitForFrame(
      (frame) => frame.includes("First tab") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
    )
    await app.mockInput.typeText("/btw Why?")
    app.mockInput.pressEscape()
    app.mockInput.pressEnter()
    await generated.promise
    if (phase === "settings") {
      await app.waitForFrame((frame) => frame.includes("⋯ /btw") && !frame.includes("› /btw Why?"))
      app.mockInput.pressKey("x", { ctrl: true })
      app.mockInput.pressKey(",")
      // The settings page lowercases its tab strip, so the marker is its lowercase tab, not a title.
      await app.waitForFrame((frame) => frame.includes("settings") && frame.includes("appearance"))
      release.resolve()
      await Bun.sleep(100)
      await app.renderOnce()
      expect(app.captureCharFrame()).toContain("settings")
      expect(app.captureCharFrame()).not.toContain("Stale side answer")
      app.mockInput.pressEscape()
      await app.waitForFrame(
        (frame) => frame.includes("First tab") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
      )
      expect(app.captureCharFrame()).not.toContain("Stale side answer")
      return
    }
    if (phase === "shown") {
      release.resolve()
      const frame = await app.waitForFrame((frame) => frame.includes("Stale side answer") && frame.includes("f fork"))
      expect(frame).toContain("c copy · f fork")
      expect(frame).toContain("esc close")
    }
    app.mockInput.pressKey("2", { ctrl: true })
    await app.waitForFrame(
      (frame) => frame.includes("Second tab") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
    )
    if (phase === "pending") {
      release.resolve()
      await app.waitForFrame((frame) => !frame.includes("/btw"))
    }
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("Stale side answer")
    app.mockInput.pressKey("1", { ctrl: true })
    await app.waitForFrame(
      (frame) => frame.includes("First tab") && app.renderer.currentFocusedRenderable instanceof TextareaRenderable,
    )
    expect(app.captureCharFrame()).not.toContain("Stale side answer")
  },
  15_000,
)
