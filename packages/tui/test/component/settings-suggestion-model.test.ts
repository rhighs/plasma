import type { SupercodeClient } from "@supercode/client"
import { expect, test } from "bun:test"
import type { Ctx } from "../../src/component/settings/registry"
import { entries } from "../../src/component/settings/registry-server"

const row = entries.find((item) => item.id === "agents.title.model")!

function ctx(global: Record<string, unknown>, patches: unknown[]) {
  const api = { config: { update: async (patch: unknown) => void patches.push(patch) } }
  return { global, entries: [], api: api as unknown as SupercodeClient } as unknown as Ctx
}

test("the suggestion model row writes and clears the title agent's model", async () => {
  const patches: unknown[] = []
  const empty = ctx({}, patches)
  expect([row.tab, row.group, row.kind, row.merge]).toEqual(["agent", "Prompt", "choice", "leaf"])
  expect(row.read(empty)).toBeUndefined()
  expect(row.format?.(undefined)).toBe("unset")
  await row.write!(empty, "acme/small")
  await row.write!(empty, null)
  expect(patches).toEqual([
    { agents: { title: { model: "acme/small" } } },
    { agents: { title: { model: null } } },
  ])
})

test("the suggestion model row reads the configured model", () => {
  const configured = ctx({ agents: { title: { model: "acme/small" } } }, [])
  expect(row.read(configured)).toBe("acme/small")
  expect(row.format?.(row.read(configured))).toBe("acme/small")
})
