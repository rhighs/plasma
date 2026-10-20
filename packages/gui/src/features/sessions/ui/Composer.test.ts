// @vitest-environment happy-dom
import { act, createElement, memo, useState } from "react"
import { createRoot, type Root } from "react-dom/client"
import { renderToStaticMarkup } from "react-dom/server"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}))
vi.mock("../../source-control/hooks/useProjectBranches", () => ({
  useProjectBranchesState: () => ({
    branches: {
      current: "sc/greeting",
      detached: false,
      branches: [
        { name: "sc/greeting", remote: null, current: true },
        { name: "main", remote: null, current: false },
      ],
    },
    settled: true,
  }),
}))

import { Composer, ComposerAction } from "./Composer"
import { moveQueuedMessage, updateQueuedMessage } from "../model/messageQueue"
import { newSession, type ComposerTurnOptions, type Attachment, type Session } from "../model/session"
import { setComposerDraft } from "../model/draftCache"
import { registerHarness, type HarnessAdapter } from "../../../integrations/harness/core/registry"
import { invalidateSkills, SKILLS_CHANGE_EVENT } from "../../skills/model/skills"
import type { UserQuestionPrompt } from "../model/userQuestion"

function renderAction(busy: boolean, hasValue: boolean, allowBusySubmit = true) {
  return renderToStaticMarkup(
    createElement(ComposerAction, {
      busy,
      hasValue,
      allowBusySubmit,
      onSend: vi.fn(),
      onStop: vi.fn(),
    }),
  )
}

describe("ComposerAction", () => {
  it("shows the given label when typing during a running turn", () => {
    const typed = renderToStaticMarkup(
      createElement(ComposerAction, {
        busy: true,
        hasValue: true,
        label: "Queue message",
        onSend: vi.fn(),
        onStop: vi.fn(),
      }),
    )
    expect(typed).toContain('aria-label="Queue message"')
  })

  it("explains why send is disabled", () => {
    const blocked = renderToStaticMarkup(
      createElement(ComposerAction, {
        busy: false,
        hasValue: false,
        label: "Select a branch or worktree to continue",
        onSend: vi.fn(),
        onStop: vi.fn(),
      }),
    )
    expect(blocked).toContain('title="Select a branch or worktree to continue"')
    expect(blocked).toContain("disabled")
  })

  it("replaces Stop with Send when typing during a running turn", () => {
    const empty = renderAction(true, false)
    expect(empty).toContain('aria-label="Stop"')
    expect(empty).not.toContain('aria-label="Send"')
    expect(empty).toContain('title="Stop (Esc)"')
    expect(empty).toContain("primary-action")
    expect(empty).not.toContain("bg-white")

    const typed = renderAction(true, true)
    expect(typed).toContain('aria-label="Send"')
    expect(typed).toContain("composer-send")
    expect(typed).toContain("primary-action")
    expect(typed).not.toContain('aria-label="Stop"')
  })

  it("keeps Stop while busy when submitting follow-up text is disabled", () => {
    const typed = renderAction(true, true, false)
    expect(typed).toContain('aria-label="Stop"')
    expect(typed).not.toContain('aria-label="Send"')
  })
})

describe("Composer question focus", () => {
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

  const question: UserQuestionPrompt = {
    requestId: 1,
    questions: [
      {
        id: "q1",
        prompt: "Pick one",
        multiSelect: false,
        allowCustom: false,
        options: [{ id: "a", label: "Option A" }],
      },
    ],
  }

  async function renderComposer(
    currentQuestion: UserQuestionPrompt | undefined,
    onQuestionReply: (requestId: number, reply: unknown) => void,
    busy = false,
    focusToken = 0,
    initialDraft?: string,
    onBtwCommand?: (text: string, options?: { draft?: boolean }) => boolean | void,
    onSubmit: (text: string, attachments: Attachment[]) => void = () => {},
    sessionId?: string,
    harness: "claude" | "codex" | "supercode" = "claude",
  ) {
    await act(async () =>
      root.render(
        createElement(Composer, {
          key: sessionId,
          focused: true,
          focusToken,
          harness,
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          initialDraft,
          sessionId,
          onDraftChange: sessionId ? (text) => setComposerDraft(sessionId, text) : undefined,
          hideProjectPicker: true,
          hideBranchPicker: true,
          onFocus: () => {},
          onCwdChange: () => {},
          onModelChange: () => {},
          onRuntimeModeChange: () => {},
          onSubmit,
          onBtwCommand,
          question: currentQuestion,
          onQuestionReply,
          busy,
        }),
      ),
    )
  }

  it("sends server skill IDs, then blocks a stale draft until the skill is removed or reselected", async () => {
    const listSkills = vi.fn(async () => [
      { id: "review-v1", name: "review", description: "Server skill", path: "/repo/review" },
    ])
    registerHarness({ id: "supercode", live: true, listSkills } as HarnessAdapter)
    invalidateSkills()
    const onSubmit = vi.fn(() => true)
    await renderComposer(
      undefined,
      vi.fn(),
      false,
      0,
      "/review inspect",
      undefined,
      onSubmit,
      "server-draft",
      "supercode",
    )
    expect(listSkills).toHaveBeenCalledWith("/repo")
    const send = container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!
    await act(async () => send.click())
    expect(onSubmit).toHaveBeenCalledWith("/review inspect", [], expect.objectContaining({ skillIDs: ["review-v1"] }))

    await renderComposer(
      undefined,
      vi.fn(),
      false,
      0,
      "/review inspect",
      undefined,
      onSubmit,
      "other-draft",
      "supercode",
    )
    listSkills.mockResolvedValue([])
    await act(async () => window.dispatchEvent(new Event(SKILLS_CHANGE_EVENT)))
    expect(container.textContent).toContain("/review is no longer available")
    await act(async () => root.render(null))
    await renderComposer(
      undefined,
      vi.fn(),
      false,
      0,
      "/review inspect",
      undefined,
      onSubmit,
      "other-draft",
      "supercode",
    )
    expect(container.textContent).toContain("/review is no longer available")
    expect(container.querySelector<HTMLButtonElement>('[aria-label="/review is no longer available"]')?.disabled).toBe(
      true,
    )
    const remove = [...container.querySelectorAll("button")].find((button) => button.textContent === "Remove")
    expect(remove).toBeDefined()
    await act(async () => remove!.click())
    expect(container.textContent).not.toContain("is no longer available")
    expect(container.querySelector("textarea")?.value).toBe("inspect")
  })

  it.each([
    ["/btw", ""],
    ["/btw some text here...", "some text here..."],
  ])("routes %s to BTW instead of the main submit", async (draft, text) => {
    const onBtwCommand = vi.fn(() => true)
    const onSubmit = vi.fn()
    await renderComposer(undefined, vi.fn(), false, 0, draft, onBtwCommand, onSubmit)
    const textarea = container.querySelector("textarea")!
    await act(async () =>
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "Enter",
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    expect(onBtwCommand).toHaveBeenCalledWith(text)
    expect(onSubmit).not.toHaveBeenCalled()
    expect(textarea.value).toBe("")
  })

  async function typeInto(textarea: HTMLTextAreaElement, value: string) {
    await act(async () => {
      textarea.value = value
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
  }

  it.each(["models", "connect"])("handles /%s locally without sending a model prompt", async (command) => {
    const onSubmit = vi.fn()
    await renderComposer(undefined, vi.fn(), false, 0, `/${command}`, undefined, onSubmit)
    const textarea = container.querySelector("textarea")!
    await act(async () =>
      textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })),
    )
    expect(onSubmit).not.toHaveBeenCalled()
    expect(textarea.value).toBe("")
    if (command === "models") expect(document.querySelector('input[aria-label="Search models"]')).not.toBeNull()
    if (command === "connect") expect(document.body.textContent).toContain("Connect provider")
  })

  it("opens BTW as soon as `/btw ` is typed and hands over the rest", async () => {
    const onBtwCommand = vi.fn(() => true)
    await renderComposer(undefined, vi.fn(), false, 0, undefined, onBtwCommand)
    const textarea = container.querySelector("textarea")!
    await typeInto(textarea, "/btw")
    expect(onBtwCommand).not.toHaveBeenCalled()

    await typeInto(textarea, "/btw why")
    expect(onBtwCommand).toHaveBeenCalledWith("why", { draft: true })
    expect(textarea.value).toBe("")
  })

  it("keeps keystrokes inside the composer without parent or sibling renders", async () => {
    const noop = () => {}
    const renders = { parent: 0, sibling: 0 }
    const Sibling = memo(() => {
      renders.sibling += 1
      return null
    })
    const draft = { text: "" }
    const onDraftChange = (text: string) => {
      draft.text = text
    }
    const Parent = () => {
      renders.parent += 1
      return createElement(
        "div",
        null,
        createElement(Sibling),
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          hideProjectPicker: true,
          hideBranchPicker: true,
          onDraftChange,
          onFocus: noop,
          onCwdChange: noop,
          onModelChange: noop,
          onRuntimeModeChange: noop,
          onSubmit: noop,
        }),
      )
    }
    await act(async () => root.render(createElement(Parent)))
    const textarea = container.querySelector("textarea")!
    const before = { ...renders }
    const text = "plain words with no triggers"
    for (let i = 1; i <= text.length; i++) await typeInto(textarea, text.slice(0, i))
    expect(textarea.value).toBe(text)
    expect(draft.text).toBe(text)
    expect(renders).toEqual(before)
  })

  it("leaves a typed `/btw ` alone when BTW is unavailable", async () => {
    const onBtwCommand = vi.fn(() => false)
    await renderComposer(undefined, vi.fn(), false, 0, undefined, onBtwCommand)
    const textarea = container.querySelector("textarea")!
    await typeInto(textarea, "/btw ")
    expect(textarea.value).toBe("/btw ")
  })

  it("keeps the draft when onBtwCommand rejects the command", async () => {
    const onBtwCommand = vi.fn(() => false)
    const onSubmit = vi.fn()
    await renderComposer(undefined, vi.fn(), false, 0, "/btw", onBtwCommand, onSubmit)
    const textarea = container.querySelector("textarea")!
    await act(async () =>
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "Enter",
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    expect(onBtwCommand).toHaveBeenCalledWith("")
    expect(onSubmit).not.toHaveBeenCalled()
    expect(textarea.value).toBe("/btw")
  })

  it("clears the draft when the reset token advances", async () => {
    const onDraftChange = vi.fn()
    const props = {
      focused: true,
      harness: "claude" as const,
      model: "claude-sonnet",
      runtimeMode: "supervised" as const,
      executionCwd: "/repo",
      hideProjectPicker: true,
      hideBranchPicker: true,
      initialDraft: "something here...",
      draftResetToken: 1,
      onDraftChange,
      onFocus: vi.fn(),
      onCwdChange: vi.fn(),
      onModelChange: vi.fn(),
      onRuntimeModeChange: vi.fn(),
      onSubmit: vi.fn(),
    }
    await act(async () => root.render(createElement(Composer, props)))
    expect(container.querySelector("textarea")?.value).toBe("something here...")

    await act(async () => root.render(createElement(Composer, { ...props, draftResetToken: 2 })))
    expect(container.querySelector("textarea")?.value).toBe("")
    expect(onDraftChange).toHaveBeenLastCalledWith("")
  })

  it("keeps drafts and blocks sending until a working copy is selected", async () => {
    const onSubmit = vi.fn()
    const props = {
      harness: "claude" as const,
      model: "claude-sonnet",
      runtimeMode: "supervised" as const,
      executionCwd: "/deleted-worktree",
      hideProjectPicker: true,
      hideBranchPicker: true,
      initialDraft: "Continue this feature",
      onFocus: vi.fn(),
      onCwdChange: vi.fn(),
      onModelChange: vi.fn(),
      onRuntimeModeChange: vi.fn(),
      onSubmit,
    }
    await act(async () => root.render(createElement(Composer, { ...props, worktreeRemoved: true })))
    const textarea = container.querySelector("textarea")!
    const send = container.querySelector<HTMLButtonElement>('[aria-label="Select a branch or worktree to continue"]')!
    expect(send.disabled).toBe(true)
    expect(textarea.placeholder).toContain("Select a branch or worktree")
    await act(async () =>
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "Enter",
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    expect(onSubmit).not.toHaveBeenCalled()
    expect(textarea.value).toBe("Continue this feature")
    await act(async () => root.render(createElement(Composer, { ...props, worktreeRemoved: false })))
    expect(send.disabled).toBe(false)
    await act(async () => send.click())
    expect(onSubmit).toHaveBeenCalledWith("Continue this feature", [], {
      intent: "default",
    })
  })

  it("places the caret at the end of an initial draft", async () => {
    const initialDraft = "Comment on src/App.tsx:42\n\n"
    await renderComposer(undefined, vi.fn(), false, 0, initialDraft)

    const textarea = container.querySelector("textarea")!
    expect(textarea.value).toBe(initialDraft)
    expect(textarea.selectionStart).toBe(initialDraft.length)
    expect(textarea.selectionEnd).toBe(initialDraft.length)
  })

  it("keeps /plan in the text beside its pill and submits with the plan intent", async () => {
    const onSubmit = vi.fn(() => true)
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          initialDraft: "/pla",
          hideProjectPicker: true,
          hideBranchPicker: true,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
        }),
      ),
    )
    const textarea = container.querySelector("textarea")!
    await act(async () => textarea.dispatchEvent(new Event("input", { bubbles: true })))
    const command = Array.from(container.querySelectorAll<HTMLButtonElement>('[role="option"]')).find((button) =>
      button.textContent?.includes("/plan"),
    )
    await act(async () => command!.click())
    expect(textarea.value).toBe("/plan ")
    expect(container.querySelector('[aria-label="Turn off Plan mode"]')).not.toBeNull()
    await act(async () => {
      textarea.value += "sketch the refactor"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())
    expect(onSubmit).toHaveBeenLastCalledWith("sketch the refactor", [], {
      intent: "plan",
    })
  })

  it("keeps a picked /plan in the text beside its pill and submits with the plan intent", async () => {
    const onSubmit = vi.fn(() => true)
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          initialDraft: "/pla",
          hideProjectPicker: true,
          hideBranchPicker: true,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
        }),
      ),
    )
    const textarea = container.querySelector("textarea")!
    await act(async () => textarea.dispatchEvent(new Event("input", { bubbles: true })))
    const command = Array.from(container.querySelectorAll<HTMLButtonElement>('[role="option"]')).find((button) =>
      button.textContent?.includes("/plan"),
    )
    expect(command).toBeDefined()
    await act(async () => command!.click())
    expect(textarea.value).toBe("/plan ")
    expect(container.querySelector('[aria-label="Turn off Plan mode"]')).not.toBeNull()
    await act(async () => {
      textarea.value += "sketch the refactor"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())
    expect(onSubmit).toHaveBeenLastCalledWith("sketch the refactor", [], {
      intent: "plan",
    })
  })

  it("offers /orchestrator in the slash picker and submits with the orchestrate intent", async () => {
    const onSubmit = vi.fn(() => true)
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          initialDraft: "/orch",
          hideProjectPicker: true,
          hideBranchPicker: true,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
        }),
      ),
    )
    const textarea = container.querySelector("textarea")!
    await act(async () => textarea.dispatchEvent(new Event("input", { bubbles: true })))
    const command = Array.from(container.querySelectorAll<HTMLButtonElement>('[role="option"]')).find((button) =>
      button.textContent?.includes("/orchestrator"),
    )
    expect(command).toBeDefined()
    await act(async () => command!.click())
    expect(textarea.value).toBe("/orchestrator ")
    expect(container.querySelector('[aria-label="Turn off Orchestrator mode"]')).not.toBeNull()
    await act(async () => {
      textarea.value += "ship the release"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    const send = container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!
    await act(async () => send.click())
    expect(onSubmit).toHaveBeenLastCalledWith("ship the release", [], {
      intent: "orchestrate",
    })

    await act(async () => {
      textarea.value = "/orchestrator fix the build"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    await act(async () => send.click())
    expect(onSubmit).toHaveBeenLastCalledWith("fix the build", [], {
      intent: "orchestrate",
    })
  })

  it("clears the parent draft before submit so a remounting composer stays empty", async () => {
    let parentDraft = "Ship the empty-state fix"
    const onDraftChange = vi.fn((text: string) => {
      parentDraft = text
    })
    const baseProps = {
      focused: true,
      harness: "claude" as const,
      model: "claude-sonnet",
      runtimeMode: "supervised" as const,
      executionCwd: "/repo",
      hideProjectPicker: true,
      hideBranchPicker: true,
      initialDraft: parentDraft,
      onDraftChange,
      onFocus: vi.fn(),
      onCwdChange: vi.fn(),
      onModelChange: vi.fn(),
      onRuntimeModeChange: vi.fn(),
    }
    const onSubmit = vi.fn(() => {
      act(() =>
        root.render(
          createElement(Composer, {
            ...baseProps,
            key: "docked",
            initialDraft: parentDraft,
            onSubmit,
          }),
        ),
      )
      return true
    })
    await act(async () => root.render(createElement(Composer, { ...baseProps, key: "empty", onSubmit })))

    const textarea = container.querySelector("textarea")!
    expect(textarea.value).toBe("Ship the empty-state fix")
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())

    expect(onSubmit).toHaveBeenCalledWith("Ship the empty-state fix", [], {
      intent: "default",
    })
    expect(onDraftChange).toHaveBeenCalledWith("")
    expect(parentDraft).toBe("")
    expect(textarea.value).toBe("")
  })

  it("restores the draft when submit is rejected", async () => {
    let parentDraft = "Blocked while orchestration is paused"
    const onDraftChange = vi.fn((text: string) => {
      parentDraft = text
    })
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          hideProjectPicker: true,
          hideBranchPicker: true,
          initialDraft: parentDraft,
          onDraftChange,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit: () => false,
        }),
      ),
    )

    const textarea = container.querySelector("textarea")!
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())

    expect(textarea.value).toBe("Blocked while orchestration is paused")
    expect(parentDraft).toBe("Blocked while orchestration is paused")
  })

  it("does not restore a failed resend over newer composer text", async () => {
    let recallLastTurn: (() => void) | undefined
    let rejectResend: ComposerTurnOptions["onResendRejected"]
    const onSubmit = vi.fn((_text: string, _files: Attachment[], options?: ComposerTurnOptions) => {
      rejectResend = options?.onResendRejected
      return true
    })

    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "pi",
          model: "pi:default",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          hideProjectPicker: true,
          hideBranchPicker: true,
          editLastTurnSupported: true,
          lastTurnRecall: { text: "Original prompt", attachments: [] },
          onRecallLastTurnReady: (recall) => {
            recallLastTurn = recall
          },
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
        }),
      ),
    )

    await act(async () => recallLastTurn?.())
    const textarea = container.querySelector("textarea")!
    expect(textarea.value).toBe("Original prompt")

    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())
    await act(async () => {
      textarea.value = "New prompt"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    await act(async () => rejectResend?.({ providerRewound: false }))

    expect(textarea.value).toBe("New prompt")
  })

  it("retries an already rewound prompt as a normal submission", async () => {
    let recallLastTurn: (() => void) | undefined
    let rejectResend: ComposerTurnOptions["onResendRejected"]
    const onSubmit = vi.fn((_text: string, _files: Attachment[], options?: ComposerTurnOptions) => {
      rejectResend = options?.onResendRejected
      return true
    })

    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "pi",
          model: "pi:default",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          hideProjectPicker: true,
          hideBranchPicker: true,
          editLastTurnSupported: true,
          lastTurnRecall: { text: "Edited prompt", attachments: [] },
          onRecallLastTurnReady: (recall) => {
            recallLastTurn = recall
          },
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
        }),
      ),
    )

    await act(async () => recallLastTurn?.())
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())
    await act(async () => rejectResend?.({ providerRewound: true }))

    const textarea = container.querySelector("textarea")!
    expect(textarea.value).toBe("Edited prompt")
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())

    expect(onSubmit).toHaveBeenCalledTimes(2)
    expect(onSubmit.mock.calls[1][2]).toEqual({ intent: "default" })
  })

  it("preserves attachment ownership when a resend is restored", async () => {
    const createObjectURL = vi.fn(() => "blob:owned")
    const revokeObjectURL = vi.fn()
    vi.stubGlobal("URL", { createObjectURL, revokeObjectURL })
    let recallLastTurn: (() => void) | undefined
    let rejectResend: ComposerTurnOptions["onResendRejected"]
    const borrowed: Attachment = {
      id: "borrowed",
      name: "borrowed.png",
      mimeType: "image/png",
      kind: "image",
      size: 3,
      previewUrl: "blob:borrowed",
    }
    const onSubmit = vi.fn((_text: string, _files: Attachment[], options?: ComposerTurnOptions) => {
      rejectResend = options?.onResendRejected
      return true
    })

    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "pi",
          model: "pi:default",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          hideProjectPicker: true,
          hideBranchPicker: true,
          editLastTurnSupported: true,
          lastTurnRecall: {
            text: "Edited prompt",
            attachments: [borrowed],
          },
          onRecallLastTurnReady: (recall) => {
            recallLastTurn = recall
          },
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
        }),
      ),
    )

    await act(async () => recallLastTurn?.())
    const owned = new File(["new"], "owned.png", { type: "image/png" })
    const paste = new Event("paste", { bubbles: true, cancelable: true })
    Object.defineProperty(paste, "clipboardData", {
      value: {
        getData: () => "",
        files: [owned],
        items: [
          {
            kind: "file",
            type: owned.type,
            getAsFile: () => owned,
          },
        ],
      },
    })
    await act(async () => {
      container.querySelector("textarea")!.dispatchEvent(paste)
      await new Promise((resolve) => setTimeout(resolve, 20))
    })

    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Send"]')!.click())
    await act(async () => rejectResend?.({ providerRewound: false }))
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Remove owned.png"]')!.click())
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Remove borrowed.png"]')!.click())

    expect(createObjectURL).toHaveBeenCalledOnce()
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:owned")
    expect(revokeObjectURL).not.toHaveBeenCalledWith("blob:borrowed")
  })

  it("saves a new message as a draft without submitting it", async () => {
    const onSubmit = vi.fn()
    const onSaveDraft = vi.fn()
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          hideProjectPicker: true,
          hideBranchPicker: true,
          canSaveDraft: true,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
          onSaveDraft,
        }),
      ),
    )

    await act(async () =>
      container.querySelector<HTMLButtonElement>('[aria-label="Add files or choose a mode"]')!.click(),
    )
    const draftMode = [...document.querySelectorAll<HTMLButtonElement>("button")].find((button) =>
      button.textContent?.includes("Save this message"),
    )
    expect(draftMode).toBeDefined()
    await act(async () => draftMode!.click())

    const textarea = container.querySelector("textarea")!
    await act(async () => {
      textarea.value = "Explore a quieter empty state"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    const save = container.querySelector<HTMLButtonElement>('[aria-label="Save draft"]')
    expect(save?.disabled).toBe(false)
    await act(async () => save!.click())

    expect(onSaveDraft).toHaveBeenCalledWith("Explore a quieter empty state", [])
    expect(onSubmit).not.toHaveBeenCalled()
    expect(textarea.value).toBe("")
  })

  it("saves a /draft message as a draft and keeps the command in the text", async () => {
    const onSubmit = vi.fn()
    const onSaveDraft = vi.fn()
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          executionCwd: "/repo",
          initialDraft: "/dra",
          hideProjectPicker: true,
          hideBranchPicker: true,
          canSaveDraft: true,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit,
          onSaveDraft,
        }),
      ),
    )
    const textarea = container.querySelector("textarea")!
    await act(async () => textarea.dispatchEvent(new Event("input", { bubbles: true })))
    const command = Array.from(container.querySelectorAll<HTMLButtonElement>('[role="option"]')).find((button) =>
      button.textContent?.includes("/draft"),
    )
    expect(command).toBeDefined()
    await act(async () => command!.click())
    expect(textarea.value).toBe("/draft ")
    expect(container.querySelector('[title="Turn off Draft mode"]')).not.toBeNull()
    await act(async () => {
      textarea.value += "Explore a quieter empty state"
      textarea.dispatchEvent(new Event("input", { bubbles: true }))
    })
    const save = container.querySelector<HTMLButtonElement>('[aria-label="Save draft"]')
    expect(save).not.toBeNull()
    await act(async () => save!.click())

    expect(onSaveDraft).toHaveBeenCalledWith("Explore a quieter empty state", [])
    expect(onSubmit).not.toHaveBeenCalled()
    expect(textarea.value).toBe("")
  })

  it("locks a started session to its worktree while keeping its branch editable", async () => {
    await act(async () =>
      root.render(
        createElement(Composer, {
          focused: true,
          harness: "claude",
          model: "claude-sonnet",
          runtimeMode: "supervised",
          cwd: "/repo",
          executionCwd: "/repo-worktrees/sc-greeting",
          hideProjectPicker: true,
          onFocus: vi.fn(),
          onCwdChange: vi.fn(),
          onWorktreeChange: vi.fn(async () => {}),
          onModelChange: vi.fn(),
          onRuntimeModeChange: vi.fn(),
          onSubmit: vi.fn(),
        }),
      ),
    )

    const workspace = container.querySelector('[aria-label="Workspace Worktree"]')
    expect(workspace?.tagName).toBe("DIV")
    expect(container.querySelector('[aria-label="Choose working copy"]')).toBeNull()
    expect(container.querySelector('[aria-label="Branch sc/greeting"]')).not.toBeNull()
  })

  it("toggles a draft between the current checkout and a new worktree", async () => {
    const onWorkspaceModeChange = vi.fn()
    const onWorktreeBaseChange = vi.fn()
    const props = {
      focused: true,
      harness: "claude" as const,
      model: "claude-sonnet",
      runtimeMode: "supervised" as const,
      cwd: "/repo",
      executionCwd: "/repo",
      branch: "main",
      hideProjectPicker: true,
      draftWorkspace: true,
      onFocus: vi.fn(),
      onCwdChange: vi.fn(),
      onBranchChange: vi.fn(async () => {}),
      onWorktreeChange: vi.fn(async () => {}),
      onWorkspaceModeChange,
      onWorktreeBaseChange,
      onModelChange: vi.fn(),
      onRuntimeModeChange: vi.fn(),
      onSubmit: vi.fn(),
    }
    await act(async () => root.render(createElement(Composer, { ...props, workspaceMode: "current" })))
    const textarea = container.querySelector("textarea")!
    const workspace = container.querySelector<HTMLButtonElement>('[aria-label="Workspace Current checkout"]')!
    expect(container.querySelector('[aria-label="Branch main"]')).not.toBeNull()
    await act(async () => workspace.click())
    expect(document.body.textContent).toContain("Existing worktree…")
    expect(container.querySelector('[aria-label="Branch main"]')).not.toBeNull()
    await act(async () => workspace.click())

    await act(async () =>
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "g",
          ctrlKey: true,
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    expect(onWorkspaceModeChange).toHaveBeenLastCalledWith("worktree", "main")

    await act(async () => root.render(createElement(Composer, { ...props, workspaceMode: "worktree" })))
    await act(async () =>
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "G",
          ctrlKey: true,
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    expect(onWorkspaceModeChange).toHaveBeenLastCalledWith("current", undefined)

    await act(async () =>
      root.render(
        createElement(Composer, {
          ...props,
          branch: undefined,
          workspaceMode: "current",
        }),
      ),
    )
    await act(async () =>
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", {
          key: "g",
          ctrlKey: true,
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      ),
    )
    expect(onWorkspaceModeChange).toHaveBeenLastCalledWith("worktree", "sc/greeting")

    await act(async () =>
      root.render(
        createElement(Composer, {
          ...props,
          branch: undefined,
          workspaceMode: "worktree",
          worktreeBase: "HEAD",
        }),
      ),
    )
    expect(onWorktreeBaseChange).toHaveBeenLastCalledWith("sc/greeting")
  })

  it("returns focus to the composer textarea once a question is answered", async () => {
    const onQuestionReply = vi.fn()
    await renderComposer(question, onQuestionReply)

    await act(async () => (container.querySelector("button[aria-pressed]") as HTMLButtonElement).click())
    await act(async () => (container.querySelector('button[type="submit"]') as HTMLButtonElement).click())
    expect(onQuestionReply).toHaveBeenCalledWith(1, {
      kind: "answered",
      answers: { q1: ["a"] },
    })

    // The real app clears `question` once onQuestionReply resolves it.
    await renderComposer(undefined, onQuestionReply)

    expect(document.activeElement).toBe(container.querySelector("textarea"))
  })

  it("returns focus to the composer textarea once the agent turn finishes", async () => {
    await renderComposer(undefined, vi.fn(), true)
    const textarea = container.querySelector("textarea") as HTMLTextAreaElement

    const decoy = document.createElement("input")
    document.body.append(decoy)
    decoy.focus()
    expect(document.activeElement).toBe(decoy)

    await renderComposer(undefined, vi.fn(), false)

    expect(document.activeElement).toBe(textarea)
    decoy.remove()
  })

  it("returns focus to the composer textarea when focusToken bumps while already focused", async () => {
    await renderComposer(undefined, vi.fn())
    const textarea = container.querySelector("textarea") as HTMLTextAreaElement

    const decoy = document.createElement("input")
    document.body.append(decoy)
    decoy.focus()
    expect(document.activeElement).toBe(decoy)

    // `focused` never changes value here (stays true throughout) — mirrors a
    // real window blur/refocus, where React's composerFocused state doesn't
    // change even though the OS took DOM focus away and back.
    await renderComposer(undefined, vi.fn(), false, 1)

    expect(document.activeElement).toBe(textarea)
    decoy.remove()
  })

  it("does not steal focus from a control inside a different composer", async () => {
    await renderComposer(undefined, vi.fn(), true)

    // Simulates focus reaching another mounted Composer's control via
    // keyboard Tab navigation, which never fires the onMouseDown-based
    // onFocus that would normally update which pane is "focused".
    const otherComposer = document.createElement("div")
    otherComposer.setAttribute("data-composer", "")
    const otherInput = document.createElement("textarea")
    otherComposer.append(otherInput)
    document.body.append(otherComposer)
    otherInput.focus()
    expect(document.activeElement).toBe(otherInput)

    await renderComposer(undefined, vi.fn(), false)

    expect(document.activeElement).toBe(otherInput)
    otherComposer.remove()
  })

  it("takes focus from a composer in a hidden session", async () => {
    const hiddenSession = document.createElement("div")
    hiddenSession.setAttribute("aria-hidden", "true")
    const hiddenComposer = document.createElement("div")
    hiddenComposer.setAttribute("data-composer", "")
    const hiddenInput = document.createElement("textarea")
    hiddenComposer.append(hiddenInput)
    hiddenSession.append(hiddenComposer)
    document.body.append(hiddenSession)
    hiddenInput.focus()
    expect(document.activeElement).toBe(hiddenInput)

    await renderComposer(undefined, vi.fn())

    expect(document.activeElement).toBe(container.querySelector("textarea"))
    hiddenSession.remove()
  })

  it("does not steal focus from a picker portaled outside the composer", async () => {
    await renderComposer(undefined, vi.fn(), true)

    // Popover.tsx portals picker content directly into document.body, so it
    // never sits under this composer's own [data-composer] subtree.
    const portaledPicker = document.createElement("div")
    portaledPicker.setAttribute("data-model-picker", "")
    const searchInput = document.createElement("input")
    portaledPicker.append(searchInput)
    document.body.append(portaledPicker)
    searchInput.focus()
    expect(document.activeElement).toBe(searchInput)

    await renderComposer(undefined, vi.fn(), false)

    expect(document.activeElement).toBe(searchInput)
    portaledPicker.remove()
  })
})

describe("Composer queued messages", () => {
  const file: Attachment = { id: "file", name: "notes.txt", mimeType: "text/plain", kind: "file", size: 1 }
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

  function Harness({ initial }: { initial: Session }) {
    const [session, setSession] = useState(initial)
    return createElement(Composer, {
      focused: true,
      focusToken: 0,
      harness: "claude",
      model: "claude-sonnet",
      runtimeMode: "supervised",
      executionCwd: "/repo",
      hideProjectPicker: true,
      hideBranchPicker: true,
      onFocus: () => {},
      onCwdChange: () => {},
      onModelChange: () => {},
      onRuntimeModeChange: () => {},
      onSubmit: () => {},
      busy: true,
      queuedMessages: session.queuedMessages,
      sendingQueuedMessageId: session.sendingQueuedMessageId,
      onMoveQueuedMessage: (id, direction) => setSession((prev) => moveQueuedMessage(prev, id, direction)),
      onEditQueuedMessage: (id, text, attachments) =>
        setSession((prev) => updateQueuedMessage(prev, id, { text, attachments })),
    })
  }

  function session(patch: Partial<Session> = {}): Session {
    return {
      ...newSession("claude", "/repo"),
      queuedMessages: [
        { id: "a", text: "first", attachments: [file] },
        { id: "b", text: "second", attachments: [] },
        { id: "c", text: "third", attachments: [] },
      ],
      ...patch,
    }
  }

  const buttons = (label: string) => [...container.querySelectorAll<HTMLButtonElement>(`[aria-label="${label}"]`)]

  it("reorders through the move buttons and disables the boundaries", async () => {
    await act(async () => root.render(createElement(Harness, { initial: session() })))
    expect(buttons("Move queued message earlier").map((b) => b.disabled)).toEqual([true, false, false])
    expect(buttons("Move queued message later").map((b) => b.disabled)).toEqual([false, false, true])
    await act(async () => buttons("Move queued message earlier")[2].click())
    expect(container.textContent!.indexOf("third")).toBeLessThan(container.textContent!.indexOf("second"))
    await act(async () => buttons("Move queued message later")[0].click())
    const text = container.textContent!
    expect(text.indexOf("third")).toBeLessThan(text.indexOf("first"))
    expect(text.indexOf("first")).toBeLessThan(text.indexOf("second"))
  })

  it("does not move across the message that is being sent", async () => {
    await act(async () => root.render(createElement(Harness, { initial: session({ sendingQueuedMessageId: "a" }) })))
    expect(buttons("Move queued message later")[0].disabled).toBe(true)
    expect(buttons("Move queued message earlier")[1].disabled).toBe(true)
    expect(buttons("Move queued message later")[1].disabled).toBe(false)
    await act(async () => buttons("Move queued message earlier")[1].click())
    expect(container.textContent!.indexOf("first")).toBeLessThan(container.textContent!.indexOf("second"))
  })

  it("saves edited text and a removed attachment", async () => {
    await act(async () => root.render(createElement(Harness, { initial: session() })))
    await act(async () => buttons("Edit queued message")[0].click())
    await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Remove notes.txt"]')!.click())
    const field = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="Edit queued message"]')!
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(field, "first edited")
      field.dispatchEvent(new Event("input", { bubbles: true }))
    })
    await act(async () => buttons("Save queued message")[0].click())
    expect(container.textContent).toContain("first edited")
    await act(async () => buttons("Edit queued message")[0].click())
    expect(container.querySelector('[aria-label="Remove notes.txt"]')).toBeNull()
  })
})
