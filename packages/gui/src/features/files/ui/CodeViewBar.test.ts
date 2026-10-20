// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot } from "react-dom/client"
import { afterEach, beforeEach, expect, it, vi } from "vitest"
import type { CodeviewCommand } from "@supercode/client"
import { createCodeViewController } from "../model/codeView"
import { useCodeViewState } from "../model/useCodeView"
import { CodeViewBar } from "./CodeViewBar"

beforeEach(() => vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true))

afterEach(() => {
  vi.unstubAllGlobals()
  document.body.replaceChildren()
})

it("shows why code is displayed and lets the user follow, pin and restore", async () => {
  const opened: string[] = []
  const closed: string[][] = []
  const controller = createCodeViewController({
    delayMs: 0,
    readRevision: async () => "r1",
    isDirty: () => false,
    isTyping: () => false,
    layout: () => ({ paths: [] }),
    open: (op) => void opened.push(op.anchor.path),
    activate: () => {},
    close: (paths) => void closed.push(paths),
    ack: () => {},
  })
  const host = document.createElement("div")
  document.body.append(host)
  const Probe = () => {
    const state = useCodeViewState(controller)
    return createElement(CodeViewBar, {
      state,
      cwd: "/p",
      onFollow: controller.setFollow,
      onPin: controller.setPinned,
      onRestore: () => void controller.restore(),
    })
  }
  await act(async () => createRoot(host).render(createElement(Probe)))
  expect(host.querySelector("[role=toolbar]")).toBeNull()

  const command: CodeviewCommand = {
    id: "e",
    created: 0,
    type: "codeview.command",
    data: {
      commandID: "c1",
      sessionID: "s",
      reason: "the parser entry",
      ops: [{ action: "open", anchor: { path: "/p/a.ts", revision: "r1" } }],
    },
  }
  await act(async () => {
    controller.handle(command)
    await controller.flush()
  })
  expect(opened).toEqual(["/p/a.ts"])
  expect(host.textContent).toContain("the parser entry")

  const button = (label: string) => host.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!
  expect(button("Restore previous layout").disabled).toBe(false)
  await act(async () => button("Pin panel").click())
  expect(button("Pin panel").getAttribute("aria-pressed")).toBe("true")
  await act(async () => button("Follow agent").click())
  expect(button("Follow agent").getAttribute("aria-pressed")).toBe("false")
  await act(async () => button("Restore previous layout").click())
  expect(closed).toEqual([["/p/a.ts"]])
  expect(button("Restore previous layout").disabled).toBe(true)
})
