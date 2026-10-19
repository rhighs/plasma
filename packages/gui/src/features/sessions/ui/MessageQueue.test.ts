// @vitest-environment happy-dom
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { expect, it, vi } from "vitest"
import { assistantSessionCompletionMessage } from "../../assistants/model/assistantSessionCompletion"
import { MessageQueue } from "./MessageQueue"

it("labels a pending completion and offers removal without editing or steering it", () => {
  const message = assistantSessionCompletionMessage({
    sessionId: "worker",
    requestId: "app-assistant-monitor",
    project: "/code/project",
    prompt: "Review",
    session: undefined,
    outcome: { status: "completed", text: "Done" },
  })
  const container = document.createElement("div")
  container.innerHTML = renderToStaticMarkup(
    createElement(MessageQueue, {
      messages: [message],
      onSteer: vi.fn(),
      onEdit: vi.fn(),
      onDelete: vi.fn(),
      variant: "messages",
    }),
  )
  expect(container.textContent).toContain("Session completed: Agent session")
  expect(container.textContent).not.toContain("Supercode completion notification")
  expect(container.textContent).not.toContain("Steer")
  expect(container.querySelector<HTMLButtonElement>('[aria-label="Edit queued message"]')?.disabled).toBe(true)
  expect(container.querySelector('[aria-label="Remove queued message"]')).not.toBeNull()
})

it("labels a combined report without exposing the app prompt", () => {
  const message = assistantSessionCompletionMessage({
    sessionId: "worker",
    requestId: "request",
    project: "/code/project",
    prompt: "Review",
    outcome: { status: "completed", text: "Done" },
  })
  message.assistantSessionCompletion!.sessionCount = 3
  const markup = renderToStaticMarkup(createElement(MessageQueue, { messages: [message] }))
  expect(markup).toContain("3 sessions finished")
  expect(markup).not.toContain("Supercode completion notification")
})

it("does not offer moves across a completion notification", () => {
  const completion = assistantSessionCompletionMessage({
    sessionId: "worker",
    requestId: "request",
    project: "/code/project",
    prompt: "Review",
    outcome: { status: "completed", text: "Done" },
  })
  const container = document.createElement("div")
  container.innerHTML = renderToStaticMarkup(
    createElement(MessageQueue, {
      messages: [{ id: "ordinary", text: "Later", attachments: [] }, completion],
      onMove: vi.fn(),
    }),
  )
  expect(container.querySelector<HTMLButtonElement>('[aria-label="Move queued message later"]')?.disabled).toBe(true)
  expect(container.querySelectorAll<HTMLButtonElement>('[aria-label="Move queued message earlier"]')[1]?.disabled).toBe(
    true,
  )
})

it("keeps the queue edit textarea wide with attachments on their own line", async () => {
  const { act } = await import("react")
  const { createRoot } = await import("react-dom/client")
  const container = document.createElement("div")
  document.body.append(container)
  const root = createRoot(container)
  act(() => {
    root.render(
      createElement(MessageQueue, {
        messages: [{ id: "m1", text: "hello", attachments: [] }],
        onEdit: vi.fn(),
        onDelete: vi.fn(),
        variant: "messages",
      }),
    )
  })
  act(() => container.querySelector<HTMLButtonElement>('[aria-label="Edit queued message"]')!.click())
  const field = container.querySelector<HTMLTextAreaElement>("textarea")!
  expect(field.title).toBe("Enter to save, Esc to cancel")
  expect(field.className).toContain("min-w-48")
  expect(field.parentElement!.className).toContain("flex-wrap")
  act(() => root.unmount())
  container.remove()
})
