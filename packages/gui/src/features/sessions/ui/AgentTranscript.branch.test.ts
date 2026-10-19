// @vitest-environment happy-dom
// oxlint-disable no-restricted-globals -- these tests stub globals the transcript measures.
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import { AgentTranscript } from "./AgentTranscript"
import type { Block } from "../model/session"

let container: HTMLDivElement
let root: Root

const blocks: Block[] = [
  { id: "u1", role: "user", text: "first", providerTurnId: "msg_1" },
  { id: "a1", role: "assistant", text: "ok" },
  { id: "u2", role: "user", text: "second" },
]

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true)
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  )
  container = document.createElement("div")
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

const buttons = () => [...container.querySelectorAll<HTMLButtonElement>('button[aria-label="Edit in a new branch"]')]

it("offers branching on earlier messages, requesting it by block id", () => {
  const onBranchMessage = vi.fn()
  act(() =>
    root.render(
      createElement(AgentTranscript, {
        blocks,
        onBranchMessage,
        branchBlockedReason: (block: Block) => (block.providerTurnId ? undefined : "No server record"),
      }),
    ),
  )
  const [first, second] = buttons()
  expect(buttons()).toHaveLength(2)
  expect(first!.disabled).toBe(false)
  act(() => first!.click())
  expect(onBranchMessage).toHaveBeenCalledWith("u1")
  expect(second!.disabled).toBe(true)
  expect(second!.title).toBe("No server record")
  act(() => second!.click())
  expect(onBranchMessage).toHaveBeenCalledTimes(1)
})

it("shows no branch action when the session cannot branch", () => {
  act(() => root.render(createElement(AgentTranscript, { blocks })))
  expect(buttons()).toHaveLength(0)
})
