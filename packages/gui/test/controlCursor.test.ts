import { expect, it } from "vitest"
import { readFileSync } from "node:fs"

const styles = readFileSync(new URL("../src/styles/index.css", import.meta.url), "utf8")

it("uses a pointer for enabled controls and actionable roles", () => {
  expect(styles).toMatch(/button:not\(:disabled\):not\(\[aria-disabled="true"\]\)/)
  expect(styles).toMatch(/a\[href\]:not\(\[aria-disabled="true"\]\)/)
  expect(styles).toMatch(/\[role="menuitem"\]:not\(\[aria-disabled="true"\]\)/)
  expect(styles).toMatch(/\[role="tab"\]:not\(\[aria-disabled="true"\]\)/)
  expect(styles).toMatch(/\[type="checkbox" i\]/)
  expect(styles).toMatch(/summary:not\(\[aria-disabled="true"\]\)/)
  expect(styles).toMatch(/label:has\(/)
  expect(styles).toMatch(/cursor: pointer;/)
})

it("keeps disabled, inert, and editable controls out of the pointer policy", () => {
  expect(styles).toMatch(/fieldset:disabled > :not\(legend:first-of-type\)/)
  expect(styles).toMatch(/\[aria-disabled="true"\] \*/)
  expect(styles).toMatch(/\[inert\] \*/)
  expect(styles).toMatch(/cursor: default !important;/)
  expect(styles).toMatch(/\[contenteditable\]:not\(\[contenteditable="false" i\]\)/)
  expect(styles).toMatch(/cursor: text;/)
})

it("keeps generic cursors layered and native checks visibly styled", () => {
  expect(styles).toMatch(/@layer utilities/)
  expect(styles).toMatch(/:is\(button, summary\)\.cursor-default:not\(:disabled\)/)
  expect(styles).toMatch(/:not\(\.appearance-none\)/)
  expect(styles).toMatch(/:indeterminate/)
  expect(styles).toMatch(/@media \(forced-colors: active\) \{[\s\S]*?appearance: auto;/)
})

it("keeps direct title-bar actions out of the inactive wrapper cursor rule", () => {
  const titlebarCursorRule = 'header[data-tauri-drag-region] [data-tauri-drag-region="false"]:not(button)'

  expect(styles).toContain(`${titlebarCursorRule} {\n  cursor: default;`)
  expect(styles).not.toContain('header[data-tauri-drag-region] [data-tauri-drag-region="false"] {')
  expect(styles).not.toContain(`${titlebarCursorRule} *`)
  expect(styles).not.toMatch(/header\[data-tauri-drag-region\] button \{\n  cursor: default !important;/)
})
