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
import { useSessionGoal, type GoalRun } from "./useSessionGoal"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const store: { goal: SessionGoal.Info | undefined; fail: boolean } = { goal: undefined, fail: false }
const writes: (string | undefined)[] = []

const transport = {
  sessionGoal: async () => store.goal,
  writeGoal: async (_id: string, text: string | undefined) => {
    if (store.fail) throw new Error("server rejected")
    writes.push(text)
    store.goal = text === undefined ? undefined : { text, status: "active" }
  },
} as unknown as SupercodeTransport

const adapter = createSupercodeAdapter(transport)
registerHarness(adapter)

let run: GoalRun
let root: Root
let host: HTMLElement

function Probe(props: { busy: boolean; sessionId?: string }) {
  const goal = useSessionGoal("supercode", props.sessionId, props.busy)
  run = goal.run
  return goal.enabled
    ? createElement(GoalChip, { goal: goal.goal, notice: goal.notice })
    : createElement("i", null, "off")
}

const render = async (props: { busy: boolean; sessionId?: string }) => {
  await act(async () => root.render(createElement(Probe, props)))
}

beforeEach(() => {
  store.goal = undefined
  store.fail = false
  writes.length = 0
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
    expect(host.textContent).toBe("off")
    await render({ busy: false, sessionId: "thread" })
    expect(host.textContent).toBe("")
  })

  it("restores an existing goal for the thread", async () => {
    store.goal = { text: "Ship it", status: "active" }
    await render({ busy: false, sessionId: "thread" })
    expect(host.textContent).toContain("goal: Ship it")
  })

  it("sets a goal, shows it, and hands back the condition to start the work", async () => {
    await render({ busy: false, sessionId: "thread" })
    let start: string | undefined
    await act(async () => {
      start = await run({ type: "set", text: "Ship it" })
    })
    expect(start).toBe("Ship it")
    expect(writes).toEqual(["Ship it"])
    expect(host.textContent).toContain("Goal set")
  })

  it("clears the goal", async () => {
    store.goal = { text: "Ship it", status: "active" }
    await render({ busy: false, sessionId: "thread" })
    await act(async () => {
      expect(await run({ type: "clear" })).toBeUndefined()
    })
    expect(writes).toEqual([undefined])
    expect(host.textContent).toContain("Goal cleared")
  })

  it("reports status without writing", async () => {
    store.goal = { text: "Ship it", status: "paused", acceptance: ["a"] }
    await render({ busy: false, sessionId: "thread" })
    await act(async () => {
      await run({ type: "status" })
    })
    expect(writes).toEqual([])
    expect(host.textContent).toContain("Goal paused: Ship it (0/1 criteria met)")
  })

  it("surfaces a rejected write and does not start work", async () => {
    await render({ busy: false, sessionId: "thread" })
    store.fail = true
    let start: string | undefined = "unset"
    await act(async () => {
      start = await run({ type: "set", text: "Ship it" })
    })
    expect(start).toBeUndefined()
    expect(host.textContent).toContain("server rejected")
  })

  it("picks up a completion the server made once the turn settles, and hides a completed goal", async () => {
    store.goal = { text: "Ship it", status: "active" }
    await render({ busy: true, sessionId: "thread" })
    expect(host.textContent).toContain("goal: Ship it")
    store.goal = { text: "Ship it", status: "completed" }
    await render({ busy: false, sessionId: "thread" })
    expect(host.textContent).toBe("")
  })

  it("lets the transient notice expire", async () => {
    vi.useFakeTimers()
    store.goal = { text: "Ship it", status: "active" }
    await render({ busy: false, sessionId: "thread" })
    await act(async () => {
      await run({ type: "status" })
    })
    expect(host.textContent).toContain("Goal active")
    await act(async () => {
      vi.advanceTimersByTime(5001)
    })
    expect(host.textContent).toContain("goal: Ship it")
  })
})
