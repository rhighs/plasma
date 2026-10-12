/** @jsxImportSource @opentui/solid */
import { testRender } from "@opentui/solid"
import { MouseButton } from "@opentui/core"
import { expect, test } from "bun:test"
import { batch, createSignal } from "solid-js"
import { ConfigProvider, useConfig, type Info } from "../../src/config"
import {
  EMPTY_SESSION_TAB_STATUS,
  SessionTabs,
  type SessionTabsController,
  type SessionTabsStatus,
} from "../../src/component/session-tabs"
import { SPINNER_FRAMES } from "../../src/component/spinner-frames"
import { ClientProvider } from "../../src/context/client"
import { DataProvider } from "../../src/context/data"
import { LocationProvider } from "../../src/context/location"
import { Keymap } from "../../src/context/keymap"
import { RouteProvider } from "../../src/context/route"
import { TuiAppProvider } from "../../src/context/runtime"
import { SessionTabsProvider } from "../../src/context/session-tabs"
import { StorageProvider } from "../../src/context/storage"
import { ThemeProvider, useTheme } from "../../src/context/theme"
import { DialogProvider } from "../../src/ui/dialog"
import { ToastProvider } from "../../src/ui/toast"
import { emptyThemeSource, tmpdir } from "../fixture/fixture"
import { createApi, createEventStream, createFetch } from "../fixture/tui-client"
import { TestTuiContexts } from "../fixture/tui-environment"
import { createTuiResolvedConfig } from "../fixture/tui-runtime"

test("tabs show titles with a single status cell and underline the active one", async () => {
  await using temporary = await tmpdir()
  const [status, setStatus] = createSignal<SessionTabsStatus>(EMPTY_SESSION_TAB_STATUS)
  const [active, setActive] = createSignal("second")
  const [newTab, setNewTab] = createSignal(false)
  const settings: Info = { tabs: { mode: "on" } }
  const copied: string[] = []
  let config!: ReturnType<typeof useConfig>
  let theme!: ReturnType<typeof useTheme>
  function Colors() {
    config = useConfig()
    theme = useTheme()
    return null
  }
  const controller = {
    tabs: () => [
      { sessionID: "first", title: "First" },
      { sessionID: "second", title: "Second" },
    ],
    current: active,
    newTab,
    select(sessionID: string) {
      batch(() => {
        setActive(sessionID)
        if (sessionID === "first") setStatus((current) => ({ ...current, unread: undefined }))
      })
    },
    close() {},
    move() {},
    status: (sessionID: string) => (sessionID === "first" ? status() : EMPTY_SESSION_TAB_STATUS),
  } satisfies SessionTabsController
  const app = await testRender(
    () => (
      <TestTuiContexts
        paths={{ state: temporary.path }}
        clipboard={{
          read: async () => undefined,
          write: async (text) => {
            copied.push(text)
            return "copied"
          },
        }}
      >
        <TuiAppProvider value={{ name: "test", version: "test", channel: "test" }}>
          <StorageProvider>
            <ConfigProvider
              config={createTuiResolvedConfig(settings)}
              service={{
                get: async () => settings,
                update: async (update) => {
                  update(settings)
                  return settings
                },
              }}
            >
              <RouteProvider initialRoute={{ type: "home" }}>
                <ClientProvider api={createApi(createFetch(undefined, createEventStream()).fetch)}>
                  <DataProvider directory={temporary.path}>
                    <LocationProvider>
                      <SessionTabsProvider>
                        <ThemeProvider source={emptyThemeSource}>
                          <Colors />
                          <Keymap.Provider>
                            <ToastProvider>
                              <DialogProvider>
                                <box width="100%" height="100%">
                                  <SessionTabs controller={controller} animations={false} />
                                </box>
                              </DialogProvider>
                            </ToastProvider>
                          </Keymap.Provider>
                        </ThemeProvider>
                      </SessionTabsProvider>
                    </LocationProvider>
                  </DataProvider>
                </ClientProvider>
              </RouteProvider>
            </ConfigProvider>
          </StorageProvider>
        </TuiAppProvider>
      </TestTuiContexts>
    ),
    { width: 60, height: 10 },
  )

  try {
    app.renderer.start()
    await app.waitForFrame((frame) => frame.includes("  First") && frame.includes("  Second"))

    const rows = () => app.captureCharFrame().split("\n")
    const titleRow = () => rows().find((line) => line.includes("First"))!
    const titleColumn = titleRow().indexOf("First")
    // Titles start after the one-cell status column and its separating space.
    expect(titleColumn).toBe(2)
    expect(titleRow()).not.toContain("1 First")

    const states: { status: Partial<SessionTabsStatus>; label: string }[] = [
      { status: { busy: true }, label: SPINNER_FRAMES[0] },
      { status: { busy: true, attention: "question" }, label: "?" },
      { status: { busy: true, attention: "permission" }, label: "!" },
      { status: { unread: "activity" }, label: "\u2022" },
      { status: { unread: "error" }, label: "\u2022" },
      // Running outranks a stale unread mark: the tab is working again.
      { status: { busy: true, unread: "activity" }, label: SPINNER_FRAMES[0] },
      { status: {}, label: "" },
    ]
    for (const state of states) {
      setStatus({ ...EMPTY_SESSION_TAB_STATUS, ...state.status })
      await app.renderOnce()
      await app.waitForFrame((frame) => frame.includes(`${state.label} First`))
      // The status cell never moves the title: the column stays fixed across every state.
      expect(titleRow().indexOf("First")).toBe(titleColumn)
    }

    const indicatorColor = (label: string) =>
      app
        .captureSpans()
        .lines.flatMap((line) => line.spans)
        .find((span) => span.text.trim() === label)?.fg
    setStatus({ ...EMPTY_SESSION_TAB_STATUS, busy: true, attention: "permission" })
    await app.renderOnce()
    expect(indicatorColor("!")?.toInts()).toEqual(theme.text.attention.toInts())
    setStatus({ ...EMPTY_SESSION_TAB_STATUS, busy: true })
    await app.renderOnce()
    expect(indicatorColor(SPINNER_FRAMES[0])?.toInts()).toEqual(theme.text.activity.toInts())
    setStatus({ ...EMPTY_SESSION_TAB_STATUS, unread: "error" })
    await app.renderOnce()
    expect(indicatorColor("\u2022")?.toInts()).toEqual(theme.text.feedback.error.base.toInts())

    // The second tab is active, so only its title carries the underline.
    setStatus(EMPTY_SESSION_TAB_STATUS)
    await app.renderOnce()
    const [titles, underlines] = rows()
    const underlineAt = (title: string) => {
      const column = titles!.indexOf(title)
      return underlines!.slice(column, column + title.length)
    }
    expect(underlineAt("Second")).toBe("─".repeat("Second".length))
    expect(underlineAt("First")).not.toContain("─")

    // Selecting the first tab moves the underline with it.
    await app.mockMouse.click(2, 0)
    await app.renderOnce()
    expect(active()).toBe("first")
    const [afterTitles, afterUnderlines] = rows()
    const firstColumn = afterTitles!.indexOf("First")
    expect(afterUnderlines!.slice(firstColumn, firstColumn + "First".length)).toBe("─".repeat("First".length))

    // No numbered cells and no pulse background survive the restyle.
    setStatus({ ...EMPTY_SESSION_TAB_STATUS, busy: true })
    await app.renderOnce()
    expect(app.captureCharFrame()).not.toContain("1 First")
    const backgrounds = app
      .captureSpans()
      .lines[0]!.spans.flatMap((span) => Array.from({ length: span.width }, () => span.bg))
    expect(new Set(backgrounds.map((color) => color?.toInts().join(","))).size).toBe(1)

    setStatus(EMPTY_SESSION_TAB_STATUS)
    setActive("second")
    await app.renderOnce()
    const row = rows().findIndex((line) => line.includes("First"))
    const column = rows()[row]!.indexOf("First")
    await app.mockMouse.click(column, row, MouseButton.RIGHT)
    await app.waitForFrame((frame) => frame.includes("Rename"))
    expect(rows()[row + 1]!.indexOf("Rename")).toBe(column + 1)
    expect(app.captureCharFrame()).toContain("Copy session ID")
    expect(app.captureCharFrame()).toContain("Close")
    expect(app.captureCharFrame()).not.toContain("Keep open")
    expect(active()).toBe("second")
    await app.mockMouse.click(column + 1, row + 2)
    expect(copied).toEqual(["first"])
    await app.waitForFrame((frame) => !frame.includes("Rename"))

    setNewTab(true)
    // The promoted new-session slot joins the strip as the active tab, underline and all.
    await app.waitForFrame((frame) => {
      const [titles, underlines] = frame.split("\n")
      const column = titles?.indexOf("New session") ?? -1
      return column >= 0 && underlines?.slice(column, column + "New session".length) === "─".repeat("New session".length)
    })
  } finally {
    app.renderer.destroy()
  }
})
