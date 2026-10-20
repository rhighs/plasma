// @vitest-environment happy-dom
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { expect, it, vi } from "vitest"
import type { QueuedMessage } from "../model/session"
import { MessageQueue } from "./MessageQueue"

function legacyCompletionMessage(sessionCount?: number): QueuedMessage {
  return {
    id: "assistant-completion-worker",
    text: "Legacy completion report\n\nDone",
    attachments: [],
    assistantSessionCompletion: {
      sessionId: "worker",
      title: sessionCount ? `${sessionCount} session results` : "Agent session",
      status: "completed",
      ...(sessionCount ? { sessionCount } : {}),
    },
  }
}

it("labels a pending completion and offers removal without editing or steering it", () => {
  const message = legacyCompletionMessage()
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
  const message = legacyCompletionMessage(3)
  const markup = renderToStaticMarkup(createElement(MessageQueue, { messages: [message] }))
  expect(markup).toContain("3 sessions finished")
  expect(markup).not.toContain("Supercode completion notification")
})

it("does not offer moves across a completion notification", () => {
  const completion = legacyCompletionMessage()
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
