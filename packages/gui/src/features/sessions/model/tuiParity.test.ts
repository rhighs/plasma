import { existsSync, readdirSync, readFileSync, statSync } from "node:fs"
import { join, resolve } from "node:path"
import { describe, expect, it } from "vitest"
import { BTW_COMMAND } from "./btw"
import { COMPACT_COMMAND } from "./compact"
import { GOAL_COMMAND } from "./goalCommand"
import { RUNTIME_SETTINGS_SURFACE, TUI_SLASH_PARITY } from "./tuiParity"

const src = resolve(__dirname, "../../..")
const root = resolve(src, "../../..")

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name)
    if (name === "node_modules") return []
    if (statSync(p).isDirectory()) return walk(p)
    return /\.tsx?$/.test(name) && !/\.test\./.test(name) ? [p] : []
  })
}

function tuiSlashNames() {
  const names = [resolve(root, "packages/tui/src"), resolve(root, "plugins")]
    .filter(existsSync)
    .flatMap(walk)
    .flatMap((f) => {
      const text = readFileSync(f, "utf8")
      const direct = [...text.matchAll(/slash:\s*\{\s*name:\s*"([a-z][a-z-]*)"/g)].map((m) => m[1])
      const scoped = [...text.matchAll(/\?\s*"(save-agent)"\s*:\s*"(save-agent-global)"/g)].flatMap((m) => [m[1], m[2]])
      return [...direct, ...scoped]
    })
  return [...new Set(names)].sort()
}

const composer: Record<string, string> = {
  compact: COMPACT_COMMAND.name,
  goal: GOAL_COMMAND.name,
  btw: BTW_COMMAND.name,
}

describe("TUI slash command parity", () => {
  const names = tuiSlashNames()

  it("discovers the TUI slash commands", () => {
    expect(names.length).toBeGreaterThan(30)
    expect(names).toContain("compact")
    expect(names).toContain("save-agent-global")
  })

  it("classifies every TUI slash command and nothing stale", () => {
    expect(Object.keys(TUI_SLASH_PARITY).sort()).toEqual(names)
  })

  it("backs each composer entry with a real composer command", () => {
    Object.entries(TUI_SLASH_PARITY).forEach(([name, entry]) => {
      if (entry.kind === "composer") expect(composer[name]).toBe(entry.name)
    })
  })

  it("backs each surface entry with a present GUI component", () => {
    Object.entries(TUI_SLASH_PARITY).forEach(([name, entry]) => {
      if (entry.kind !== "surface") return
      const file = resolve(src, entry.file)
      expect(existsSync(file), `${name}: ${entry.file}`).toBe(true)
      expect(readFileSync(file, "utf8"), `${name}: ${entry.marker}`).toContain(entry.marker)
    })
  })

  it("documents every exemption and tracks every gap", () => {
    Object.entries(TUI_SLASH_PARITY).forEach(([name, entry]) => {
      if (entry.kind === "exempt") expect(entry.reason.length, name).toBeGreaterThan(10)
      if (entry.kind === "gap") expect(entry.ticket, name).toMatch(/^END-\d+$/)
    })
  })
})

describe("runtime settings drift", () => {
  it("surfaces every key of the server safe-settings patch", () => {
    const text = readFileSync(resolve(root, "packages/schema/src/config/settings.ts"), "utf8")
    const patch = text.slice(text.indexOf("export const Patch"))
    const keys = [...patch.matchAll(/^ {2}([a-z_]+):/gm)].map((m) => m[1])
    expect(keys.sort()).toEqual([...RUNTIME_SETTINGS_SURFACE].sort())
  })

  it("keeps the settings page wired to each surfaced key", () => {
    const page = ["SupercodeServerSettings", "CspSettings"]
      .map((name) => readFileSync(resolve(src, `features/settings/ui/${name}.tsx`), "utf8"))
      .join("\n")
    RUNTIME_SETTINGS_SURFACE.forEach((key) => expect(page, key).toContain(key))
  })
})
