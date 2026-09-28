import type { ConfigEntry } from "@supercode/client"
import { expect, test } from "bun:test"
import { badge, override } from "../../src/component/settings/overrides"
import { entries as serverEntries } from "../../src/component/settings/registry-server"

const doc = (info: Record<string, unknown>, path?: string) => ({ type: "document", path, info }) as ConfigEntry
const mode = serverEntries.find((s) => s.id === "permission_mode")!

test("latest keys badge the project value over the global one (AE1)", () => {
  const global = { permission_mode: "ask" }
  const entries = [
    doc(global, "/home/.config/supercode/supercode.json"),
    doc({ permission_mode: "auto" }, "/p/supercode.json"),
  ]
  const hit = override(mode, global, entries)
  expect(hit).toEqual({ value: "auto" })
  expect(badge(mode, hit!.value)).toBe("overridden by project → auto")
})

test("latest keys do not badge when the global document is the effective one", () => {
  const global = { permission_mode: "auto" }
  expect(override(mode, global, [doc({ permission_mode: "ask" }), doc(global)])).toBeUndefined()
  expect(override(mode, global, [doc(global), doc({ permission_mode: "auto" })])).toBeUndefined()
  expect(override(mode, {}, [])).toBeUndefined()
})

test("latest keys take the whole object from the last document defining the top key", () => {
  const tier = { path: ["model_tiers", "fast"], merge: "latest" } as const
  const global = { model_tiers: { fast: "a/fast" } }
  expect(override(tier, global, [doc(global), doc({ model_tiers: { strong: "b/strong" } })])).toEqual({
    value: undefined,
  })
})

test("leaf keys compare per leaf path", () => {
  const auto = { path: ["compaction", "auto"], merge: "leaf" } as const
  const global = { compaction: { auto: true } }
  expect(override(auto, global, [doc(global), doc({ compaction: { buffer: 5000 } })])).toBeUndefined()
  expect(override(auto, global, [doc(global), doc({ compaction: { auto: false } })])).toEqual({ value: false })
})

test("record keys compare per id", () => {
  const server = { path: ["mcp", "servers", "fs"], merge: "record" } as const
  const global = { mcp: { servers: { fs: { type: "local", command: ["fs"] } } } }
  const other = doc({ mcp: { servers: { web: { type: "remote", url: "https://x" } } } })
  expect(override(server, global, [doc(global), other])).toBeUndefined()
  const shadow = doc({ mcp: { servers: { fs: { type: "local", command: ["fs", "--ro"] } } } })
  expect(override(server, global, [doc(global), shadow])).toEqual({ value: { type: "local", command: ["fs", "--ro"] } })
})

test("additive keys never badge", () => {
  const hooks = { path: ["hooks", "BeforeTool"], merge: "additive" } as const
  const global = { hooks: { BeforeTool: [{ command: "a" }] } }
  expect(override(hooks, global, [doc(global), doc({ hooks: { BeforeTool: [{ command: "b" }] } })])).toBeUndefined()
})
