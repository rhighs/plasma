// @vitest-environment happy-dom
// Keep this as .ts because the project test glob intentionally excludes .test.tsx.
import type { SessionGoal } from "@supercode/schema/session-goal"
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { registerHarness } from "../../../integrations/harness/core/registry"
import { createSupercodeAdapter } from "../../../integrations/harness/providers/supercode/supercodeAdapter"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { GoalChip } from "../ui/GoalChip"
import { useSessionGoal } from "./useSessionGoal"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const store: { goal: SessionGoal.Info | undefined } = { goal: undefined }

const transport = {
  sessionGoal: async () => store.goal,
} as unknown as SupercodeTransport

const adapter = createSupercodeAdapter(transport)
registerHarness(adapter)

let root: Root
let host: HTMLElement

function Probe(props: { busy: boolean; sessionId?: string }) {
  const goal = useSessionGoal("supercode", props.sessionId, props.busy)
  return createElement(GoalChip, { goal })
}

const render = async (props: { busy: boolean; sessionId?: string }) => {
  await act(async () => root.render(createElement(Probe, props)))
}

beforeEach(() => {
  store.goal = undefined
  adapter.bindSession("thread", "ses_1", "/repo")
  host = document.createElement("div")
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.useRealTimers()
})

describe("session goal in the composer footer", () => {
  it("shows nothing without a thread and no goal chip without a goal", async () => {
    await render({ busy: false })
    expect(host.textContent).toBe("")
    await render({ busy: false, sessionId: "thread" })
    expect(host.textContent).toBe("")
  })

  it("restores an existing goal for the thread", async () => {
    store.goal = { text: "Ship it", status: "active" }
    await render({ busy: false, sessionId: "thread" })
    expect(host.textContent).toContain("goal: Ship it")
  })

  it("picks up a completion the server made once the turn settles, and hides a completed goal", async () => {
    store.goal = { text: "Ship it", status: "active" }
    await render({ busy: true, sessionId: "thread" })
    expect(host.textContent).toContain("goal: Ship it")
    store.goal = { text: "Ship it", status: "completed" }
    await render({ busy: false, sessionId: "thread" })
    expect(host.textContent).toBe("")
  })
})
