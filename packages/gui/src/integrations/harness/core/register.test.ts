import { readFileSync, existsSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"
import { describe, expect, it } from "vitest"
import { getHarness, isLiveHarness } from "./registry"
import { registerBuiltinHarnesses } from "./register"

const SRC = resolve(dirname(fileURLToPath(import.meta.url)), "../../..")
const STATIC_IMPORT =
  /(?:^|\n)\s*(?:import|export)\s[^"'`;]*?from\s*["']([^"']+)["']|(?:^|\n)\s*import\s*["']([^"']+)["']/g

function resolveFile(from: string, spec: string): string | null {
  if (!spec.startsWith(".")) return null
  const base = resolve(dirname(from), spec)
  return (
    [`${base}.ts`, `${base}.tsx`, join(base, "index.ts"), join(base, "index.tsx"), base].find(
      (p) => /\.tsx?$/.test(p) && existsSync(p),
    ) ?? null
  )
}

function staticClosure(entry: string): Set<string> {
  const seen = new Set<string>()
  const walk = (file: string) => {
    if (seen.has(file)) return
    seen.add(file)
    const text = readFileSync(file, "utf8")
    for (const m of text.matchAll(STATIC_IMPORT)) {
      const dep = resolveFile(file, m[1] ?? m[2] ?? "")
      if (dep) walk(dep)
    }
  }
  walk(entry)
  return seen
}

const native = (file: string) => /\/integrations\/harness\/providers\/(claude|codex)\/(?!\w*Protocol\.ts$)/.test(file)

describe("builtin harness registration", () => {
  it("registers only the server harness without a native runtime", async () => {
    await registerBuiltinHarnesses()
    expect(isLiveHarness("supercode")).toBe(true)
    expect(getHarness("claude")).toBeUndefined()
    expect(getHarness("codex")).toBeUndefined()
  })

  it("adds the native adapters when the native runtime is present", async () => {
    await registerBuiltinHarnesses({ native: true })
    expect(isLiveHarness("supercode")).toBe(true)
    expect(isLiveHarness("claude")).toBe(true)
    expect(isLiveHarness("codex")).toBe(true)
  })

  it("never statically imports native adapters from the browser entry", () => {
    const files = [...staticClosure(join(SRC, "main.tsx"))].filter((f) => !f.endsWith(".test.ts"))
    expect(files.length).toBeGreaterThan(50)
    expect(files.filter(native)).toEqual([])
  })

  it("keeps the native adapters reachable only through the gated dynamic import", () => {
    const files = [...staticClosure(join(SRC, "integrations/harness/core/register.ts"))]
    expect(files.filter(native)).toEqual([])
    expect(readFileSync(join(SRC, "integrations/harness/core/register.ts"), "utf8")).toContain(
      'await import("../providers/claude/claudeAdapter")',
    )
  })
})
