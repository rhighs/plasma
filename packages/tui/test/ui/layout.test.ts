import { expect, test } from "bun:test"
import { clampSessionPaneWidth, sheetGutter } from "../../src/ui/layout"

test("pane width keeps both panes readable and preserves the equal split", () => {
  expect(clampSessionPaneWidth(60, 160)).toBe(60)
  expect(clampSessionPaneWidth(140, 160)).toBe(116)
  expect(clampSessionPaneWidth(200, 160)).toBe(116)
  // Not enough room for two minima: the equal split stands.
  expect(clampSessionPaneWidth(40, 60)).toBe(30)
})

test("sheet gutter widens on roomy terminals", () => {
  expect(sheetGutter(43)).toBe(1)
  expect(sheetGutter(44)).toBe(2)
  expect(sheetGutter(200)).toBe(2)
})
