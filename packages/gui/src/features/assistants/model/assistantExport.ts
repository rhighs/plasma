import { invoke } from "@tauri-apps/api/core"
import { save } from "@tauri-apps/plugin-dialog"
import { listAssistants } from "./assistant"
import { readAgentFile } from "./assistantFiles"

/** Explicit local backup only; no assistant body is sent to the Supercode server. */
export async function exportLocalAssistants(): Promise<boolean> {
  const path = await save({
    defaultPath: "supercode-local-assistants.json",
    filters: [{ name: "JSON", extensions: ["json"] }],
  })
  if (!path) return false

  const assistants = await Promise.all(
    listAssistants().map(async (assistant) => {
      const files = await invoke<{ soul: string | null; memory: string; topics: string[] }>("assistant_load", {
        assistant: assistant.id,
        legacyProject: assistant.legacyProject ?? null,
      })
      const notes = await Promise.all(
        [...files.topics.map((topic) => `memory/${topic}.md` as const), "memory/archive.md" as const].map(
          async (name) => [name, (await readAgentFile(assistant.id, name)).text] as const,
        ),
      )
      return {
        roster: assistant,
        files: {
          "SOUL.md": files.soul,
          "MEMORY.md": files.memory,
          "habits.json": (await readAgentFile(assistant.id, "habits.json")).text,
          ...Object.fromEntries(notes.filter((entry) => entry[1] !== null)),
        },
      }
    }),
  )
  await invoke("assistant_export", { path, content: JSON.stringify({ format: 1, assistants }, null, 2) })
  return true
}
