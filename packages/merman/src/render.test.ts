import { describe, expect, test } from "bun:test"
import { renderMermaid } from "./render.js"

const text = (lines: ReadonlyArray<ReadonlyArray<{ text: string }>>) =>
  lines.map((line) => line.map((run) => run.text).join(""))

describe("renderMermaid", () => {
  test("renders a flowchart with boxes and styled runs", () => {
    const res = renderMermaid("graph LR\n  A[Start] --> B[End]", 80)!
    const out = text(res.lines).join("\n")

    expect(res.kind).toBe("flowchart")
    expect(out).toContain("Start")
    expect(out).toContain("End")
    expect(out).toMatch(/[╭╮╰╯│─]/)
    expect(res.lines.some((line) => line.some((run) => run.style !== undefined))).toBe(true)
    expect(res.lines.every((line) => line.length === 0 || line.at(-1)!.text === line.at(-1)!.text.trimEnd())).toBe(true)
  })

  test("omits absent style and bold keys", () => {
    const res = renderMermaid("graph LR\n  A[Start] --> B[End]", 80)!

    expect(
      res.lines.flat().every((run) => !("bold" in run) && (run.style === undefined ? !("style" in run) : true)),
    ).toBe(true)
  })

  test("renders a sequence diagram", () => {
    const res = renderMermaid("sequenceDiagram\n  Alice->>Bob: Hello", 80)!
    const out = text(res.lines).join("\n")

    expect(res.kind).toBe("sequence")
    expect(out).toContain("Alice")
    expect(out).toContain("Bob")
    expect(out).toContain("Hello")
  })

  test("returns undefined for non-mermaid text", () => {
    expect(renderMermaid("just some words", 80)).toBeUndefined()
  })

  test("renders the earlier diagram when the last line is a half-typed edge", () => {
    const res = renderMermaid("graph LR\n  A[Start] --> B[End]\n  B --> ", 80)!
    const out = text(res.lines).join("\n")

    expect(out).toContain("Start")
    expect(out).toContain("End")
  })

  test("returns undefined when a syntax error is followed by more content", () => {
    expect(renderMermaid("graph LR\n  A[Start] --> B[End]\n  B --> \n  C --> D", 80)).toBeUndefined()
  })
})
