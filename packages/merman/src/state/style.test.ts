import { describe, expect, test } from "bun:test"
import { drawStateDiagramGrid } from "./drawing.js"
import { parseMermaidStateDiagram } from "./parser.js"

describe("state note connector styles", () => {
  test("ramps the final connector cells into the note border", () => {
    const grid = drawStateDiagramGrid(
      parseMermaidStateDiagram(`stateDiagram-v2
  direction LR
  A --> B
  note right of A : note`),
    )
    const connectorStyles = grid.rows.flatMap((row) =>
      row.map((cell) => cell.style).filter((style) => style?.startsWith("noteConnectorRamp")),
    )

    expect(new Set(connectorStyles)).toEqual(
      new Set(["noteConnectorRamp1", "noteConnectorRamp2", "noteConnectorRamp3"]),
    )
  })
})

describe("state transition departure styles", () => {
  test("ramps once from an ordinary state without restarting at a choice fork", () => {
    const grid = drawStateDiagramGrid(
      parseMermaidStateDiagram(`stateDiagram-v2
  Check --> Decision
  state Decision <<choice>>
  Decision --> Ready: yes
  Decision --> Failed: no`),
    )
    const rampStyles = grid.rows
      .flatMap((row) => row.map((cell) => cell.style))
      .filter((style) => style?.startsWith("stateDepartureRamp"))

    expect(rampStyles).toHaveLength(3)
    expect(new Set(rampStyles)).toEqual(new Set(["stateDepartureRamp1", "stateDepartureRamp2", "stateDepartureRamp3"]))
  })
})

describe("state component styles", () => {
  test("separates box and group text from their borders", () => {
    const grid = drawStateDiagramGrid(
      parseMermaidStateDiagram(`stateDiagram-v2
  state Group {
    A --> [*]
  }`),
    )
    const styles = grid.rows.flatMap((row) => row.map((cell) => cell.style))

    expect(styles).toContain("state")
    expect(styles).toContain("stateBorder")
    expect(styles).toContain("composite")
    expect(styles).toContain("compositeLabel")
  })

  test("pads transition labels with label-styled cells", () => {
    const grid = drawStateDiagramGrid(
      parseMermaidStateDiagram(`stateDiagram-v2
  A --> B: transition label`),
    )
    const row = grid.rows.find((cells) =>
      cells
        .map((cell) => cell.char)
        .join("")
        .includes("transition label"),
    )!
    const start = row
      .map((cell) => cell.char)
      .join("")
      .indexOf("transition label")

    expect(row[start - 1]?.style).toBe("label")
    expect(row[start + "transition label".length]?.style).toBe("label")
  })
})
