// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import {
  loadAssistantsEnabled,
  loadClaudeHooks,
  loadCloseToTray,
  loadComposerRunner,
  loadLiveAgentsEnabled,
  loadNotesEnabled,
  loadTabAnimationsEnabled,
  saveAssistantsEnabled,
  saveClaudeHooks,
  saveCloseToTray,
  saveComposerRunner,
  saveLiveAgentsEnabled,
  saveNotesEnabled,
  saveTabAnimationsEnabled,
} from "./settings"
import {
  BODY_GLASS_DEFAULT,
  loadBodyGlass,
  loadProjectRailOpen,
  loadSessionSidebarOpen,
  loadTranscriptAnchor,
  saveBodyGlass,
  saveProjectRailOpen,
  saveSessionSidebarOpen,
  saveTranscriptAnchor,
} from "./appearance"

const platform = vi.hoisted(() => ({ isWindows: true }))
vi.mock("../../../platform/tauri/platform", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../platform/tauri/platform")>()),
  get IS_WIN() {
    return platform.isWindows
  },
}))

function memoryStorage(): Storage {
  const values = new Map<string, string>()
  return {
    get length() {
      return values.size
    },
    clear: () => values.clear(),
    getItem: (key) => values.get(key) ?? null,
    key: (index) => [...values.keys()][index] ?? null,
    removeItem: (key) => values.delete(key),
    setItem: (key, value) => {
      values.set(key, value)
    },
  }
}

beforeEach(() => {
  vi.stubGlobal("localStorage", memoryStorage())
  platform.isWindows = true
})

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe.each([
  ["supercode.tabAnimationsEnabled", loadTabAnimationsEnabled, saveTabAnimationsEnabled, false, undefined],
  ["supercode.composerRunner", loadComposerRunner, saveComposerRunner, true, "supercode:composer-runner-change"],
  ["supercode.notesEnabled", loadNotesEnabled, saveNotesEnabled, true, "supercode:notes-enabled-change"],
  [
    "supercode.liveAgentsEnabled",
    loadLiveAgentsEnabled,
    saveLiveAgentsEnabled,
    true,
    "supercode:live-agents-enabled-change",
  ],
  [
    "supercode.assistantsEnabled",
    loadAssistantsEnabled,
    saveAssistantsEnabled,
    true,
    "supercode:assistants-enabled-change",
  ],
  ["supercode.closeToTray", loadCloseToTray, saveCloseToTray, true, undefined],
  ["supercode.claudeHooks", loadClaudeHooks, saveClaudeHooks, true, undefined],
  ["supercode.bodyGlass", loadBodyGlass, saveBodyGlass, BODY_GLASS_DEFAULT, undefined],
  ["supercode.projectRailOpen", loadProjectRailOpen, saveProjectRailOpen, true, undefined],
  ["supercode.sessionSidebarOpen", loadSessionSidebarOpen, saveSessionSidebarOpen, true, undefined],
  ["supercode.transcriptAnchor", loadTranscriptAnchor, saveTranscriptAnchor, true, "supercode:transcriptanchorchange"],
] as const)("%s", (key, load, save, fallback, eventName) => {
  it("uses its default when unset or unreadable", () => {
    expect(load()).toBe(fallback)
    vi.spyOn(localStorage, "getItem").mockImplementation(() => {
      throw new Error("storage unavailable")
    })
    expect(load()).toBe(fallback)
  })

  it.each([
    ["1", true],
    ["true", true],
    ["0", false],
    ["false", false],
    ["", false],
    ["TRUE", false],
    [" true ", false],
    ["invalid", false],
  ] as const)("reads %j as %s", (stored, expected) => {
    localStorage.setItem(key, stored)
    expect(load()).toBe(expected)
  })

  it.each([false, true])("persists %s before notifying listeners", (value) => {
    const dispatch = vi.spyOn(window, "dispatchEvent")
    const listener = vi.fn((event: Event) => {
      expect((event as CustomEvent<boolean>).detail).toBe(value)
      expect(load()).toBe(value)
    })
    if (eventName) window.addEventListener(eventName, listener)
    try {
      save(value)
      expect(localStorage.getItem(key)).toBe(value ? "1" : "0")
      expect(localStorage.length).toBe(1)
      expect(load()).toBe(value)
      expect(dispatch).toHaveBeenCalledTimes(eventName ? 1 : 0)
      expect(listener).toHaveBeenCalledTimes(eventName ? 1 : 0)
    } finally {
      if (eventName) window.removeEventListener(eventName, listener)
    }
  })

  it("still emits its change event when writing fails", () => {
    const value = !fallback
    const dispatch = vi.spyOn(window, "dispatchEvent")
    vi.spyOn(localStorage, "setItem").mockImplementation(() => {
      throw new Error("storage quota exceeded")
    })

    expect(() => save(value)).not.toThrow()
    expect(load()).toBe(fallback)
    expect(dispatch).toHaveBeenCalledTimes(eventName ? 1 : 0)
    if (eventName) {
      expect(dispatch).toHaveBeenCalledWith(expect.objectContaining({ type: eventName, detail: value }))
    }
  })

  it("tolerates unavailable storage", () => {
    vi.stubGlobal("localStorage", undefined)
    expect(load()).toBe(fallback)
    expect(() => save(!fallback)).not.toThrow()
  })

  it("can persist without a window", () => {
    vi.stubGlobal("window", undefined)
    save(!fallback)
    expect(load()).toBe(!fallback)
  })
})

it("disables close-to-tray outside Windows without consulting storage", () => {
  platform.isWindows = false
  saveCloseToTray(true)
  const read = vi.spyOn(localStorage, "getItem")

  expect(loadCloseToTray()).toBe(false)
  expect(read).not.toHaveBeenCalled()
})
