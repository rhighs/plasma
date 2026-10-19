// @vitest-environment happy-dom
// Keep this as .ts because the project test glob intentionally excludes .test.tsx.
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, describe, expect, it, vi } from "vitest"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"
import { SupercodeWorkflowPanel } from "./SupercodeWorkflowPanel"

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const time = { created: 1, updated: 1 }
const run = { id: "run_1", sessionID: "ses_1", workflow: "ship", source: "project", status: "waiting", time }
const steps = [
  { runID: "run_1", id: "build", kind: "task", title: "Build", state: "completed", attempt: 1, result: "built", time },
  {
    runID: "run_1",
    id: "review",
    kind: "approve",
    title: "Review",
    state: "waiting",
    attempt: 1,
    time: { created: 2, updated: 2 },
  },
]
const form = {
  id: "frm_1",
  title: "Review",
  metadata: { kind: "workflow.approve", runID: "run_1" },
  fields: [{ key: "decision", type: "string", description: "Ship it?", required: true }],
}
const design = {
  name: "ship",
  revision: 3,
  roles: [{ id: "dev", name: "Developer" }],
  tasks: [
    { id: "build", title: "Build", prompt: "build it", role: "dev", dependsOn: [] },
    { id: "review", title: "Review", prompt: "check", role: "dev", dependsOn: ["build"], gate: { kind: "approval" } },
  ],
}

const roots: Root[] = []

afterEach(() => {
  roots.splice(0).forEach((r) => act(() => r.unmount()))
  document.body.innerHTML = ""
})

const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))))

const mount = async (over: Partial<SupercodeTransport> = {}) => {
  const transport = {
    workflowRuns: vi.fn(async () => [run]),
    workflowDetail: vi.fn(async () => ({ run, steps })),
    workflowDefinitions: vi.fn(async () => [{ name: "review", source: "project" }]),
    forms: vi.fn(async () => [form]),
    workflowDesigns: vi.fn(async () => [design]),
    startWorkflow: vi.fn(async () => ({ ...run, id: "run_2", workflow: "review" })),
    replyForm: vi.fn(async () => undefined),
    saveWorkflowDesign: vi.fn(async (input: { design: typeof design }) => ({ ...input.design, revision: 4 })),
    reviseWorkflowDesign: vi.fn(async () => ({
      ...design,
      tasks: [...design.tasks, { ...design.tasks[0]!, id: "extra", title: "Extra" }],
    })),
    ...over,
  } as unknown as SupercodeTransport
  const el = document.createElement("div")
  document.body.appendChild(el)
  const root = createRoot(el)
  roots.push(root)
  await act(async () => root.render(createElement(SupercodeWorkflowPanel, { sessionID: "ses_1", transport })))
  await flush()
  return { el, transport: transport as unknown as Record<string, ReturnType<typeof vi.fn>> }
}

const type = (el: Element, val: string) =>
  act(async () => {
    const input = el as HTMLInputElement | HTMLTextAreaElement
    const proto = input instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(input, val)
    input.dispatchEvent(new Event("input", { bubbles: true }))
  })

const click = (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })))

const button = (root: ParentNode, text: string) =>
  [...root.querySelectorAll("button")].find((b) => b.textContent?.trim() === text)!

describe("SupercodeWorkflowPanel", () => {
  it("starts a saved workflow with its input and answers the run's approval from the panel", async () => {
    const { el, transport } = await mount()
    expect(el.textContent).toContain("needs approval")

    await type(el.querySelector('[aria-label="Workflow input"]')!, "check the diff")
    await act(
      async () =>
        void el.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
    )
    await flush()
    expect(transport.startWorkflow).toHaveBeenCalledWith({
      sessionID: "ses_1",
      workflow: "review",
      input: "check the diff",
    })

    const group = el.querySelector('[aria-label="Approval Review"]')!
    expect(group.textContent).toContain("Ship it?")
    await click(button(group, "Approve"))
    await flush()
    expect(transport.replyForm).toHaveBeenCalledWith({
      sessionID: "ses_1",
      formID: "frm_1",
      answer: { decision: "approve" },
    })
  })

  it("offers Design on a session with no runs or saved workflows and opens the designer", async () => {
    const { el } = await mount({
      workflowRuns: vi.fn(async () => []),
      workflowDefinitions: vi.fn(async () => []),
    })
    expect(el.textContent).toContain("Workflows (0)")
    expect(el.querySelector('[aria-label="Workflow design"]')).toBeNull()
    await click(button(el, "Design"))
    expect(el.querySelector('[aria-label="Workflow design"]')).not.toBeNull()
  })

  it("shows a rejected approval instead of hiding it", async () => {
    const { el } = await mount({
      replyForm: vi.fn(async () => {
        throw new Error("Form not found")
      }),
    })
    await click(button(el.querySelector('[aria-label="Approval Review"]')!, "Reject"))
    await flush()
    expect(el.querySelector('[role="alert"]')?.textContent).toBe("Form not found")
  })

  it("designs a workflow: proposes without saving, edits a task, and saves against the loaded revision", async () => {
    const { el, transport } = await mount()
    await click(button(el, "Design"))
    const select = el.querySelector('[aria-label="Workflow design"]') as HTMLSelectElement
    await act(async () => {
      select.value = "ship"
      select.dispatchEvent(new Event("change", { bubbles: true }))
    })
    const graph = el.querySelector('[aria-label="Workflow graph"]')!
    expect(graph.textContent).toContain("[completed] Build")
    expect(graph.textContent).toContain("[waiting] Review")
    expect(graph.textContent).toContain("Waiting for your approval")

    await click([...graph.querySelectorAll("button")].find((b) => b.textContent?.includes("Build"))!)
    expect(el.querySelector('[aria-label="Task attempts"]')?.textContent).toContain("attempt 1")

    await type(el.querySelector('[aria-label="Describe a workflow change"]')!, "add an extra task")
    await act(
      async () =>
        void el.querySelectorAll("form")[2]!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })),
    )
    await flush()
    expect(transport.reviseWorkflowDesign).toHaveBeenCalledWith(
      expect.objectContaining({ instruction: "add an extra task" }),
    )
    expect(transport.saveWorkflowDesign).not.toHaveBeenCalled()
    expect(el.textContent).toContain("Proposed change, not saved")
    await click(button(el, "Apply to editor"))
    expect(el.querySelector('[aria-label="Workflow graph"]')!.textContent).toContain("Extra")

    await click(button(el, "Save revision"))
    await flush()
    expect(transport.saveWorkflowDesign).toHaveBeenCalledWith(
      expect.objectContaining({ sessionID: "ses_1", expectedRevision: 3 }),
    )
    expect(el.textContent).toContain("Saved revision 4")
  })

  it("keeps the last known state and says so when the server is unreachable", async () => {
    let up = true
    const { el, transport } = await mount({
      workflowRuns: vi.fn(async () => {
        if (!up) throw new Error("offline")
        return [run]
      }) as never,
    })
    up = false
    await act(async () => void window.dispatchEvent(new Event("focus")))
    await flush()
    expect(el.querySelector('[role="status"]')?.textContent).toContain("Server unreachable")
    expect(el.textContent).toContain("[completed] Build")
    expect(transport.workflowRuns.mock.calls.length).toBeGreaterThan(1)
  })
})
