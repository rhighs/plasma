// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { registerHarness } from "../../../integrations/harness/core/registry"
import { createSupercodeAdapter } from "../../../integrations/harness/providers/supercode/supercodeAdapter"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { resetWorkerDocks, workerDock } from "../model/workerDockStore"
import { SupercodeWorkerTree } from "./SupercodeWorkerTree"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  localStorage.clear()
  resetWorkerDocks()
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const flush = () => act(async () => void (await new Promise((resolve) => setTimeout(resolve, 0))))

const register = (snap: SupercodeTransport["workerSnapshot"]) =>
  registerHarness(createSupercodeAdapter({ workerSnapshot: snap } as SupercodeTransport))

describe("SupercodeWorkerTree", () => {
  it("renders the hierarchy fetched through the registered adapter and selects the root", async () => {
    const snap = vi.fn(async () => ({
      sources: [
        { id: "root", title: "root", updated: 1 },
        { id: "kid", parentID: "root", title: "kid", updated: 1 },
      ],
      running: ["kid"],
      approvals: [],
    }))
    register(snap)
    const onSelectRoot = vi.fn()
    act(() => root.render(createElement(SupercodeWorkerTree, { rootID: "root", onSelectRoot })))
    await flush()
    expect(snap).toHaveBeenCalledWith("root")
    expect(host.querySelector("[data-worker='kid']")?.getAttribute("data-status")).toBe("running")
    act(() => (host.querySelector("[data-worker='kid']") as HTMLElement).click())
    expect(onSelectRoot).toHaveBeenCalledOnce()
    expect(workerDock("root").get()).toMatchObject({ panes: ["kid"], selected: "kid" })
    act(() => (host.querySelector("[data-worker='root']") as HTMLElement).click())
    expect(onSelectRoot).toHaveBeenCalledTimes(2)
    expect(workerDock("root").get().selected).toBeUndefined()
  })

  it("renders nothing for a session without children or an unknown session", async () => {
    register(async () => ({ sources: [{ id: "root", title: "root", updated: 1 }], running: [], approvals: [] }))
    act(() => root.render(createElement(SupercodeWorkerTree, { rootID: "root", onSelectRoot: () => undefined })))
    await flush()
    expect(host.querySelector("[role='tree']")).toBeNull()
    register(async () => null)
    act(() => root.render(createElement(SupercodeWorkerTree, { rootID: "gone", onSelectRoot: () => undefined })))
    await flush()
    expect(host.querySelector("[role='tree']")).toBeNull()
  })
})
