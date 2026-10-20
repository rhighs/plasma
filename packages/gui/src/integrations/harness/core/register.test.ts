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
  it("registers the generic server client and marked server-owned harnesses", () => {
    registerBuiltinHarnesses()
    expect(isLiveHarness("supercode")).toBe(true)
    expect(getHarness("claude")).toBeUndefined()
    expect(getHarness("codex")).toBeUndefined()
    expect(isLiveHarness("claude", "claude")).toBe(true)
    expect(isLiveHarness("codex", "codex")).toBe(true)
  })

  it("never statically imports desktop provider adapters from the browser entry", () => {
    const files = [...staticClosure(join(SRC, "main.tsx"))].filter((f) => !f.endsWith(".test.ts"))
    expect(files.length).toBeGreaterThan(50)
    expect(files.filter(native)).toEqual([])
  })

  it("keeps desktop provider adapters out of the registration path", () => {
    const files = [...staticClosure(join(SRC, "integrations/harness/core/register.ts"))]
    expect(files.filter(native)).toEqual([])
    expect(readFileSync(join(SRC, "integrations/harness/core/register.ts"), "utf8")).toContain(
      "ensureServerHarnessesRegistered()",
    )
  })
})
