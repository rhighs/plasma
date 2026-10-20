// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"

vi.mock("../../files/editor/syntaxTokens", () => ({
  highlightDiffFile: vi.fn(() => Promise.resolve(null)),
}))

import type { RunReviewer } from "../model/diffReview"
import { buildUnifiedFile } from "../model/unifiedDiff"
import type { DiffReviewConfig } from "./DiffReviewPanel"
import { UnifiedDiffView, type UnifiedDiffFileModel } from "./UnifiedDiffView"

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  document.body.innerHTML = ""
  vi.unstubAllGlobals()
})

const model = (current: string): UnifiedDiffFileModel[] => {
  const diff = buildUnifiedFile("alpha\nbeta\ngamma\n", current)
  return [
    {
      id: "a.ts",
      path: "a.ts",
      label: "a.ts",
      additions: diff.additions,
      deletions: diff.deletions,
      blocks: diff.blocks,
    },
  ]
}

const choices = [
  { id: "claude", label: "Claude Code", harness: "claude" as const },
  { id: "codex", label: "Codex", harness: "codex" as const },
]

const render = (files: UnifiedDiffFileModel[], review?: DiffReviewConfig) =>
  act(async () => root.render(createElement(UnifiedDiffView, { files, review })))

const button = (label: string) =>
  [...document.querySelectorAll("button")].find(
    (b) => b.textContent?.trim() === label || b.getAttribute("aria-label") === label,
  ) as HTMLButtonElement | undefined

const menuButton = (label: string) =>
  [...document.querySelectorAll('[role="toolbar"] button')].find((b) => b.textContent?.trim() === label)

const click = (el: Element | undefined) => act(async () => (el as HTMLElement).click())

const reply = (items: object[]) => "```json\n" + JSON.stringify(items) + "\n```"

const selectLine = async (text: string) => {
  const span = [...container.querySelectorAll("span.whitespace-pre")].find((s) => s.textContent === text)!
  const node = span.firstChild!
  await act(async () => {
    window.getSelection()!.setBaseAndExtent(node, 0, node, text.length)
    span
      .closest("[data-diff-idx]")!
      .parentElement!.parentElement!.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }))
  })
}

it("starts a review from a selection and comment, with cancellation", async () => {
  const prompts: string[] = []
  const signals: AbortSignal[] = []
  const run: RunReviewer = (req) =>
    new Promise(() => {
      prompts.push(req.prompt)
      signals.push(req.signal)
      req.onEvent()
    })
  await render(model("alpha\nBETA\ngamma\n"), { choices, run })

  await selectLine("BETA")
  expect(document.querySelector('[role="toolbar"]')).not.toBeNull()
  await click(menuButton("Comment"))
  const area = document.querySelector("textarea") as HTMLTextAreaElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(area, "why uppercase?")
    area.dispatchEvent(new Event("input", { bubbles: true }))
  })
  await click(menuButton("Review"))

  expect(prompts).toHaveLength(1)
  expect(prompts[0]).toContain("why uppercase?")
  expect(prompts[0]).toContain("> +BETA")
  expect(document.querySelector('[role="region"][aria-label="Diff review"]')).not.toBeNull()
  expect(document.querySelector('[data-reviewer="claude"]')!.textContent).toContain("1 step")

  await click(button("Cancel review"))
  expect(signals[0]!.aborted).toBe(true)
  expect(document.querySelector('[data-reviewer="claude"]')!.getAttribute("data-status")).toBe("cancelled")
})

it("runs several reviewers from the Review button, merges findings and marks them stale after the diff changes", async () => {
  const run: RunReviewer = async (req) =>
    req.spec.id === "claude"
      ? reply([
          {
            path: "a.ts",
            side: "new",
            startLine: 2,
            endLine: 2,
            severity: "high",
            title: "Casing bug in beta",
            detail: "breaks lookups",
          },
        ])
      : reply([
          {
            path: "a.ts",
            side: "new",
            startLine: 2,
            endLine: 2,
            severity: "low",
            title: "Beta casing bug",
            detail: "cosmetic",
          },
        ])
  const cfg = { choices, run }
  await render(model("alpha\nBETA\ngamma\n"), cfg)

  await click(button("Review changes"))
  await click(document.querySelector('input[type="checkbox"]:not(:checked)') ?? undefined)
  await click(button("Start review"))
  await act(async () => {})

  const finding = document.querySelector("[data-finding]")!
  expect(document.querySelectorAll("[data-finding]")).toHaveLength(1)
  expect(finding.textContent).toContain("Reviewers disagree")
  expect(finding.textContent).toContain("Flagged by 2 of 2")
  expect(finding.textContent).toContain("breaks lookups")
  expect(finding.textContent).toContain("cosmetic")
  expect(finding.getAttribute("data-stale")).toBe("false")

  await render(model("alpha\nbeta changed\ngamma\n"), cfg)
  expect(document.querySelector("[data-finding]")!.getAttribute("data-stale")).toBe("true")
})

it("offers no review controls without a configured reviewer", async () => {
  await render(model("alpha\nBETA\ngamma\n"))
  expect(button("Review changes")).toBeUndefined()
  await selectLine("BETA")
  expect(document.querySelector('[role="toolbar"]')).not.toBeNull()
  expect(menuButton("Review")).toBeUndefined()
})
