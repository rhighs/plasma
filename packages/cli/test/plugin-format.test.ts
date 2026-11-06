import { describe, expect, test } from "bun:test"
import type { PluginInfo } from "@plasma/client"
import { format } from "../src/commands/handlers/plugin/list"
import { summary } from "../src/commands/handlers/plugin/inventory"

const plugin = (id: string, target: string, version: string): PluginInfo => ({
  id,
  source: { type: "package", target, version },
  features: { server: true },
  state: { status: "active" },
})

describe("plugin output", () => {
  test("list shows only server plugins", () => {
    const output = format([plugin("lint", "@acme/lint", "1.2.0")])
    expect(output).toContain("@acme/lint")
    expect(output).toContain("1.2.0")
    expect(output).not.toContain("TUI")
  })

  test("check groups only a Server runtime", () => {
    const output = summary([
      { runtime: "Server", target: "@acme/lint", name: "lint", version: "1.2.0", outdated: true },
    ])
    expect(output.split("\n")[0]).toBe("Server")
    expect(output).toContain("lint 1.2.0 (update available)")
    expect(output).not.toContain("TUI")
    expect(summary([])).toBe("")
  })
})
