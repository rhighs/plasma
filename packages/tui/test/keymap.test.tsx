/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { ConfigProvider } from "../src/config"
import { Keymap } from "../src/context/keymap"
import { createTuiResolvedConfig } from "./fixture/tui-runtime"

test("legacy page key aliases compile as page keys", async () => {
  let read = () => ({ up: "", down: "" })

  function Harness() {
    const shortcuts = Keymap.useShortcuts()
    Keymap.createLayer(() => ({
      commands: [
        { id: "session.page.up", run() {} },
        { id: "session.page.down", run() {} },
      ],
    }))
    read = () => ({
      up: shortcuts.get("session.page.up") ?? "",
      down: shortcuts.get("session.page.down") ?? "",
    })
    return <box />
  }

  const app = await testRender(() => (
    <ConfigProvider
      config={createTuiResolvedConfig({
        keybinds: {
          "session.page.up": "pgup",
          "session.page.down": "pgdown",
        },
      })}
    >
      <Keymap.Provider>
        <Harness />
      </Keymap.Provider>
    </ConfigProvider>
  ))
  try {
    expect(read()).toEqual({ up: "pgup", down: "pgdn" })
  } finally {
    app.renderer.destroy()
  }
})

test("formats navigation keys as arrows", async () => {
  let read = () => ({}) as Record<string, string>
  const commands = ["session.parent", "session.child.next"]

  function Harness() {
    const shortcuts = Keymap.useShortcuts()
    Keymap.createLayer(() => ({
      commands: [
        { id: "session.parent", run() {} },
        { id: "session.child.next", bind: "right", run() {} },
      ],
    }))
    read = () => Object.fromEntries(commands.map((id) => [id, shortcuts.get(id) ?? ""]))
    return <box />
  }

  const app = await testRender(() => (
    <ConfigProvider config={createTuiResolvedConfig()}>
      <Keymap.Provider>
        <Harness />
      </Keymap.Provider>
    </ConfigProvider>
  ))
  try {
    expect(read()).toEqual({
      "session.parent": "↑",
      "session.child.next": "→",
    })
  } finally {
    app.renderer.destroy()
  }
})

test("returns every formatted command shortcut", async () => {
  let read = () => [] as readonly string[]

  function Harness() {
    const shortcuts = Keymap.useShortcuts()
    Keymap.createLayer(() => ({
      commands: [{ id: "demo.command", bind: "x,y", run() {} }],
    }))
    read = () => shortcuts.list("demo.command")
    return <box />
  }

  const app = await testRender(() => (
    <ConfigProvider config={createTuiResolvedConfig()}>
      <Keymap.Provider>
        <Harness />
      </Keymap.Provider>
    </ConfigProvider>
  ))
  try {
    expect(read()).toEqual(["x", "y"])
  } finally {
    app.renderer.destroy()
  }
})

test("global commands stay reachable when the mode changes", async () => {
  const calls: string[] = []
  let exercise = () => {}

  function Harness() {
    const keymap = Keymap.use()
    Keymap.createLayer(() => ({
      mode: "global",
      commands: [{ id: "session.list", run: () => void calls.push("global") }],
    }))
    Keymap.createLayer(() => ({
      commands: [{ id: "model.list", run: () => void calls.push("base") }],
    }))

    exercise = () => {
      keymap.dispatch("session.list")
      keymap.dispatch("model.list")
      const pop = keymap.mode.push("question")
      keymap.dispatch("session.list")
      keymap.dispatch("model.list")
      pop()
    }
    return <box />
  }

  const app = await testRender(() => (
    <ConfigProvider config={createTuiResolvedConfig()}>
      <Keymap.Provider>
        <Harness />
      </Keymap.Provider>
    </ConfigProvider>
  ))
  try {
    exercise()
    expect(calls).toEqual(["global", "base", "global"])
  } finally {
    app.renderer.destroy()
  }
})

test("leader then comma opens settings", async () => {
  let opened = 0
  let label = () => ""

  function Harness() {
    const shortcuts = Keymap.useShortcuts()
    Keymap.createLayer(() => ({
      commands: [{ id: "supercode.settings", run: () => void opened++ }],
    }))
    label = () => shortcuts.get("supercode.settings") ?? ""
    return <box />
  }

  const app = await testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <Keymap.Provider>
          <Harness />
        </Keymap.Provider>
      </ConfigProvider>
    ),
    { kittyKeyboard: true },
  )
  try {
    expect(label()).toBe("ctrl+x ,")
    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey(",")
    await app.waitFor(() => opened === 1)
  } finally {
    app.renderer.destroy()
  }
})

test("leader d reaches review while conversations keeps its own key", async () => {
  const calls: string[] = []

  // Two equal-priority layers mirror the plugin layout that once collided on leader d.
  function Harness() {
    Keymap.createLayer(() => ({
      commands: [{ id: "conversations.open", run: () => void calls.push("conversations") }],
    }))
    Keymap.createLayer(() => ({
      commands: [{ id: "review.open", run: () => void calls.push("review") }],
    }))
    return <box />
  }

  const app = await testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <Keymap.Provider>
          <Harness />
        </Keymap.Provider>
      </ConfigProvider>
    ),
    { kittyKeyboard: true },
  )
  try {
    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("d")
    await app.waitFor(() => calls.length === 1)
    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("v")
    await app.waitFor(() => calls.length === 2)
    expect(calls).toEqual(["review", "conversations"])
  } finally {
    app.renderer.destroy()
  }
})

test("queued prompts use leader shift+p while exit keeps leader q", async () => {
  const calls: string[] = []
  let read = () => ({}) as Record<string, string>

  function Harness() {
    const shortcuts = Keymap.useShortcuts()
    Keymap.createLayer(() => ({
      mode: "global",
      commands: [
        { id: "app.exit", run: () => void calls.push("exit") },
        { id: "session.queued_prompts", run: () => void calls.push("queue") },
        { id: "session.toggle.thinking", run: () => void calls.push("thinking") },
      ],
    }))
    read = () => ({
      exit: shortcuts.all("app.exit") ?? "",
      queue: shortcuts.get("session.queued_prompts") ?? "",
      thinking: shortcuts.get("session.toggle.thinking") ?? "",
    })
    return <box />
  }

  const app = await testRender(
    () => (
      <ConfigProvider config={createTuiResolvedConfig()}>
        <Keymap.Provider>
          <Harness />
        </Keymap.Provider>
      </ConfigProvider>
    ),
    { kittyKeyboard: true },
  )
  try {
    expect(read()).toEqual({ exit: "ctrl+d, ctrl+x q", queue: "ctrl+x shift+p", thinking: "ctrl+x shift+t" })

    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("q")
    await app.waitFor(() => calls.length === 1)
    expect(calls).toEqual(["exit"])

    // Leader p belongs to the workflow graph and must not reach the queue.
    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("p")
    app.mockInput.pressKey("escape")
    await app.renderOnce()
    expect(calls).toEqual(["exit"])

    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("P", { shift: true })
    await app.waitFor(() => calls.length === 2)
    app.mockInput.pressKey("x", { ctrl: true })
    app.mockInput.pressKey("T", { shift: true })
    await app.waitFor(() => calls.length === 3)
    expect(calls).toEqual(["exit", "queue", "thinking"])
  } finally {
    app.renderer.destroy()
  }
})
