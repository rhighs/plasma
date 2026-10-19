// @vitest-environment happy-dom
// oxlint-disable no-restricted-globals -- these tests stub the globals the dialog reads.
import type { SessionNativeImportPreview } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { NativeHistoryDialog } from "./NativeHistoryDialog"
import type { NativeHistoryApi } from "../model/nativeHistory"

let root: Root
let container: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  document.body.innerHTML = ""
  vi.unstubAllGlobals()
})

const preview = (over: Partial<SessionNativeImportPreview> = {}): SessionNativeImportPreview => ({
  source: "claude",
  sourceID: "c-1",
  title: "Fix the login bug",
  messages: 4,
  bytes: 4096,
  omitted: { tools: 2, attachments: 0 },
  capabilities: { nativeResume: false, contextHandoff: true },
  ...over,
})

const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 20)))

async function choose(content: string) {
  const input = document.body.querySelector<HTMLInputElement>('input[type="file"]')!
  Object.defineProperty(input, "files", { value: [new File([content], "chat.jsonl")], configurable: true })
  await act(async () => {
    input.dispatchEvent(new Event("change", { bubbles: true }))
  })
  await settle()
}

const button = (label: string) =>
  [...document.body.querySelectorAll("button")].find((btn) => btn.textContent === label) as
    | HTMLButtonElement
    | undefined

it("previews a chosen file with capability labels, imports once and surfaces rejection", async () => {
  const imported = { deduped: false, session: { id: "ses_1" }, messages: [] }
  const api: NativeHistoryApi = {
    preview: vi.fn(async () => preview()),
    import: vi
      .fn()
      .mockRejectedValueOnce(new Error("disk full"))
      .mockResolvedValue(imported as never),
  }
  const onImported = vi.fn()
  act(() =>
    root.render(createElement(NativeHistoryDialog, { api, cwd: "/repo", onClose: () => undefined, onImported })),
  )
  await choose('{"x":1}')
  const text = document.body.textContent!
  expect(text).toContain("Fix the login bug")
  expect(text).toContain("Claude Code · 4 messages · 4 KB")
  expect(text).toContain("cannot be resumed in Claude Code")
  expect(text).toContain("2 tool entries")

  await act(async () => button("Import")!.click())
  await settle()
  expect(document.body.querySelector('[role="alert"]')?.textContent).toContain("disk full")
  expect(onImported).not.toHaveBeenCalled()

  await act(async () => button("Import")!.click())
  await settle()
  expect(api.import).toHaveBeenLastCalledWith("claude", '{"x":1}', "/repo")
  expect(onImported).toHaveBeenCalledWith(imported)
  expect(button("Open")).toBeDefined()
})

it("marks an already imported source and reports an unreadable file", async () => {
  const api: NativeHistoryApi = {
    preview: vi.fn(async () => preview({ sessionID: "ses_existing" })),
    import: vi.fn(),
  }
  act(() =>
    root.render(
      createElement(NativeHistoryDialog, { api, cwd: "/repo", onClose: () => undefined, onImported: () => undefined }),
    ),
  )
  await choose("{}")
  expect(document.body.textContent).toContain("Already imported")
  expect(button("Open")).toBeDefined()

  vi.mocked(api.preview).mockRejectedValue(new Error("bad"))
  await choose("nope")
  expect(document.body.querySelector('[role="alert"]')?.textContent).toContain("Not a Claude Code or Codex transcript")
})
