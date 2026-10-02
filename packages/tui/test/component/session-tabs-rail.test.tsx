/** @jsxImportSource @opentui/solid */
import { TextAttributes } from "@opentui/core"
import { testRender } from "@opentui/solid"
import { expect, test } from "bun:test"
import { createSignal } from "solid-js"
import { ConfigProvider } from "../../src/config"
import {
  EMPTY_SESSION_TAB_STATUS,
  SessionTabs,
  type SessionTabsController,
  type SessionTabsStatus,
} from "../../src/component/session-tabs"
import { moveSessionTab, sessionTabNeedsYou, type SessionTab } from "../../src/context/session-tabs-model"
import { Keymap } from "../../src/context/keymap"
import { ThemeProvider } from "../../src/context/theme"
import { SPINNER_FRAMES } from "../../src/component/spinner-frames"
import { SESSION_SIDEBAR_WIDTH, SESSION_TABS_COMPACT_WIDTH } from "../../src/ui/layout"
import { emptyThemeSource } from "../fixture/fixture"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

test("a failed tab is not counted as done", () => {
  expect(sessionTabNeedsYou([{ attention: false, unread: "error", busy: false }])).toEqual({
    permission: 0,
    question: 0,
    done: 0,
  })
  expect(sessionTabNeedsYou([{ attention: false, unread: "activity", busy: false }]).done).toBe(1)
})

test("compact rail renders and controls session tabs", async () => {
  const [active, setActive] = createSignal("first")
  const [items, setItems] = createSignal<SessionTab[]>([
    { sessionID: "first", title: "First session" },
    { sessionID: "second", title: "Second session" },
    { sessionID: "third", title: "Third session" },
  ])
  const [status, setStatus] = createSignal(EMPTY_SESSION_TAB_STATUS)
  const [indicators, setIndicators] = createSignal<"status" | "numbers">("status")
  const [searches, setSearches] = createSignal(0)
  const controller = {
    tabs: items,
    current: active,
    add() {},
    search: () => setSearches((value) => value + 1),
    select: setActive,
    close() {},
    move(sessionID: string, index: number) {
      setItems((items) => moveSessionTab(items, sessionID, index))
    },
    detail: () => "project-alpha",
    status: (sessionID: string) => (sessionID === "second" ? status() : EMPTY_SESSION_TAB_STATUS),
  } satisfies SessionTabsController
  const app = await testRender(
    () => (
      <TestTuiContexts>
        <ConfigProvider config={createTuiResolvedConfig({ tabs: { indicators: "status" } })}>
          <Keymap.Provider>
            <ThemeProvider source={emptyThemeSource}>
              <box width="100%" height="100%" flexDirection="row">
                <SessionTabs
                  controller={controller}
                  orientation="vertical"
                  animations={false}
                  indicators={indicators()}
                  width={SESSION_TABS_COMPACT_WIDTH}
                />
                <text>transcript</text>
              </box>
            </ThemeProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 80, height: 24 },
  )

  try {
    app.renderer.start()
    await app.waitForFrame((frame) => frame.includes("  F  ") && frame.includes("  S  "))
    expect(
      app
        .captureCharFrame()
        .split("\n")
        .slice(0, 11)
        .map((line) => line.slice(0, 5)),
    ).toEqual([
      "──── ",
      "  ⌕  ",
      "──── ",
      "  F  ",
      "     ",
      "  S  ",
      "     ",
      "  T  ",
      "     ",
      "  +  ",
      "     ",
    ])
    expect(app.captureCharFrame().split("\n")[0].indexOf("transcript")).toBe(5)
    expect(app.captureCharFrame()).not.toContain("First session")
    expect(
      app.captureSpans().lines[3].spans.find((span) => span.text.trim() === "F")!.attributes & TextAttributes.BOLD,
    ).toBe(0)

    setStatus({ ...EMPTY_SESSION_TAB_STATUS, busy: true })
    await app.waitForFrame((frame) => frame.split("\n")[5].slice(0, 5).trim() === SPINNER_FRAMES[0])
    setStatus({ ...EMPTY_SESSION_TAB_STATUS, busy: true, attention: "question" })
    await app.waitForFrame((frame) => frame.split("\n")[5].slice(0, 5).trim() === "?")

    setIndicators("numbers")
    await app.waitForFrame((frame) => frame.split("\n")[5].slice(0, 5).trim() === "2")
    expect([3, 5, 7].map((row) => app.captureCharFrame().split("\n")[row].slice(0, 5).trim())).toEqual([
      "1",
      "2",
      "3",
    ])
    setIndicators("status")
    setStatus(EMPTY_SESSION_TAB_STATUS)

    await app.mockMouse.moveTo(2, 5)
    await app.waitForFrame((frame) => frame.includes("Second session") && frame.includes("project-alpha"))
    expect(active()).toBe("first")
    await app.mockMouse.moveTo(10, 0)
    await app.waitForFrame((frame) => !frame.includes("Second session"))

    await app.mockMouse.click(2, 1)
    expect(searches()).toBe(1)
    await app.mockMouse.drag(2, 3, 2, 7)
    expect(items().map((tab) => tab.sessionID)).toEqual(["second", "third", "first"])

    setItems(Array.from({ length: 40 }, (_, index) => ({ sessionID: `tab-${index + 1}`, title: `Session ${index + 1}` })))
    setActive("tab-40")
    setIndicators("numbers")
    await app.waitForFrame((frame) => frame.split("\n").some((line) => line.slice(0, 5).trim() === "40"))
  } finally {
    app.renderer.destroy()
  }
})

const needsYouRender = (controller: SessionTabsController, width: number) =>
  testRender(
    () => (
      <TestTuiContexts>
        <ConfigProvider config={createTuiResolvedConfig({ tabs: { indicators: "status" } })}>
          <Keymap.Provider>
            <ThemeProvider source={emptyThemeSource}>
              <box width="100%" height="100%" flexDirection="row">
                <SessionTabs controller={controller} orientation="vertical" animations={false} width={width} />
                <text>transcript</text>
              </box>
            </ThemeProvider>
          </Keymap.Provider>
        </ConfigProvider>
      </TestTuiContexts>
    ),
    { width: 80, height: 24 },
  )

test("rail shows a needs-you line only when a tab waits", async () => {
  const [items, setItems] = createSignal<SessionTab[]>([
    { sessionID: "first", title: "First session" },
    { sessionID: "second", title: "Second session" },
  ])
  const [statuses, setStatuses] = createSignal<Record<string, Partial<SessionTabsStatus>>>({})
  const controller = {
    tabs: items,
    current: () => "first",
    add() {},
    select() {},
    close() {},
    move() {},
    status: (sessionID: string) => ({ ...EMPTY_SESSION_TAB_STATUS, ...statuses()[sessionID] }),
  } satisfies SessionTabsController
  const app = await needsYouRender(controller, SESSION_SIDEBAR_WIDTH)

  try {
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("permission")

    setItems([{ sessionID: "first", title: "First session" }])
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("permission")

    setItems([
      { sessionID: "first", title: "First session" },
      { sessionID: "second", title: "Second session" },
    ])
    setStatuses({ first: { attention: "permission" }, second: { unread: "activity" } })
    await app.waitForFrame((frame) => frame.includes("1 permission · 1 done"))
    expect(app.captureCharFrame()).toContain("alt+shift+↑↓")

    setStatuses({})
    await app.waitForFrame((frame) => !frame.includes("1 permission"))
  } finally {
    app.renderer.destroy()
  }
})

test("compact rail marks waiting tabs without labels", async () => {
  const items: SessionTab[] = [
    { sessionID: "first", title: "First session" },
    { sessionID: "second", title: "Second session" },
  ]
  const controller = {
    tabs: () => items,
    current: () => "first",
    add() {},
    select() {},
    close() {},
    move() {},
    status: (sessionID: string) =>
      sessionID === "first"
        ? { ...EMPTY_SESSION_TAB_STATUS, attention: "permission" as const }
        : { ...EMPTY_SESSION_TAB_STATUS, unread: "activity" as const },
  } satisfies SessionTabsController
  const app = await needsYouRender(controller, SESSION_TABS_COMPACT_WIDTH)

  try {
    await app.waitForFrame((frame) => frame.includes("1!1•"))
  } finally {
    app.renderer.destroy()
  }
})
