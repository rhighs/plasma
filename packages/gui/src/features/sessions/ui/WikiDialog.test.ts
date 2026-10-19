// @vitest-environment happy-dom
// Keep this as .ts because the project test glob intentionally excludes .test.tsx.
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, describe, expect, it, vi } from "vitest"
import { WikiDialog } from "./WikiDialog"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const roots: Root[] = []

afterEach(() => {
  roots.splice(0).forEach((r) => act(() => r.unmount()))
  document.body.innerHTML = ""
})

const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))))

const mount = async (over: { list?: () => Promise<unknown>; read?: () => Promise<unknown> } = {}) => {
  const transport = {
    wikiList: vi.fn(over.list ?? (async () => ({ root: "/w", pages: [{ path: "index.md", size: 4, modified: 1 }] }))),
    wikiRead: vi.fn(
      over.read ?? (async () => ({ path: "index.md", content: "# Hello wiki", revision: "r1", modified: 1 })),
    ),
  }
  const onClose = vi.fn()
  const el = document.createElement("div")
  document.body.appendChild(el)
  const root = createRoot(el)
  roots.push(root)
  await act(async () =>
    root.render(createElement(WikiDialog, { cwd: "/proj", transport: transport as never, onClose })),
  )
  await flush()
  return { transport, onClose }
}

describe("WikiDialog", () => {
  it("lists generated pages and renders the picked page", async () => {
    const { transport } = await mount()
    expect(transport.wikiList).toHaveBeenCalledWith("/proj")
    const page = [...document.querySelectorAll("nav button")].find((b) => b.textContent === "index.md")!
    await act(async () => void page.dispatchEvent(new MouseEvent("click", { bubbles: true })))
    await flush()
    expect(transport.wikiRead).toHaveBeenCalledWith("/proj", "index.md")
    expect(document.body.textContent).toContain("Hello wiki")
  })

  it("says so when the project has no wiki and closes on Escape", async () => {
    const { onClose } = await mount({ list: async () => ({ root: "/w", pages: [] }) })
    expect(document.body.textContent).toContain("No wiki pages generated")
    await act(async () => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })))
    expect(onClose).toHaveBeenCalled()
  })

  it("shows a failed list instead of an empty page", async () => {
    await mount({
      list: async () => {
        throw new Error("Server unreachable")
      },
    })
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("Server unreachable")
  })
})
