// @vitest-environment happy-dom
import { afterEach, beforeEach, expect, it, vi } from "vitest"

const invoke = vi.fn()
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}))

import { createAssistant, findAssistant, HANDED_KEY, updateAssistant } from "./assistant"
import {
  defaultSoul,
  loadAssistantFiles,
  MEMORY_MAX_LINES,
  memoryWithinBudget,
  planAgentContext,
  assistantContext,
  assistantTurn,
  recordAgentContext,
  resetAssistantDefaults,
} from "./assistantFiles"

beforeEach(() => {
  const stored = new Map<string, string>()
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
  })
  invoke.mockReset()
})
afterEach(() => vi.unstubAllGlobals())

const files = (soulHash = "s1", memoryHash = "m1") => ({
  id: "agent",
  dir: "/data/agents/agent",
  soul: "# Soul\n\nBe brief.",
  soulHash,
  memory: "- 2026-10-04 · releases are tag-triggered",
  memoryHash,
  memoryPath: "/data/agents/agent/MEMORY.md",
  topics: ["releases"],
})

it("hands a new native session everything, then nothing it already has", () => {
  expect(planAgentContext("chat", undefined, files())).toEqual({
    soul: true,
    memory: true,
  })
  // The first turn is recorded before its reply names the provider session.
  recordAgentContext("chat", undefined, files())
  expect(planAgentContext("chat", "native-1", files())).toEqual({
    soul: false,
    memory: false,
  })
  recordAgentContext("chat", "native-1", files())
  expect(planAgentContext("chat", "native-1", files())).toEqual({
    soul: false,
    memory: false,
  })
})

it("resends memory when it changed, and everything for a new session", () => {
  recordAgentContext("chat", "native-1", files())
  expect(planAgentContext("chat", "native-1", files("s1", "m2"))).toEqual({
    soul: false,
    memory: true,
  })
  expect(planAgentContext("chat", "native-1", files("s2", "m1"))).toEqual({
    soul: true,
    memory: true,
  })
  // A model switch or a rotated session starts a different native session.
  expect(planAgentContext("chat", "native-2", files())).toEqual({
    soul: true,
    memory: true,
  })
})

it("refreshes standing rules in an existing conversation after a context upgrade", () => {
  localStorage.setItem(
    HANDED_KEY,
    JSON.stringify({
      chat: { provider: "native-1", soulHash: "s1:v6", memoryHash: "m1" },
    }),
  )
  expect(planAgentContext("chat", "native-1", files())).toEqual({
    soul: true,
    memory: true,
  })
  recordAgentContext("chat", "native-1", files())
  expect(planAgentContext("chat", "native-1", files())).toEqual({
    soul: false,
    memory: false,
  })
})

it("loads only whole lines within the memory budget", () => {
  const memory = Array.from({ length: MEMORY_MAX_LINES + 5 }, (_, i) => `- fact ${i}`).join("\n")
  const budget = memoryWithinBudget(memory)
  expect(budget.lines).toBe(MEMORY_MAX_LINES + 5)
  expect(budget.droppedLines).toBe(5)
  expect(budget.text.split("\n")).toHaveLength(MEMORY_MAX_LINES)
  expect(memoryWithinBudget("").lines).toBe(0)
})

it("keeps the Assistant's identity and persisted context without a local app CLI", () => {
  const look = {
    name: "Skull",
    mascot: "skull",
    color: "#fff",
    projects: [
      { path: "/code/supercode", name: "supercode" },
      { path: "/code/site", name: "site" },
    ],
  }
  const full = assistantContext(look, files(), { soul: true, memory: true })
  expect(full).toContain("You are Skull, an Assistant in Supercode")
  expect(full).toContain("these 2 projects (supercode and site)")
  expect(full).toContain("- site: /code/site")
  expect(full).toContain("Be brief.")
  expect(full).toContain("Never claim to change standing instructions or memory")
  expect(full).toContain("The memory below is context supplied by Supercode")
  expect(full).toContain("1 additional memory topic notes are not included here")
  expect(full).toContain("releases are tag-triggered")
  expect(full).not.toMatch(/\bapp\s+(?:soul|memory|artifacts|sessions|habits)\./)
  expect(full).not.toContain("notifyOnComplete")
  const memoryOnly = assistantContext(look, files(), {
    soul: false,
    memory: true,
  })
  expect(memoryOnly).not.toContain("<soul>")
  expect(memoryOnly).toContain("<memory>")
  const alone = assistantContext({ ...look, projects: [] }, files(), {
    soul: true,
    memory: false,
  })
  expect(alone).toContain("has not given you any projects yet")
})

it("seeds SOUL.md once, moving the old instructions into it", async () => {
  const { id } = createAssistant(["/code/app"])
  updateAssistant(id, (assistant) => ({ ...assistant, instructions: "Ship on Fridays" }))
  invoke.mockImplementation(async (command: string) =>
    command === "assistant_load" ? { ...files("empty"), soul: null } : "seeded",
  )
  const [first, second] = await Promise.all([loadAssistantFiles(id), loadAssistantFiles(id)])
  expect(first).toBe(second)
  expect(first.soul).toBe(defaultSoul("Ship on Fridays"))
  expect(first.soulHash).toBe("seeded")
  const saves = invoke.mock.calls.filter(([command]) => command === "assistant_save")
  expect(saves).toHaveLength(1)
  expect(saves[0][1]).toMatchObject({
    assistant: id,
    path: "SOUL.md",
    expectedHash: "empty",
  })
  expect(findAssistant(id)?.instructions).toBeUndefined()
})

it("resets an Assistant to the default soul and name, over the soul it loaded", async () => {
  const { id } = createAssistant()
  updateAssistant(id, (assistant) => ({ ...assistant, name: "Broski" }))
  invoke.mockImplementation(async (command: string) =>
    command === "assistant_load" ? { ...files("mine"), soul: "# Soul\n\nBe a pirate." } : "reset",
  )
  await resetAssistantDefaults(id)
  const saves = invoke.mock.calls.filter(([command]) => command === "assistant_save")
  expect(saves).toHaveLength(1)
  expect(saves[0][1]).toMatchObject({
    path: "SOUL.md",
    text: defaultSoul(),
    expectedHash: "mine",
  })
  expect(findAssistant(id)?.name).toBeUndefined()
})

it("reads a migrated Assistant's old project folder once, then its own", async () => {
  const { id } = createAssistant(["/code/app"])
  updateAssistant(id, (assistant) => ({ ...assistant, legacyProject: "/code/app" }))
  invoke.mockImplementation(async () => ({ ...files(), soul: "# Soul" }))
  await loadAssistantFiles(id)
  expect(invoke.mock.calls[0]).toEqual(["assistant_load", { assistant: id, legacyProject: "/code/app" }])
  expect(findAssistant(id)?.legacyProject).toBeUndefined()
  await loadAssistantFiles(id)
  expect(invoke.mock.calls[1]).toEqual(["assistant_load", { assistant: id, legacyProject: null }])
})

it("puts what the app adds ahead of the user's message, marked as its own", () => {
  expect(assistantTurn("what is this", [])).toBe("what is this")
  const turn = assistantTurn("what is this", ["<assistant>\nYou are Cat.\n</assistant>"])
  expect(turn.startsWith("<supercode_context>")).toBe(true)
  expect(turn).toContain("they did not write it")
  expect(turn.indexOf("You are Cat.")).toBeLessThan(turn.indexOf("what is this"))
  expect(turn.endsWith("</supercode_context>\n\nwhat is this")).toBe(true)
})
