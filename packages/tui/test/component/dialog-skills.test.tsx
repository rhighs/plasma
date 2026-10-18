/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { onMount } from "solid-js"
import { DialogSkills } from "../../src/component/dialog-skills"
import { ConfigProvider } from "../../src/config"
import type { ClipboardService } from "../../src/context/clipboard"
import { ClientProvider } from "../../src/context/client"
import { DataProvider, useData } from "../../src/context/data"
import { Keymap } from "../../src/context/keymap"
import { LocationProvider } from "../../src/context/location"
import { ThemeProvider } from "../../src/context/theme"
import { DialogProvider, DialogSheet, useDialog } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { createAppFixture } from "../fixture/app"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { markSelected } from "../fixture/selection"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"
import { createApi, createEventStream, createFetch, directory, json } from "../fixture/tui-client"

const demoDirectory = "/tmp/supercode/demo"
const location = {
  directory: demoDirectory,
  project: { id: "proj_test", directory: demoDirectory, canonical: demoDirectory },
}

const skills = [
  {
    id: "deck",
    name: "Deck",
    description: "Design review decks",
    path: "/tmp/supercode/home/.claude/plugins/marketplace/deck/skills/deck/SKILL.md",
    content: "# Deck",
    usage: { loads: 0 },
  },
  {
    id: "effect",
    name: "Effect",
    description: "Effect guidance for sessions",
    path: "/tmp/supercode/home/.config/supercode/skills/effect/SKILL.md",
    content: "# Effect",
    usage: { loads: 12, lastUsedAt: Date.now() - 3 * 60 * 60 * 1000, lastCaller: "tool" },
  },
  {
    id: "release",
    name: "Release notes",
    description: "Draft the release notes post",
    path: "/tmp/supercode/demo/.supercode/skills/release/SKILL.md",
    content: "# Release",
    usage: { loads: 1, lastUsedAt: Date.now() - 30_000, lastCaller: "user" },
  },
]

async function renderSkills(options: { skills?: unknown[]; clipboard?: ClipboardService } = {}) {
  const events = createEventStream()
  const calls = createFetch((url) => {
    if (url.pathname === "/api/location") return json(location)
    if (url.pathname === "/api/skill") return json({ location, data: options.skills ?? skills })
  }, events)

  function Probe() {
    const data = useData()
    const dialog = useDialog()
    onMount(() => {
      void data.location.skill.sync().then(() => dialog.replace(() => <DialogSkills />))
    })
    return null
  }

  const app = await testRender(
    () => (
      <TestTuiContexts directory={demoDirectory} clipboard={options.clipboard}>
        <ConfigProvider config={createTuiResolvedConfig()}>
          <Keymap.Provider>
            <ToastProvider>
              <ClientProvider api={createApi(calls.fetch)}>
                <DataProvider directory={demoDirectory}>
                  <LocationProvider>
                    <ThemeProvider source={emptyThemeSource}>
                      <DialogProvider>
                        <Probe />
                        <DialogSheet />
                      </DialogProvider>
                    </ThemeProvider>
                  </LocationProvider>
                </DataProvider>
              </ClientProvider>
            </ToastProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 120, height: 32, kittyKeyboard: true },
  )
  app.renderer.start()
  return app
}

async function waitFor(condition: () => boolean) {
  for (let attempt = 0; attempt < 200 && !condition(); attempt++) await Bun.sleep(10)
  expect(condition()).toBe(true)
}

test("lists every skill with its scope, path and usage", async () => {
  const app = await renderSkills()
  try {
    await app.waitForFrame((frame) => frame.includes("Effect"))
    const frame = app.captureCharFrame()
    for (const name of ["Deck", "Effect", "Release notes"]) expect(frame).toContain(name)
    expect(frame).toContain("12 loads · used 3h ago · via tool")
    expect(frame).toContain("1 load · used just now · via user")
    expect(frame).toContain("never used")
    expect(frame).toContain("global · ~/.config/supercode/skills/effect/SKILL.md")
    expect(frame).toContain("project · /tmp/supercode/demo/.supercode/skills/release/SKILL.md")
    expect(frame).toContain("plugin · ~/.claude/plugins/marketplace/deck/skills/deck/SKILL.md")
    expect(frame).toContain("ctrl+y copy path")
  } finally {
    app.renderer.destroy()
  }
})

test("search narrows by name and by description", async () => {
  const app = await renderSkills()
  try {
    await app.waitForFrame((frame) => frame.includes("Effect"))
    await app.mockInput.typeText("eff")
    await app.waitForFrame((frame) => frame.includes("Effect") && !frame.includes("Release notes"))
    expect(app.captureCharFrame()).not.toContain("Deck")

    for (const _ of "eff") app.mockInput.pressBackspace()
    await app.waitForFrame((frame) => frame.includes("Deck") && frame.includes("Release notes"))
    await app.mockInput.typeText("draft")
    await app.waitForFrame((frame) => frame.includes("Release notes") && !frame.includes("Effect"))
    expect(app.captureCharFrame()).not.toContain("Deck")
  } finally {
    app.renderer.destroy()
  }
})

test("a query that matches nothing shows the no-match state", async () => {
  const app = await renderSkills()
  try {
    await app.waitForFrame((frame) => frame.includes("Effect"))
    await app.mockInput.typeText("zzqx")
    await app.waitForFrame((frame) => frame.includes("No skills match the search"))
  } finally {
    app.renderer.destroy()
  }
})

test("an empty install shows the empty state", async () => {
  const app = await renderSkills({ skills: [] })
  try {
    await app.waitForFrame((frame) => frame.includes("No skills installed"))
    const frame = app.captureCharFrame()
    expect(frame).not.toContain("never used")
    expect(frame).not.toContain("global ·")
  } finally {
    app.renderer.destroy()
  }
})

test("ctrl+y copies the selected skill's path", async () => {
  const writes: string[] = []
  const app = await renderSkills({
    clipboard: {
      async read() {
        return undefined
      },
      async write(text) {
        writes.push(text)
        return "copied"
      },
    },
  })
  try {
    await app.waitForFrame((frame) => frame.includes("Effect"))
    app.mockInput.pressKey("y", { ctrl: true })
    await waitFor(() => writes.length === 1)
    expect(writes).toEqual([skills[0]!.path])
  } finally {
    app.renderer.destroy()
  }
})

test("opens from the command palette", async () => {
  await using state = await tmpdir()
  await using setup = await createAppFixture({
    state: state.path,
    config: { animations: false, tabs: { enabled: false } },
    fetch: (url) => {
      if (url.pathname === "/api/skill")
        return json({
          location: { directory, project: { id: "proj_test", directory, canonical: directory } },
          data: [skills[1]],
        })
    },
  })
  await setup.ready
  await setup.waitForFrame((frame) => /^(?:\s*│)?\s*› /m.test(frame))

  setup.mockInput.pressKey("p", { ctrl: true })
  await setup.waitForFrame((frame) => frame.includes("commands"))
  // "skills" also matches the General setting row and the prompt.skills keybind row;
  // walk to the command row, which is the only one in the Prompt group.
  const selected = () =>
    markSelected(setup.captureSpans())
      .split("\n")
      .find((line) => line.includes("▸"))
  await setup.mockInput.typeText("skills")
  await setup.waitForFrame(() => selected() !== undefined)
  for (let step = 0; step < 20 && !selected()?.includes("Prompt"); step++) {
    setup.mockInput.pressArrow("down")
    await setup.renderOnce()
  }
  expect(selected()).toContain("Prompt")
  setup.mockInput.pressEnter()
  await setup.waitForFrame((frame) => frame.includes("Effect") && frame.includes("12 loads"))
})
