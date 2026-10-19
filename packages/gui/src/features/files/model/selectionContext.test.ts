import { describe, expect, it } from "vitest"
import {
  anchorKey,
  diffSelectionAnchor,
  formatSelectionContext,
  isAnchorStale,
  type SelectionLookup,
} from "./selectionContext"

type Row = { kind: "add" | "del" | "context"; text: string; oldNumber: number | null; newNumber: number | null }

const code = (...rs: Array<[Row["kind"], string, number | null, number | null]>): Row[] =>
  rs.map(([kind, text, oldNumber, newNumber]) => ({ kind, text, oldNumber, newNumber }))

const rows = code(["context", "a", 1, 1], ["del", "b", 2, null], ["add", "B", null, 2], ["add", "d", null, 3])

const lookupOf =
  (lines: typeof rows): SelectionLookup =>
  (side, num) =>
    lines.find((l) => (side === "old" ? l.kind !== "add" && l.oldNumber : l.kind !== "del" && l.newNumber) === num)
      ?.text

describe("diff selection anchors", () => {
  it("anchors a deleted-only selection to the old side", () => {
    const anchor = diffSelectionAnchor(
      "src/a.ts",
      rows.filter((l) => l.kind === "del"),
    )!
    expect(anchor).toMatchObject({ side: "old", startLine: 2, endLine: 2 })
    expect(formatSelectionContext(anchor, "why?")).toBe("@src/a.ts (line 2) [old side]\n\n> -b\n\nwhy?")
  })

  it("anchors mixed selections to the new side and keeps diff markers", () => {
    const anchor = diffSelectionAnchor("src/a.ts", rows, "abc123")!
    expect(anchor.side).toBe("new")
    expect(anchor.startLine).toBe(1)
    expect(anchor.endLine).toBe(3)
    const text = formatSelectionContext(anchor, "")
    expect(text).toContain("[abc123]")
    expect(text).toContain("> -b")
    expect(text).toContain("> +B")
    expect(text.endsWith("> +d")).toBe(true)
  })

  it("rejects selections with no code", () => {
    expect(diffSelectionAnchor("a", [])).toBeNull()
    expect(diffSelectionAnchor("a", [{ kind: "add", text: "  ", oldNumber: null, newNumber: 1 }])).toBeNull()
  })

  it("detects stale anchors when the diff changes or lines vanish", () => {
    const anchor = diffSelectionAnchor("src/a.ts", rows)!
    expect(isAnchorStale(anchor, lookupOf(rows))).toBe(false)
    expect(
      isAnchorStale(anchor, lookupOf(code(["context", "a", 1, 1], ["del", "b", 2, null], ["add", "X", null, 2]))),
    ).toBe(true)
    expect(isAnchorStale(anchor, () => undefined)).toBe(true)
  })

  it("keys anchors by scope, path, side and range", () => {
    const a = diffSelectionAnchor("x", rows, "s1")!
    const b = diffSelectionAnchor("x", rows, "s2")!
    expect(anchorKey(a)).not.toBe(anchorKey(b))
  })
})
