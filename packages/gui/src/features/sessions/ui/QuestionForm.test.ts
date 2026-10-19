// @vitest-environment happy-dom
import { act, createElement } from "react"
import { createRoot, type Root } from "react-dom/client"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { QuestionForm } from "./QuestionForm"
import { clearQuestionDraft } from "../model/questionDraft"
import type { UserQuestionPrompt, UserQuestionReply } from "../model/userQuestion"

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

function prompt(multiSelect = false): UserQuestionPrompt {
  return {
    requestId: 7,
    questions: [
      {
        id: "colour",
        prompt: "Pick a colour",
        multiSelect,
        allowCustom: false,
        options: [
          { id: "red", label: "Red" },
          { id: "green", label: "Green" },
          { id: "blue", label: "Blue" },
        ],
      },
    ],
  }
}

function renderQuestion(onReply: (requestId: number, reply: UserQuestionReply) => void = vi.fn(), multiSelect = false) {
  act(() =>
    root.render(
      createElement(QuestionForm, {
        prompt: prompt(multiSelect),
        onReply,
      }),
    ),
  )
  return Array.from(container.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"))
}

function keyDown(target: Element, key: string) {
  act(() => {
    target.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }))
  })
}

describe("QuestionForm keyboard navigation", () => {
  it("moves the highlighted option with arrow keys and selects it with Enter", () => {
    const onReply = vi.fn()
    const options = renderQuestion(onReply)

    expect(options[0].tabIndex).toBe(0)
    expect(options[1].tabIndex).toBe(-1)
    act(() => options[0].focus())

    keyDown(options[0], "ArrowDown")
    expect(document.activeElement).toBe(options[1])
    expect(options[1].dataset.highlighted).toBe("true")
    expect(options[1].tabIndex).toBe(0)

    keyDown(options[1], "Enter")
    expect(options[1].getAttribute("aria-pressed")).toBe("true")

    act(() => container.querySelector<HTMLButtonElement>('button[type="submit"]')!.click())
    expect(onReply).toHaveBeenCalledWith(7, {
      kind: "answered",
      answers: { colour: ["green"] },
    })
  })

  it("wraps arrow navigation and supports Home and End", () => {
    const options = renderQuestion()
    act(() => options[0].focus())

    keyDown(options[0], "ArrowUp")
    expect(document.activeElement).toBe(options[2])

    keyDown(options[2], "Home")
    expect(document.activeElement).toBe(options[0])

    keyDown(options[0], "End")
    expect(document.activeElement).toBe(options[2])
  })

  it("uses number keys to focus and select the matching option", () => {
    const options = renderQuestion()
    act(() => options[0].focus())

    keyDown(options[0], "3")

    expect(document.activeElement).toBe(options[2])
    expect(options[2].getAttribute("aria-pressed")).toBe("true")
    expect(options[2].getAttribute("aria-keyshortcuts")).toBe("3")
  })

  it("toggles highlighted options for multi-select questions", () => {
    const options = renderQuestion(vi.fn(), true)
    act(() => options[0].focus())

    keyDown(options[0], "Enter")
    keyDown(options[0], "ArrowDown")
    keyDown(options[1], " ")

    expect(options[0].getAttribute("aria-pressed")).toBe("true")
    expect(options[1].getAttribute("aria-pressed")).toBe("true")

    keyDown(options[1], " ")
    expect(options[1].getAttribute("aria-pressed")).toBe("false")
  })
})

describe("QuestionForm steps", () => {
  function twoQuestions(): UserQuestionPrompt {
    return {
      requestId: 9,
      questions: [
        {
          id: "colour",
          prompt: "Pick a colour",
          multiSelect: false,
          allowCustom: false,
          options: [
            { id: "red", label: "Red" },
            { id: "green", label: "Green" },
          ],
        },
        {
          id: "size",
          prompt: "Pick a size",
          multiSelect: false,
          allowCustom: false,
          options: [
            { id: "small", label: "Small" },
            { id: "large", label: "Large" },
          ],
        },
      ],
    }
  }

  function button(label: string): HTMLButtonElement {
    const match = Array.from(container.querySelectorAll("button")).find((item) => item.textContent?.trim() === label)
    if (!match) throw new Error(`No button labelled ${label}`)
    return match
  }

  it("returns to the previous question with its answer and submits the change", () => {
    const onReply = vi.fn()
    act(() => root.render(createElement(QuestionForm, { prompt: twoQuestions(), onReply })))
    expect(container.textContent).not.toContain("Back")

    act(() => button("Red").click())
    act(() => button("Continue").click())
    expect(container.textContent).toContain("Pick a size")

    act(() => button("Back").click())
    expect(container.textContent).toContain("Pick a colour")
    expect(button("Red").getAttribute("aria-pressed")).toBe("true")

    act(() => button("Green").click())
    act(() => button("Continue").click())
    act(() => button("Large").click())
    act(() => button("Continue").click())

    expect(onReply).toHaveBeenCalledWith(9, {
      kind: "answered",
      answers: { colour: ["green"], size: ["large"] },
    })
  })

  it("hides Skip for a required question and blocks Continue until answered", () => {
    const onReply = vi.fn()
    const req = twoQuestions()
    req.questions[0]!.required = true
    act(() => root.render(createElement(QuestionForm, { prompt: req, onReply })))
    expect(container.textContent).toContain("Required")
    expect(Array.from(container.querySelectorAll("button")).some((b) => b.textContent?.trim() === "Skip")).toBe(false)
    expect(button("Continue").disabled).toBe(true)

    act(() => button("Red").click())
    expect(button("Continue").disabled).toBe(false)
    act(() => button("Continue").click())
    expect(container.textContent).toContain("Skip")
    act(() => button("Skip").click())

    expect(onReply).toHaveBeenCalledWith(9, { kind: "answered", answers: { colour: ["red"] } })
  })

  it("locks the form after the final submit", () => {
    const onReply = vi.fn()
    act(() => root.render(createElement(QuestionForm, { prompt: prompt(), onReply })))
    act(() => button("Red").click())
    act(() => button("Continue").click())
    expect(button("Sending…").disabled).toBe(true)
    act(() => button("Sending…").click())
    expect(onReply).toHaveBeenCalledTimes(1)
  })
})

describe("QuestionForm drafts and expiry", () => {
  const keyed = (extra: Partial<UserQuestionPrompt> = {}): UserQuestionPrompt => ({
    ...prompt(),
    draftKey: "form:test-draft",
    ...extra,
  })
  const mount = (p: UserQuestionPrompt, onReply = vi.fn()) =>
    act(() => root.render(createElement(QuestionForm, { prompt: p, onReply })))

  afterEach(() => clearQuestionDraft("form:test-draft"))

  it("restores an unsent selection after the form unmounts and returns", () => {
    mount(keyed())
    const options = Array.from(container.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"))
    act(() => options[2].click())
    act(() => root.unmount())
    root = createRoot(container)
    mount(keyed({ requestId: 8 }))
    const restored = Array.from(container.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"))
    expect(restored[2].getAttribute("aria-pressed")).toBe("true")
  })

  it("does not restore a draft cleared by resolution", () => {
    mount(keyed())
    act(() => Array.from(container.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"))[1].click())
    act(() => root.unmount())
    clearQuestionDraft("form:test-draft")
    root = createRoot(container)
    mount(keyed({ requestId: 9 }))
    const fresh = Array.from(container.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"))
    expect(fresh.every((button) => button.getAttribute("aria-pressed") === "false")).toBe(true)
  })

  it("blocks submission once the deadline passed", () => {
    const onReply = vi.fn()
    mount(keyed({ expiresAt: Date.now() - 1000 }), onReply)
    act(() => Array.from(container.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"))[0].click())
    const submit = container.querySelector<HTMLButtonElement>('button[type="submit"]')!
    expect(submit.disabled).toBe(true)
    expect(container.querySelector("[data-question-expiry]")?.textContent).toBe("Expired")
    expect(onReply).not.toHaveBeenCalled()
  })
})
