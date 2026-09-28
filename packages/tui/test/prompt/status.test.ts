import { describe, expect, test } from "bun:test"
import { promptStatusLine, promptStatusText } from "../../src/component/prompt/status"

const base = { model: "claude-opus-4-5", directory: "~/opencode", branch: "main", ctx: "ctx 31%" }

describe("promptStatusLine", () => {
  test("keeps every piece when it fits", () => {
    const line = promptStatusLine({ ...base, width: 80 })
    expect(promptStatusText(line)).toBe("claude-opus-4-5 · ~/opencode (main) · ctx 31%")
  })

  test("shortens the branch before dropping anything", () => {
    const line = promptStatusLine({ ...base, branch: "feat/settings-page-and-themes", width: 50 })
    expect(line.model).toBe("claude-opus-4-5")
    expect(line.ctx).toBe("ctx 31%")
    expect(line.location).toMatch(/^~\/opencode \(feat\/.*…\)$/)
    expect(promptStatusText(line).length).toBeLessThanOrEqual(50)
  })

  test("drops the branch, then the model, then the location", () => {
    expect(promptStatusText(promptStatusLine({ ...base, width: 38 }))).toBe("claude-opus-4-5 · ~/opencode · ctx 31%")
    expect(promptStatusText(promptStatusLine({ ...base, width: 30 }))).toBe("~/opencode (main) · ctx 31%")
    expect(promptStatusText(promptStatusLine({ ...base, width: 16 }))).toBe("ctx 31%")
    expect(promptStatusText(promptStatusLine({ ...base, width: 4 }))).toBe("")
  })

  test("truncates a long directory once the branch is gone", () => {
    const line = promptStatusLine({ directory: "/tmp/supercode/packages/tui", branch: "main", width: 20 })
    expect(line.location).toContain("…")
    expect(line.location!.length).toBeLessThanOrEqual(20)
  })

  test("omits missing pieces", () => {
    expect(promptStatusText(promptStatusLine({ model: "gpt-5", directory: "~/x", width: 80 }))).toBe("gpt-5 · ~/x")
  })
})
