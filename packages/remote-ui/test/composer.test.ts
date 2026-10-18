import { describe, expect, mock, test } from "bun:test"
import type { ComposerState, QueuedPrompt } from "../src/components/composer.js"

/**
 * Bun cannot parse react-native's Flow entry (`import typeof`), so the platform
 * module is stubbed before the module under test is loaded. The functions under
 * test are pure and never touch a primitive; the stub only lets the graph load.
 */
mock.module("react-native", () => ({
  ActivityIndicator: () => null,
  Pressable: () => null,
  ScrollView: () => null,
  StyleSheet: { hairlineWidth: 1 },
  Text: () => null,
  TextInput: () => null,
  View: () => null,
  useColorScheme: () => "dark",
}))

const {
  bypassAccessID,
  composerAction,
  composerActionLabel,
  composerPlaceholder,
  composerRefusalNote,
  draftAfter,
  leadToken,
  modeLabel,
  modeOf,
  noCapabilities,
  offerableAccess,
  queuePausedNote,
  queuedLabel,
  resolveCapabilities,
  setMode,
} = await import("../src/components/composer.js")

/** A reachable, writable session with nothing typed and nothing running. */
const composing: ComposerState = { value: "", busy: false, connected: true, readOnly: false }

describe("what the primary control does with a draft", () => {
  test("an idle draft is sent, with the product's default delivery", () => {
    expect(composerAction({ ...composing, value: "fix the failing test" })).toEqual({
      kind: "send",
      text: "fix the failing test",
      delivery: "steer",
    })
  })

  test("a draft written while the agent runs is queued, not sent", () => {
    const sent = composerAction({ ...composing, value: "then update the docs" })
    const queued = composerAction({ ...composing, value: "then update the docs", busy: true })
    expect(queued).toEqual({ kind: "queue", text: "then update the docs", delivery: "queue" })
    // A queued send is a different act from a sent one, and the control says which.
    expect(queued.kind).not.toBe(sent.kind)
    expect(composerActionLabel(sent)).toBe("Send")
    expect(composerActionLabel(queued)).toBe("Queue message")
  })

  test("the field stays editable while the agent runs: only an empty draft becomes Stop", () => {
    expect(composerAction({ ...composing, busy: true })).toEqual({ kind: "stop" })
    expect(composerActionLabel({ kind: "stop" })).toBe("Stop")
  })

  test("an idle empty draft is not a submission", () => {
    expect(composerAction(composing)).toEqual({ kind: "refused", reason: "empty" })
  })

  test("whitespace alone is an empty draft, not a message", () => {
    expect(composerAction({ ...composing, value: "  \n " })).toEqual({ kind: "refused", reason: "empty" })
    expect(composerAction({ ...composing, value: " \n ", busy: true })).toEqual({ kind: "stop" })
  })
})

describe("a state that cannot submit refuses, and keeps the draft", () => {
  test("a read-only session cannot send", () => {
    const action = composerAction({ ...composing, value: "delete the branch", readOnly: true })
    expect(action).toEqual({ kind: "refused", reason: "read-only" })
    expect(draftAfter(action, "delete the branch")).toBe("delete the branch")
    expect(composerActionLabel(action)).toBe("Read only")
    expect(composerRefusalNote(action)).toContain("Read only")
  })

  test("a machine the client cannot reach cannot send, and says the draft is kept", () => {
    const action = composerAction({ ...composing, value: "ship it", connected: false })
    expect(action).toEqual({ kind: "refused", reason: "offline" })
    expect(draftAfter(action, "ship it")).toBe("ship it")
    expect(composerActionLabel(action)).toBe("Offline")
    expect(composerRefusalNote(action)).toContain("Offline")
  })

  test("a refused control cannot stop a run either, and read-only outranks busy", () => {
    expect(composerAction({ ...composing, busy: true, readOnly: true })).toEqual({
      kind: "refused",
      reason: "read-only",
    })
    expect(composerAction({ ...composing, busy: true, connected: false })).toEqual({
      kind: "refused",
      reason: "offline",
    })
  })

  test("a submission clears the draft; a refusal and a stop keep it", () => {
    expect(draftAfter(composerAction({ ...composing, value: "go" }), "go")).toBe("")
    expect(draftAfter(composerAction({ ...composing, value: "go", busy: true }), "go")).toBe("")
    expect(draftAfter({ kind: "stop" }, "half a sentence")).toBe("half a sentence")
  })

  test("a merely empty draft explains nothing: a disabled Send is the whole story", () => {
    expect(composerRefusalNote({ kind: "refused", reason: "empty" })).toBeUndefined()
    expect(composerRefusalNote({ kind: "send", text: "hi", delivery: "steer" })).toBeUndefined()
  })
})

describe("how a queued row reads", () => {
  const item = (over: Partial<QueuedPrompt>): QueuedPrompt => ({
    id: "msg_1",
    text: "run the tests",
    delivery: "queue",
    ...over,
  })

  test("a waiting row says it is waiting", () => {
    expect(queuedLabel(item({}))).toBe("Waiting to send")
  })

  test("a row in flight says so", () => {
    expect(queuedLabel(item({ status: "sending" }))).toBe("Sending…")
  })

  test("a steered row says it is steering rather than waiting", () => {
    expect(queuedLabel(item({ delivery: "steer" }))).toBe("Steering")
  })

  test("a failed row names the reason instead of disappearing", () => {
    expect(queuedLabel(item({ status: "failed", reason: "the session was interrupted" }))).toBe(
      "Not sent · the session was interrupted",
    )
    expect(queuedLabel(item({ status: "failed" }))).toBe("Not sent · the machine did not accept it")
  })

  test("a paused queue says why it is paused", () => {
    expect(queuePausedNote).toBe("Queue paused because you interrupted")
  })
})

describe("leading mode tokens", () => {
  test("the token is read from the head of the draft, never from the middle", () => {
    expect(leadToken("/plan ship it")).toBe("/plan")
    expect(leadToken("/PLAN ship it")).toBe("/plan")
    expect(leadToken("please /plan this")).toBeUndefined()
    expect(leadToken("plan the work")).toBeUndefined()
  })

  test("only a mode the machine advertises is a mode", () => {
    expect(modeOf("/plan ship it", ["plan"])).toBe("plan")
    expect(modeOf("/draft something", ["plan"])).toBeUndefined()
    expect(modeOf("/compact", ["plan", "draft"])).toBeUndefined()
  })

  test("setting a mode writes the token and replaces the one already there", () => {
    expect(setMode("fix it", "plan", ["plan"])).toBe("/plan fix it")
    expect(setMode("/plan fix it", "draft", ["plan", "draft"])).toBe("/draft fix it")
    expect(setMode("", "plan", ["plan"])).toBe("/plan ")
    // A command that is not a mode is left where the user put it.
    expect(setMode("/compact now", "plan", ["plan"])).toBe("/plan /compact now")
  })

  test("removing the mode leaves the draft the user wrote", () => {
    expect(setMode("/plan fix it", undefined, ["plan"])).toBe("fix it")
    expect(setMode("/plan", undefined, ["plan"])).toBe("")
    expect(setMode("fix it", undefined, ["plan"])).toBe("fix it")
  })

  test("a mode the machine has not advertised is never written", () => {
    expect(setMode("fix it", "draft", ["plan"])).toBe("fix it")
  })

  test("the labels are the reference's own words", () => {
    expect(modeLabel("plan")).toBe("Plan")
    expect(modeLabel("draft")).toBe("Draft")
  })
})

describe("the composer offers only what the machine advertises", () => {
  test("a machine that has said nothing gets a field and a send control", () => {
    expect(noCapabilities).toEqual({ modes: [], attachments: false, access: false })
    expect(resolveCapabilities(undefined)).toEqual(noCapabilities)
    expect(resolveCapabilities({ modes: ["plan"] })).toEqual({ modes: ["plan"], attachments: false, access: false })
  })

  test("the bare placeholder promises no command and no reference the machine would refuse", () => {
    const placeholder = composerPlaceholder(resolveCapabilities(undefined))
    expect(placeholder).not.toContain("@")
    expect(placeholder).not.toContain("/")
  })

  test("with modes advertised the placeholder names them", () => {
    expect(composerPlaceholder(resolveCapabilities({ modes: ["plan", "draft"] }))).toContain("/plan or /draft")
  })

  test("a bypass is never a choice a remote client can make", () => {
    const options = [
      { id: "manual", label: "Manual" },
      { id: bypassAccessID, label: "Bypass" },
      { id: "auto", label: "Auto" },
    ]
    expect(bypassAccessID).toBe("bypass")
    expect(offerableAccess(options).map((option) => option.id)).toEqual(["manual", "auto"])
  })
})
