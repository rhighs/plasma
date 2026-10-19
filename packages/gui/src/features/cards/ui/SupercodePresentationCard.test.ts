// @vitest-environment happy-dom
import type { PresentationDescriptor, PresentationOutcome } from "@supercode/client"
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { newer, toRaw, type PresentationApi } from "../model/presentation"
import { parseCard } from "../model/card"
import { SupercodePresentationCard } from "./SupercodePresentationCard"

const desc = (revision: number, extra: Partial<PresentationDescriptor["card"]> = {}): PresentationDescriptor => ({
  id: "ses_1:execution",
  version: 1,
  sessionID: "ses_1",
  revision,
  card: {
    kind: "execution",
    title: "Run completed",
    status: "completed",
    fallback: "Run completed. 1 files changed, +2 -1.",
    files: [{ path: "a.ts", added: 2, removed: 1 }],
    ...extra,
  },
  actions: [{ id: "open_diff", label: "Open diff" }],
  source: { kind: "session", updated: revision },
})

const done = (extra: Partial<PresentationOutcome> = {}): PresentationOutcome => ({
  status: "completed",
  revision: 1_760_000_000_000,
  duplicate: false,
  navigation: { type: "diff", sessionID: "ses_1" },
  ...extra,
})

let container: HTMLDivElement
let root: Root
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})
afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const flush = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))))
const btn = (text: string) => [...container.querySelectorAll("button")].find((b) => b.textContent === text)
const mount = async (api: PresentationApi, onNavigate = vi.fn()) => {
  act(() => root.render(createElement(SupercodePresentationCard, { sessionID: "ses_1", api, onNavigate })))
  await flush()
  return onNavigate
}
const refetch = async () => {
  act(() => void window.dispatchEvent(new Event("focus")))
  await flush()
}

describe("presentation descriptor mapping", () => {
  it("maps a server descriptor to a card the bounded parser accepts, with a real epoch-ms revision", () => {
    const parsed = parseCard(toRaw(desc(1_760_000_000_000)))
    expect(parsed).toMatchObject({ ok: true, card: { rev: 1_760_000_000_000, state: "completed" } })
  })

  it("falls back to readable text for an unsupported descriptor version or oversize file list", () => {
    expect(parseCard({ ...toRaw(desc(5)), v: 2 })).toMatchObject({
      ok: false,
      reason: "unsupported_version",
      text: "Run completed. 1 files changed, +2 -1.",
    })
    const files = Array.from({ length: 51 }, (_, idx) => ({ path: `f${idx}`, added: 0, removed: 0 }))
    expect(parseCard(toRaw(desc(5, { files })))).toMatchObject({ ok: false })
  })

  it("never lets an older revision replace a later one", () => {
    expect(newer(desc(9), desc(4)).revision).toBe(9)
    expect(newer(desc(9), desc(12)).revision).toBe(12)
    expect(newer(undefined, desc(4)).revision).toBe(4)
  })
})

describe("SupercodePresentationCard", () => {
  it("renders the card with an accessible group and sends a revision-fenced action that navigates", async () => {
    const presentationAct = vi.fn(async () => done())
    const onNavigate = await mount({ presentation: async () => desc(100), presentationAct })
    expect(container.querySelector("[role=group]")?.getAttribute("aria-label")).toBe("Run completed")
    expect(container.textContent).toContain("+2 -1")
    act(() => btn("Open diff")?.click())
    await flush()
    expect(presentationAct).toHaveBeenCalledTimes(1)
    expect(presentationAct).toHaveBeenCalledWith({
      sessionID: "ses_1",
      descriptorID: "ses_1:execution",
      version: 1,
      revision: 100,
      actionID: "open_diff",
      clientKey: expect.stringMatching(/^[0-9a-f-]{36}$/),
    })
    expect(onNavigate).toHaveBeenCalledWith({ type: "diff", sessionID: "ses_1" })
    expect(btn("Open diff")).toBeDefined()
  })

  it("renders nothing for a finished run without changes", async () => {
    await mount({ presentation: async () => desc(1, { files: [] }), presentationAct: vi.fn() })
    expect(container.querySelector("[role=group]")).toBeNull()
  })

  it("reuses the client key after an unknown outcome and uses a new one after a recorded outcome", async () => {
    const presentationAct = vi
      .fn<PresentationApi["presentationAct"]>()
      .mockRejectedValueOnce(new Error("net"))
      .mockResolvedValueOnce(done({ duplicate: true }))
      .mockResolvedValueOnce(done())
    await mount({ presentation: async () => desc(100), presentationAct })
    act(() => btn("Open diff")?.click())
    await flush()
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("failed")
    act(() => btn("Open diff")?.click())
    await flush()
    act(() => btn("Open diff")?.click())
    await flush()
    const keys = presentationAct.mock.calls.map((call) => call[0].clientKey)
    expect(keys[1]).toBe(keys[0])
    expect(keys[2]).not.toBe(keys[0])
  })

  it("marks a stale rejection stale, refetches, and shows the later revision", async () => {
    let current = desc(100)
    const presentation = vi.fn(async () => current)
    const presentationAct = vi.fn(async (): Promise<PresentationOutcome> => {
      current = desc(200, { title: "Run in progress", status: "pending" })
      return { status: "rejected", reason: "stale", revision: 200, duplicate: false }
    })
    const onNavigate = await mount({ presentation, presentationAct })
    act(() => btn("Open diff")?.click())
    await flush()
    await flush()
    expect(onNavigate).not.toHaveBeenCalled()
    expect(presentation.mock.calls.length).toBeGreaterThanOrEqual(2)
    expect(container.querySelector("[role=group]")?.getAttribute("aria-label")).toBe("Run in progress")
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("pending")
  })

  it("keeps the later revision when a reconnect replays an older one", async () => {
    const seq = [desc(200, { title: "Newer" }), desc(100, { title: "Older" })]
    await mount({ presentation: async () => seq.shift() ?? desc(100, { title: "Older" }), presentationAct: vi.fn() })
    expect(container.querySelector("[role=group]")?.getAttribute("aria-label")).toBe("Newer")
    await refetch()
    expect(container.querySelector("[role=group]")?.getAttribute("aria-label")).toBe("Newer")
  })

  it("shows a safe failure for an unknown action without navigating", async () => {
    const presentationAct = vi.fn(
      async (): Promise<PresentationOutcome> => ({
        status: "rejected",
        reason: "unknown_action",
        revision: 100,
        duplicate: false,
      }),
    )
    const onNavigate = await mount({ presentation: async () => desc(100), presentationAct })
    act(() => btn("Open diff")?.click())
    await flush()
    expect(onNavigate).not.toHaveBeenCalled()
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("failed")
  })

  it("keeps the last known card and says so when the server becomes unreachable", async () => {
    let up = true
    const presentation = vi.fn(async () => {
      if (!up) throw new Error("down")
      return desc(100)
    })
    await mount({ presentation, presentationAct: vi.fn() })
    up = false
    await refetch()
    expect(container.querySelector("[role=group]")).not.toBeNull()
    expect(container.querySelector("[role=status]")?.textContent).toContain("Server unreachable")
  })
})
