// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { bundle, describe as describeEl, INSPECT_EVENT, loadDraft, redact, status, toggle } from "../model/inspect"
import type { ReportRequest } from "../model/report"
import { SelfInspect } from "./SelfInspect"

const build = { version: "1.2.3", sha: null, platform: "test" }
let root: Root
let host: HTMLElement

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  localStorage.clear()
  document.body.innerHTML = ""
  host = document.createElement("div")
  document.body.append(host)
})

afterEach(() => {
  act(() => root?.unmount())
  vi.unstubAllGlobals()
})

const flush = () => act(async () => {})

function mount(
  onInvestigate = vi.fn(),
  onReport: (req: ReportRequest) => Promise<{ ref: string; title: string }> = vi.fn(async (req) => ({
    ref: "END-1",
    title: req.title,
  })),
) {
  const mountPoint = document.createElement("div")
  document.body.append(mountPoint)
  root = createRoot(mountPoint)
  const listServers = async () => ["endurance"]
  act(() => root.render(createElement(SelfInspect, { build, onInvestigate, listServers, onReport })))
  return onInvestigate
}

function type(label: string, val: string) {
  const el = document.querySelector<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(
    `[aria-label='${label}']`,
  )!
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : el instanceof HTMLSelectElement
        ? HTMLSelectElement.prototype
        : HTMLInputElement.prototype
  act(() => {
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, val)
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }))
  })
}

const button = (name: string) => Array.from(document.querySelectorAll("button")).find((b) => b.textContent === name)!

function enter() {
  act(() => {
    window.dispatchEvent(new Event(INSPECT_EVENT))
  })
}

function click(el: Element) {
  act(() => {
    el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }))
  })
}

it("selects a live control without activating it, then investigates with redacted context", () => {
  const press = vi.fn()
  const btn = document.createElement("button")
  btn.textContent = "Save token=abc123def456ghi"
  btn.addEventListener("click", press)
  host.append(btn)
  const input = document.createElement("input")
  input.type = "password"
  input.value = "hunter2"
  host.append(input)
  const onInvestigate = mount()
  enter()

  click(btn)
  click(input)
  expect(press).not.toHaveBeenCalled()

  const area = document.querySelector<HTMLTextAreaElement>("textarea")!
  act(() => {
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!
    set.call(area, "broken, key sk-abcdefghijklmnop1234")
    area.dispatchEvent(new Event("input", { bubbles: true }))
  })
  expect(loadDraft(localStorage, "supercode:self-inspect:draft")).toContain("broken")

  const go = Array.from(document.querySelectorAll("button")).find((b) => b.textContent === "Investigate together")!
  click(go)
  expect(onInvestigate).toHaveBeenCalledTimes(1)
  const text = onInvestigate.mock.calls[0]![0] as string
  expect(text).toContain("untrusted")
  expect(text).not.toContain("hunter2")
  expect(text).not.toContain("abc123def456ghi")
  expect(text).not.toContain("sk-abcdefghijklmnop1234")
  expect(text).toContain("private-content")
  expect(document.querySelector("[data-inspect-ui]")).toBeNull()
  expect(loadDraft(localStorage, "supercode:self-inspect:draft")).toBe("")
})

it("keeps the typed comment as a local draft when the mode is exited and re-entered", () => {
  mount()
  enter()
  const area = () => document.querySelector<HTMLTextAreaElement>("textarea")!
  act(() => {
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!
    set.call(area(), "still here")
    area().dispatchEvent(new Event("input", { bubbles: true }))
  })
  act(() => {
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }))
  })
  expect(document.querySelector("[data-inspect-ui]")).toBeNull()
  enter()
  expect(area().value).toBe("still here")
})

it("claims Escape before app handlers and selects the focused element from the keyboard without activating it", () => {
  const press = vi.fn()
  const btn = document.createElement("button")
  btn.textContent = "Run"
  btn.addEventListener("click", press)
  host.append(btn)
  const appEscape = vi.fn()
  window.addEventListener("keydown", appEscape, true)
  mount()
  enter()
  act(() => btn.focus())

  const enterKey = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })
  act(() => {
    btn.dispatchEvent(enterKey)
  })
  expect(enterKey.defaultPrevented).toBe(true)
  expect(document.querySelector("ul[aria-label='Selected elements'] li")?.textContent).toContain("Run")

  act(() => {
    btn.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }))
  })
  expect(appEscape).not.toHaveBeenCalled()
  expect(document.querySelector("[data-inspect-ui]")).toBeNull()
  window.removeEventListener("keydown", appEscape, true)
})

it("lets a touch tap through to the synthesized click so it selects without activating", () => {
  const press = vi.fn()
  const btn = document.createElement("button")
  btn.textContent = "Tap"
  btn.addEventListener("click", press)
  const appTouch = vi.fn()
  btn.addEventListener("touchend", appTouch)
  host.append(btn)
  mount()
  enter()

  const start = new Event("touchstart", { bubbles: true, cancelable: true })
  const end = new Event("touchend", { bubbles: true, cancelable: true })
  act(() => {
    btn.dispatchEvent(start)
    btn.dispatchEvent(end)
  })
  expect(start.defaultPrevented).toBe(false)
  expect(end.defaultPrevented).toBe(false)
  expect(appTouch).not.toHaveBeenCalled()
  click(btn)
  expect(press).not.toHaveBeenCalled()
  expect(document.querySelector("ul[aria-label='Selected elements'] li")?.textContent).toContain("Tap")
})

it("reports unmounted targets as stale and changed targets as changed", () => {
  const btn = document.createElement("button")
  btn.textContent = "Before"
  host.append(btn)
  const sels = toggle([], btn, 1)
  expect(status(sels[0]!)).toBe("live")
  btn.textContent = "After"
  expect(status(sels[0]!)).toBe("changed")
  btn.remove()
  expect(status(sels[0]!)).toBe("stale")
  expect(bundle(sels, "", build, "/", 2).elements[0]!.status).toBe("stale")
})

it("labels unmapped sources and refuses unsafe mappings instead of guessing", () => {
  host.innerHTML = `<div data-inspect-source="src/a.tsx:12"><button id="a">A</button></div><div data-inspect-source="/etc/passwd:1"><button id="b">B</button></div><button id="c">C</button>`
  expect(describeEl(host.querySelector("#a")!).source).toEqual({ status: "mapped", file: "src/a.tsx", line: 12 })
  expect(describeEl(host.querySelector("#b")!).source).toEqual({ status: "unmapped" })
  expect(describeEl(host.querySelector("#c")!).source).toEqual({ status: "unmapped" })
})

it("omits container text and redacts credentials", () => {
  host.innerHTML = `<section id="s">private chat transcript</section>`
  const t = describeEl(host.querySelector("#s")!)
  expect(t.text).toBeNull()
  expect(t.omitted).toContain("container-text")
  expect(redact("Authorization: Bearer abcdefghijklmnop")).not.toContain("abcdefghijklmnop")
  expect(redact("postgres://user:pw@host/db")).not.toContain("pw@")
  expect(redact("access_token=abc123")).not.toContain("abc123")
  expect(redact('{"client_secret":"x1"}')).not.toContain("x1")
  expect(redact('password: "my long pass"')).not.toContain("long pass")
})

it("survives unavailable storage", () => {
  const broken = {
    getItem: () => {
      throw new Error("blocked")
    },
  }
  expect(loadDraft(broken, "k")).toBe("")
})

async function openReport(onReport?: (req: ReportRequest) => Promise<{ ref: string; title: string }>) {
  const btn = document.createElement("button")
  btn.textContent = "Target"
  host.append(btn)
  mount(vi.fn(), onReport)
  enter()
  click(btn)
  click(button("Report to Endurance"))
  await flush()
  return btn
}

it("previews a redacted payload and sends nothing until the user confirms", async () => {
  const onReport = vi.fn(async (req: ReportRequest) => ({ ref: "END-9", title: req.title }))
  await openReport(onReport)
  type("Report title", "Save fails token=abcdef123456")
  type("Actual behavior", "Authorization: Bearer abcdefghijkl1234")
  type("Endurance server", "endurance")
  type("Board", "supercode")

  const preview = document.querySelector("[aria-label='Report preview']")!.textContent!
  expect(preview).toContain("Save fails")
  expect(preview).toContain("[redacted]")
  expect(preview).not.toContain("abcdef123456")
  expect(preview).not.toContain("abcdefghijkl1234")
  expect(onReport).not.toHaveBeenCalled()

  click(button("Confirm and file"))
  await flush()
  expect(onReport).toHaveBeenCalledTimes(1)
  const req = onReport.mock.calls[0]![0]
  expect(req.confirm).toBe(true)
  expect(JSON.stringify(req)).not.toContain("abcdef123456")
  expect(JSON.stringify(req)).not.toContain("abcdefghijkl1234")
  expect(document.querySelector("[role=status]")?.textContent).toContain("END-9")
  expect(localStorage.getItem("supercode:self-inspect:report")).toBeNull()
})

it("keeps the draft and reuses the same key when filing fails, so a retry cannot duplicate", async () => {
  let n = 0
  const onReport = vi.fn(async (req: ReportRequest) => {
    if (n++ === 0) throw new Error("No Supercode server is connected")
    return { ref: "END-2", title: req.title }
  })
  await openReport(onReport)
  type("Report title", "Broken")
  type("Endurance server", "endurance")
  type("Board", "supercode")

  click(button("Confirm and file"))
  await flush()
  expect(document.querySelector("[role=alert]")?.textContent).toContain("Not submitted")
  expect(document.querySelector("[role=status]")).toBeNull()
  expect(localStorage.getItem("supercode:self-inspect:report")).toContain("Broken")

  click(button("Confirm and file"))
  await flush()
  expect(onReport).toHaveBeenCalledTimes(2)
  expect(onReport.mock.calls[1]![0].key).toBe(onReport.mock.calls[0]![0].key)
  expect(document.querySelector("[role=status]")?.textContent).toContain("END-2")
})

it("blocks filing without a live selection, a server and a board", async () => {
  const onReport = vi.fn(async (req: ReportRequest) => ({ ref: "END-3", title: req.title }))
  const btn = await openReport(onReport)
  type("Report title", "Broken")
  expect(button("Confirm and file").disabled).toBe(true)
  type("Endurance server", "endurance")
  type("Board", "supercode")
  expect(button("Confirm and file").disabled).toBe(false)
  btn.remove()
  await act(async () => {
    await new Promise((r) => setTimeout(r, 300))
  })
  expect(button("Confirm and file").disabled).toBe(true)
  click(button("Confirm and file"))
  expect(onReport).not.toHaveBeenCalled()
})
