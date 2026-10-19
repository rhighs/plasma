// @vitest-environment happy-dom
import { invoke } from "@tauri-apps/api/core"
import { save } from "@tauri-apps/plugin-dialog"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { createAssistant } from "./assistant"
import { exportLocalAssistants } from "./assistantExport"

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }))
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }))

beforeEach(() => {
  const data = new Map<string, string>()
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => data.set(key, value),
    removeItem: (key: string) => data.delete(key),
  })
  vi.mocked(invoke).mockReset()
  vi.mocked(save).mockReset()
})

afterEach(() => vi.unstubAllGlobals())

it("does not read or export private data when the operator cancels", async () => {
  createAssistant()
  vi.mocked(save).mockResolvedValue(null)
  expect(await exportLocalAssistants()).toBe(false)
  expect(invoke).not.toHaveBeenCalled()
})

it("exports local roster, standing instructions, memory, habits and all topic/archived notes without server calls", async () => {
  const assistant = createAssistant(["/project"])
  vi.mocked(save).mockResolvedValue("/chosen/private-export.json")
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "assistant_load")
      return { soul: "standing instructions", memory: "private memory", topics: ["gateway"] }
    if (command === "assistant_read")
      return {
        text:
          args?.path === "habits.json"
            ? "scheduled habit"
            : args?.path === "memory/gateway.md"
              ? "topic note"
              : "archived note",
        hash: "hash",
      }
    if (command === "assistant_export") return undefined
    throw new Error(`Unexpected command: ${command}`)
  })

  expect(await exportLocalAssistants()).toBe(true)
  const exportCall = vi.mocked(invoke).mock.calls.find(([command]) => command === "assistant_export")
  expect(exportCall?.[1]?.path).toBe("/chosen/private-export.json")
  const backup = JSON.parse(String(exportCall?.[1]?.content))
  expect(backup).toEqual({
    format: 1,
    assistants: [
      {
        roster: expect.objectContaining({ id: assistant.id, projects: ["/project"] }),
        files: {
          "SOUL.md": "standing instructions",
          "MEMORY.md": "private memory",
          "habits.json": "scheduled habit",
          "memory/gateway.md": "topic note",
          "memory/archive.md": "archived note",
        },
      },
    ],
  })
  expect(
    vi
      .mocked(invoke)
      .mock.calls.map(([command]) => command)
      .sort(),
  ).toEqual(["assistant_export", "assistant_load", "assistant_read", "assistant_read", "assistant_read"])
  expect(JSON.stringify(backup)).not.toContain("memoryPath")
  expect(JSON.stringify(backup)).not.toContain("/chosen/private-export.json")
})

it("fails without exporting a partial backup when a private note cannot be read", async () => {
  createAssistant()
  vi.mocked(save).mockResolvedValue("/chosen/backup.json")
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "assistant_load") return { soul: null, memory: "", topics: [] }
    throw new Error("private read failed")
  })
  await expect(exportLocalAssistants()).rejects.toThrow("private read failed")
  expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).not.toContain("assistant_export")
})
