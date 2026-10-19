// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { CARD_LIMITS, parseCard } from "../model/card"
import { GenerativeCard, type CardActionResult } from "./GenerativeCard"

const base = { v: 1, id: "c1", rev: 3, title: "Deploy", state: "pending", fallback: "Deploy needs approval" }
const approval = {
  ...base,
  body: { kind: "approval", summary: "Ship it?" },
  actions: [
    { id: "a", label: "Approve", intent: "approve", confirm: true },
    { id: "r", label: "Reject", intent: "reject" },
  ],
}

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

const render = (raw: unknown, onAction?: Parameters<typeof GenerativeCard>[0]["onAction"]) =>
  act(() => root.render(createElement(GenerativeCard, { raw, onAction })))
const btn = (text: string) => [...container.querySelectorAll("button")].find((b) => b.textContent === text)
const flush = () => act(async () => {})

describe("parseCard", () => {
  it("rejects malformed, unsupported and oversized descriptors with readable fallback", () => {
    expect(parseCard(null)).toMatchObject({ ok: false, reason: "malformed" })
    expect(parseCard({ ...approval, v: 2 })).toMatchObject({
      ok: false,
      reason: "unsupported_version",
      text: "Deploy needs approval",
    })
    expect(parseCard({ ...approval, body: { kind: "script", src: "x" } })).toMatchObject({
      ok: false,
      reason: "unsupported_kind",
    })
    expect(parseCard({ ...approval, title: "x".repeat(CARD_LIMITS.title + 1) })).toMatchObject({ ok: false })
    expect(
      parseCard({ ...approval, body: { kind: "plan", items: Array(CARD_LIMITS.items + 1).fill({ text: "a" }) } }),
    ).toMatchObject({ ok: false })
    expect(parseCard({ ...approval, actions: [{ id: "a", label: "Run", intent: "exec_shell" }] })).toMatchObject({
      ok: false,
    })
    expect(
      parseCard({ ...approval, body: { kind: "approval", summary: "x".repeat(CARD_LIMITS.total) } }),
    ).toMatchObject({ ok: false, reason: "too_large" })
  })

  it("rejects duplicate action ids and choice values outside the options", () => {
    const dup = { id: "a", label: "A", intent: "approve" }
    expect(parseCard({ ...approval, actions: [dup, dup] })).toMatchObject({ ok: false })
    const choice = { ...base, body: { kind: "choice", prompt: "Pick", options: [{ id: "x", label: "X" }] } }
    expect(parseCard({ ...choice, actions: [{ id: "c", label: "Z", intent: "choose", value: "z" }] })).toMatchObject({
      ok: false,
    })
    expect(parseCard({ ...choice, actions: [{ id: "c", label: "X", intent: "choose", value: "x" }] })).toMatchObject({
      ok: true,
    })
  })
})

describe("GenerativeCard", () => {
  it("renders every card kind", () => {
    const bodies = [
      { kind: "plan", items: [{ text: "Step one", done: true }] },
      { kind: "progress", label: "Building", percent: 40 },
      { kind: "changes", files: [{ path: "a.ts", added: 2, removed: 1 }] },
      { kind: "tests", passed: 3, failed: 1, skipped: 0, failures: ["boom"] },
      { kind: "choice", prompt: "Pick one", options: [{ id: "x", label: "X" }] },
      { kind: "approval", summary: "Ship it?" },
    ]
    const seen = bodies.map((body) => {
      render({ ...base, body })
      return container.textContent
    })
    expect(seen[0]).toContain("Step one")
    expect(container.querySelector("[role=group]")).not.toBeNull()
    expect(seen[1]).toContain("Building")
    expect(seen[2]).toContain("+2 -1")
    expect(seen[3]).toContain("3 passed, 1 failed")
    expect(seen[4]).toContain("Pick one")
    expect(seen[5]).toContain("Ship it?")
  })

  it("shows injected markup and scripts as inert text", () => {
    const evil = '<img src=x onerror="alert(1)"><script>window.hacked=1</script>'
    render({ ...base, title: evil, body: { kind: "approval", summary: evil } })
    expect(container.querySelector("img, script")).toBeNull()
    expect(container.textContent).toContain(evil)
  })

  it("falls back to text for an unsupported version", () => {
    render({ ...approval, v: 9 })
    expect(container.querySelector("[data-card-fallback=unsupported_version]")?.textContent).toBe(
      "Deploy needs approval",
    )
    expect(container.querySelector("button")).toBeNull()
  })

  it("requires confirmation and sends the revision-fenced request once under double click", async () => {
    let done: (res: CardActionResult) => void = () => {}
    const onAction = vi.fn(() => new Promise<CardActionResult>((res) => (done = res)))
    render(approval, onAction)
    act(() => btn("Approve")?.click())
    expect(onAction).not.toHaveBeenCalled()
    act(() => btn("Confirm Approve")?.click())
    act(() => btn("Confirm Approve")?.click())
    expect(onAction).toHaveBeenCalledTimes(1)
    expect(onAction).toHaveBeenCalledWith({ cardID: "c1", rev: 3, actionID: "a", intent: "approve", value: undefined })
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("pending")
    expect(container.querySelector("[aria-busy=true]")).not.toBeNull()
    expect(btn("Reject")?.disabled).toBe(true)
    done("completed")
    await flush()
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("completed")
    expect(btn("Reject")).toBeUndefined()
  })

  it("shows failed with retry, and stale without actions", async () => {
    const onAction = vi
      .fn<() => Promise<CardActionResult>>()
      .mockRejectedValueOnce(new Error("net"))
      .mockResolvedValueOnce("stale")
    render(approval, onAction)
    act(() => btn("Reject")?.click())
    await flush()
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("failed")
    act(() => btn("Reject")?.click())
    await flush()
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("stale")
    expect(container.querySelector("button")).toBeNull()
  })

  it("restores server state from a new revision after reconnect", () => {
    render(approval, vi.fn())
    render({ ...approval, rev: 4, state: "completed" }, vi.fn())
    expect(container.querySelector("[data-card-state]")?.getAttribute("data-card-state")).toBe("completed")
    expect(container.querySelector("button")).toBeNull()
  })

  it("disables actions when no handler is wired", () => {
    render(approval)
    expect(btn("Reject")?.disabled).toBe(true)
  })
})
