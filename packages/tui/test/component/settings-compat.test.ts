import type { ConfigEntry, SupercodeClient } from "@supercode/client"
import { expect, test } from "bun:test"
import { fromClaude } from "../../src/component/settings/mcp"
import type { Ctx } from "../../src/component/settings/registry"
import { entries } from "../../src/component/settings/registry-server"

const doc = (info: Record<string, unknown>) => ({ type: "document", info }) as ConfigEntry

test("Claude Code toggles write compat patches", async () => {
  const patches: unknown[] = []
  const api = { config: { update: async (patch: unknown) => void patches.push(patch) } }
  const ctx = { global: {}, entries: [], api: api as unknown as SupercodeClient } as unknown as Ctx
  const skills = entries.find((item) => item.id === "compat.claude.skills")!
  const mcp = entries.find((item) => item.id === "compat.claude.mcp")!
  expect([skills.tab, skills.group, skills.kind, skills.read(ctx)]).toEqual(["agent", "Claude Code", "toggle", false])
  expect(mcp.read(ctx)).toBe(false)
  await skills.write!(ctx, true)
  await mcp.write!(ctx, false)
  expect(patches).toEqual([{ compat: { claude: { skills: true } } }, { compat: { claude: { mcp: false } } }])
})

test("servers absent from supercode config are labelled as Claude imports only when enabled", () => {
  const own = doc({ mcp: { servers: { mine: { type: "local", command: ["x"] } } } })
  expect(fromClaude("theirs", [own])).toBe(false)
  expect(fromClaude("theirs", [own, doc({ compat: { claude: { mcp: true } } })])).toBe(true)
  expect(fromClaude("mine", [own, doc({ compat: { claude: { mcp: true } } })])).toBe(false)
  expect(fromClaude("theirs", [doc({ compat: { claude: { mcp: true } } }), doc({ compat: { claude: {} } })])).toBe(
    false,
  )
})
