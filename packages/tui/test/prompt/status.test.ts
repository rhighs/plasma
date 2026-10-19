import { describe, expect, test } from "bun:test"
import { compact, promptStatus, promptStatusText } from "../../src/component/prompt/status"

const base = {
  model: "opus-4.1",
  variant: "high",
  ctx: { tokens: 84_000, percent: 42, window: 200_000 },
  usage: { input: 12_400, output: 3_100, cache: 61 },
  cost: 0.42,
  directory: "~/work/acme-api",
  branch: "main",
  diff: { additions: 42, deletions: 7 },
  tps: 38.4,
  agents: 2,
}

const text = (width: number, input: Partial<typeof base> = {}) =>
  promptStatusText(promptStatus({ ...base, ...input, width }))

describe("promptStatus", () => {
  test("shows the provider next to the model", () => {
    expect(promptStatus({ width: 80, model: "Opus 4.1", variant: "high", provider: "Anthropic" }).slice(0, 3)).toEqual([
      { text: "Opus 4.1", tone: "base" },
      { text: " high", tone: "identity" },
      { text: " · Anthropic", tone: "muted" },
    ])
  })

  test("uses identity for variants, activity for agents, and neutral text for context meters", () => {
    const spans = promptStatus({ ...base, width: 200 })

    expect(spans.find((span) => span.text === " high")?.tone).toBe("identity")
    expect(spans.find((span) => span.id === "agents")?.tone).toBe("activity")
    expect(spans.find((span) => span.text.startsWith("▰"))?.tone).toBe("base")
  })

  test("hides a zero side of the diff", () => {
    expect(text(200, { diff: { additions: 450, deletions: 0 } })).toContain("main +450 │")
    expect(text(200, { diff: { additions: 0, deletions: 3 } })).toContain("main -3 │")
  })

  test("shows every segment when it fits", () => {
    expect(text(200)).toBe(
      "opus-4.1 high │ ctx ▰▰▰▰▱▱▱▱▱▱ 42% 84k/200k │ ↑12.4k ↓3.1k ⟳61% │ $0.42 │ ~/work/acme-api main +42 -7 │ 38 tok/s │ 2 agents",
    )
  })

  test("drops segments in order as the width shrinks", () => {
    const full = text(200).length
    expect(text(full - 1)).not.toContain("tok/s")
    expect(text(full - 1)).toContain("⟳61%")
    expect(text(full - 12)).not.toContain("⟳")
    expect(text(full - 12)).toContain("+42")
    expect(text(full - 20)).not.toContain("+42")
    expect(text(full - 20)).toContain("$0.42")
    expect(text(full - 28)).not.toContain("$0.42")
    expect(text(full - 28)).toContain("↑12.4k")
    expect(text(full - 35)).not.toContain("↑")
    expect(text(full - 35)).toContain("▰")
    const bare = text(full - 50)
    expect(bare).not.toContain("▰")
    expect(bare).toBe("opus-4.1 high │ ctx 42% 84k/200k │ ~/work/acme-api main │ 2 agents")
  })

  test("marks context at or above eighty percent as a warning", () => {
    const spans = promptStatus({ ...base, ctx: { tokens: 168_000, percent: 84, window: 200_000 }, width: 200 })

    expect(spans.find((span) => span.text === "! ")?.tone).toBe("warning")
    expect(spans.find((span) => span.text.startsWith("▰"))?.tone).toBe("warning")
    expect(spans.find((span) => span.text === "84%")?.tone).toBe("warning")
    expect(text(200, { ctx: { tokens: 168_000, percent: 84, window: 200_000 } })).toContain("ctx ! ▰▰▰▰▰▰▰▰▱▱ 84%")

    const below = promptStatus({ ...base, ctx: { tokens: 158_000, percent: 79, window: 200_000 }, width: 200 })
    expect(below.some((span) => span.tone === "warning")).toBe(false)
  })

  test("drops the context bar last, keeping percent and warning", () => {
    const warning = { ctx: { tokens: 168_000, percent: 84, window: 200_000 } }
    const full = text(200, warning).length
    const withoutBar = text(full - 50, warning)

    expect(withoutBar).not.toContain("▰")
    expect(withoutBar).toContain("ctx ! 84%")
    expect(withoutBar).toContain("opus-4.1")
  })

  test("keeps the ultracode keyword until last, then drops it before the model", () => {
    const keyword = { text: "ultracode", tone: "activity" as const, suffix: "alt+u to ignore" }
    const spans = promptStatus({ ...base, width: 300, keyword })

    expect(spans.find((span) => span.text === "ultracode")?.tone).toBe("activity")
    expect(spans.find((span) => span.text === " · alt+u to ignore")?.tone).toBe("muted")
    expect(promptStatusText(spans)).toEndWith("2 agents │ ultracode · alt+u to ignore")

    const full = promptStatusText(spans).length
    // The context bar goes before the keyword hint does.
    const withoutBar = promptStatusText(promptStatus({ ...base, width: full - 50, keyword }))
    expect(withoutBar).not.toContain("▰")
    expect(withoutBar).toContain("ultracode · alt+u to ignore")
    // The model label stays when the keyword finally drops.
    const narrow = promptStatusText(promptStatus({ ...base, width: full - 60, keyword }))
    expect(narrow).not.toContain("ultracode")
    expect(narrow).toContain("opus-4.1 high")
  })

  test("omits the keyword suffix when there is no hint", () => {
    const spans = promptStatus({ ...base, width: 300, keyword: { text: "ultracode ignored", tone: "muted" } })
    expect(promptStatusText(spans)).toEndWith("2 agents │ ultracode ignored")
  })

  test("shortens the path from the left, keeping model and ctx", () => {
    const line = text(62)
    expect(line).toContain("…/acme-api main")
    expect(line.length).toBeLessThanOrEqual(62)
    expect(text(30)).toContain("opus-4.1 high │ ctx 42%")
  })

  test("omits cost when zero and the variant when unset", () => {
    expect(text(200, { cost: 0, variant: undefined })).toStartWith("opus-4.1 │ ctx")
    expect(text(200, { cost: 0 })).not.toContain("$")
  })

  test("renders sub-cent spend as <$0.01 and never $0.00", () => {
    expect(text(200, { cost: 0.004 })).toContain("<$0.01")
    expect(text(200, { cost: 0.004 })).not.toContain("$0.00")
    expect(text(200, { cost: 0.42 })).toContain("$0.42")
    expect(text(200, { cost: undefined })).not.toContain("$")
  })

  test("formats compact counts", () => {
    expect(compact(999)).toBe("999")
    expect(compact(3_100)).toBe("3.1k")
    expect(compact(84_000)).toBe("84k")
    expect(compact(200_000)).toBe("200k")
    expect(compact(1_500_000)).toBe("1.5M")
  })
})
