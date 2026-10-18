import { describe, expect, mock, test } from "bun:test"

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

const { resolve } = await import("../src/theme/resolve.js")
const {
  anchorOf,
  anchoredOffset,
  applyMessage,
  applyWindow,
  bottomThreshold,
  dayStamp,
  durationLabel,
  emptyTranscript,
  foldSummary,
  gapReasonText,
  isAtBottom,
  noteGap,
  rowsOf,
  turnsOf,
  windowOf,
} = await import("../src/components/transcript.js")
const {
  sessionState,
  sessionStateLabel,
  sessionStateColor,
  sessionViewColor,
  sessionViewLabel,
  sessionViewNote,
  sessionViewState,
} = await import("../src/components/sessions.js")

const theme = resolve("dark")

/** A page of messages as the relay hands them over: opaque JSON with ids. */
const message = (id: string, extra: Record<string, unknown> = {}) => ({
  id,
  type: "user",
  text: `text of ${id}`,
  time: { created: 1_000 },
  ...extra,
})

const assistant = (id: string, content: ReadonlyArray<unknown>, extra: Record<string, unknown> = {}) => ({
  id,
  type: "assistant",
  content,
  time: { created: 2_000 },
  ...extra,
})

describe("a replay window", () => {
  test("renders its messages once, however many times it arrives", () => {
    const replay = { messages: [message("msg_1"), message("msg_2")], anchor: "msg_2" }
    const once = applyWindow(emptyTranscript(), replay)
    const twice = applyWindow(applyWindow(once, replay), replay)

    expect(rowsOf(once).map((row) => row.id)).toEqual(["msg_1", "msg_2"])
    // The same window again is the same transcript, not a longer one.
    expect(rowsOf(twice).map((row) => row.id)).toEqual(["msg_1", "msg_2"])
    expect(twice.entries).toHaveLength(2)
  })

  test("a window overlapping what is held adds only what is new, in stream order", () => {
    const state = applyWindow(applyWindow(emptyTranscript(), { messages: [message("msg_1"), message("msg_2")] }), {
      messages: [message("msg_2"), message("msg_3")],
    })
    expect(rowsOf(state).map((row) => row.id)).toEqual(["msg_1", "msg_2", "msg_3"])
  })

  test("a later copy of a message updates it where it stands, so a streamed reply is not duplicated", () => {
    const streaming = applyWindow(emptyTranscript(), {
      messages: [assistant("msg_1", [{ type: "text", text: "Half an ans" }]), message("msg_2")],
    })
    const completed = applyWindow(streaming, {
      messages: [
        assistant("msg_1", [{ type: "text", text: "Half an answer, finished." }], {
          time: { created: 2_000, streamed: 3_000 },
        }),
      ],
    })

    expect(rowsOf(completed).map((row) => row.id)).toEqual(["msg_1#0", "msg_2"])
    const [reply] = rowsOf(completed)
    expect(reply?.kind === "reply" ? reply.text : undefined).toBe("Half an answer, finished.")
    expect(reply?.kind === "reply" ? reply.streaming : undefined).toBe(false)
  })

  test("is recognised by shape, and anything else is not one", () => {
    expect(windowOf({ type: "replay.window", messages: [message("msg_1")], anchor: "msg_1" })?.messages).toHaveLength(1)
    expect(windowOf({ messages: [] })).toEqual({ messages: [] })
    expect(windowOf({ type: "session.message" })).toBeUndefined()
    expect(windowOf("not an event")).toBeUndefined()
  })

  test("the anchor is the newest message held", () => {
    const state = applyWindow(emptyTranscript(), { messages: [message("msg_1"), message("msg_2")] })
    expect(anchorOf(state)).toBe("msg_2")
    expect(anchorOf(emptyTranscript())).toBeUndefined()
  })
})

describe("a live frame", () => {
  test("is applied at most once, and never behind one already applied", () => {
    const first = applyMessage(emptyTranscript(), message("msg_1"), 1)
    expect(applyMessage(first, message("msg_1"), 1).entries).toHaveLength(1)
    // An older frame arriving after a newer one is a replay, not a merge.
    expect(applyMessage(applyMessage(first, message("msg_2"), 2), message("msg_1"), 1).entries).toHaveLength(2)
  })

  test("a message with no id, or no sequence, is still taken by identity", () => {
    const state = applyMessage(emptyTranscript(), message("msg_1"))
    expect(applyMessage(state, message("msg_1")).entries).toHaveLength(1)
    expect(applyMessage(state, { type: "user" }).entries).toHaveLength(1)
  })

  test("a live event that names its message instead of being one is read the same way", () => {
    const state = applyMessage(emptyTranscript(), { type: "session.message", message: message("msg_1") }, 1)
    expect(state.entries).toHaveLength(1)
    expect(rowsOf(state).map((row) => row.id)).toEqual(["msg_1"])
    // And the wrapper's own id is not mistaken for a message.
    expect(applyMessage(emptyTranscript(), { type: "replay.window", messages: [] }).entries).toEqual([])
  })
})

describe("a hole in the stream", () => {
  test("is a marker between the messages either side of it, not a space", () => {
    const state = noteGap(applyWindow(emptyTranscript(), { messages: [message("msg_1")] }), "machine_restarted")
    const rows = rowsOf(applyWindow(state, { messages: [message("msg_2")] }))

    expect(rows.map((row) => row.kind)).toEqual(["prompt", "gap", "prompt"])
    const gap = rows[1]
    expect(gap?.kind === "gap" ? gap.reason : undefined).toBe("machine_restarted")
  })

  test("reads differently per reason, so a restart is not an overflow", () => {
    const reasons = ["anchor_unavailable", "queue_overflow", "machine_restarted", "missing"] as const
    const texts = reasons.map((reason) => gapReasonText(reason))
    expect(new Set(texts).size).toBe(reasons.length)
    for (const text of texts) expect(text).toMatch(/never delivered/)
  })

  test("a notice for the hole already marked is the same hole", () => {
    const once = noteGap(emptyTranscript(), "queue_overflow")
    const twice = noteGap(once, "queue_overflow")
    expect(twice.entries).toHaveLength(1)
  })

  test("the marker survives messages appended after it, and does not move", () => {
    const state = noteGap(applyWindow(emptyTranscript(), { messages: [message("msg_1")] }), "anchor_unavailable")
    const rows = rowsOf(applyMessage(state, message("msg_0"), 9))
    expect(rows.map((row) => row.id)).toEqual(["msg_1", "gap_1", "msg_0"])
  })
})

describe("every state stays itself", () => {
  const states = [
    "unpaired",
    "offline",
    "connecting",
    "reconnecting",
    "awaiting-approval",
    "running",
    "failed",
    "interrupted",
    "done",
    "empty",
    "idle",
  ] as const

  test("the labels are all different sentences", () => {
    const labels = states.map((state) => sessionViewLabel(state))
    expect(new Set(labels).size).toBe(states.length)
  })

  test("offline, empty, reconnecting, failed, interrupted and running are reachable and distinct", () => {
    const base = { machine: "online", connection: "connected", status: "idle", messages: 1 } as const
    expect(sessionViewState({ ...base, machine: "offline" })).toBe("offline")
    expect(sessionViewState({ ...base, machine: "revoked" })).toBe("unpaired")
    expect(sessionViewState({ ...base, connection: "connecting" })).toBe("connecting")
    expect(sessionViewState({ ...base, connection: "reconnecting" })).toBe("reconnecting")
    expect(sessionViewState({ ...base, status: "running" })).toBe("running")
    expect(sessionViewState({ ...base, outcome: "failed" })).toBe("failed")
    expect(sessionViewState({ ...base, outcome: "interrupted" })).toBe("interrupted")
    expect(sessionViewState({ ...base, outcome: "succeeded" })).toBe("done")
    expect(sessionViewState({ ...base, messages: 0 })).toBe("empty")
    expect(sessionViewState(base)).toBe("idle")
    expect(sessionViewState({ ...base, awaitingApproval: true })).toBe("awaiting-approval")
  })

  test("a machine being away outranks a run that was running when we last heard", () => {
    // The session says running, but the machine is gone: the page must not keep
    // showing live work it cannot see.
    expect(sessionViewState({ machine: "offline", connection: "connected", status: "running", messages: 4 })).toBe(
      "offline",
    )
    expect(sessionViewState({ machine: "online", connection: "reconnecting", status: "running", messages: 4 })).toBe(
      "reconnecting",
    )
  })

  test("empty means a reachable session we hold no messages for, and unknown is not empty", () => {
    const reachable = { machine: "online", connection: "connected", status: "idle" } as const
    expect(sessionViewState({ ...reachable, messages: 0 })).toBe("empty")
    expect(sessionViewState({ ...reachable, messages: 3 })).toBe("idle")
    // No transcript at all: emptiness is unknown, so the screen does not claim it.
    expect(sessionViewState(reachable)).toBe("idle")
  })

  test("the colours come from the theme's own roles, and a custom theme moves them", () => {
    const colors = states.map((state) => sessionViewColor(theme, state))
    expect(colors.every((color) => color !== undefined && color !== "")).toBe(true)
    // A standing refusal is not the alert red, so "unpaired" cannot be mistaken
    // for a failure that just happened.
    expect(sessionViewColor(theme, "unpaired")).not.toBe(sessionViewColor(theme, "failed"))
    const custom = resolve("dark", { overrides: { status: { working: "#123456" } } })
    expect(sessionViewColor(custom, "running")).toBe("#123456")
    expect(sessionStateColor(theme, "running")).toBe(theme.status.working)
    expect(sessionStateLabel(sessionState({ status: "running", awaitingApproval: true }))).toBe("Needs approval")
  })

  test("each state that needs explaining explains itself, and no two say the same thing", () => {
    const notes = [
      "unpaired",
      "offline",
      "connecting",
      "reconnecting",
      "awaiting-approval",
      "failed",
      "interrupted",
    ] as const
    const titled = notes.map((state) => sessionViewNote(state))
    expect(titled.every((note) => note !== undefined)).toBe(true)
    expect(new Set(titled.map((note) => note?.title)).size).toBe(notes.length)
    expect(new Set(titled.map((note) => note?.body)).size).toBe(notes.length)
    // An offline machine is not a failure, and the copy says so.
    expect(sessionViewNote("offline")?.body).toMatch(/not.*failed|Nothing here says/)
    // A run in progress, an empty session and a settled one explain themselves.
    expect(sessionViewNote("running")).toBeUndefined()
    expect(sessionViewNote("empty")).toBeUndefined()
    expect(sessionViewNote("idle")).toBeUndefined()
  })
})

describe("what a turn reads as", () => {
  const work = [
    assistant("msg_2", [
      { type: "reasoning", text: "thinking about it" },
      {
        type: "tool",
        name: "read",
        state: { status: "completed", input: { path: "src/a.ts" }, content: [{ type: "text", text: "file text" }] },
        time: { created: 1_000, completed: 1_400 },
      },
      {
        type: "tool",
        name: "edit",
        state: {
          status: "completed",
          input: { path: "src/a.ts" },
          metadata: { files: [{ file: "src/a.ts", additions: 3, deletions: 1, status: "modified", patch: "" }] },
        },
      },
      {
        type: "tool",
        name: "shell",
        state: { status: "completed", input: { command: "bun test" } },
      },
    ]),
    assistant("msg_3", [{ type: "text", text: "Fixed it." }], {
      time: { created: 3_000, streamed: 3_100, completed: 3_200 },
    }),
  ]

  test("is the prompt, the work folded behind one line, and the answer", () => {
    const state = applyWindow(emptyTranscript(), { messages: [message("msg_1"), ...work] })
    const turns = turnsOf(rowsOf(state))

    expect(turns).toHaveLength(1)
    expect(turns[0]?.prompt?.text).toBe("text of msg_1")
    expect(turns[0]?.reply?.text).toBe("Fixed it.")
    expect(turns[0]?.live).toBe(false)
    // The fold holds the tools and the reasoning, never the answer.
    expect(turns[0]?.work.map((row) => row.kind)).toEqual(["thinking", "tool", "tool", "tool"])
  })

  test("says what it did, in the reference's words, present tense while live", () => {
    const state = applyWindow(emptyTranscript(), { messages: work })
    const turn = turnsOf(rowsOf(state))[0]

    expect(foldSummary(turn?.work ?? [], false)).toBe("Read a file · Edited a file · Ran a command")
    expect(foldSummary(turn?.work ?? [], true)).toBe("Reading a file · Editing a file · Running a command")
    // A turn that did no countable work has no fold line at all.
    expect(foldSummary([], false)).toBeUndefined()
  })

  test("counts what the named verbs do not cover, so nothing reads as doing nothing", () => {
    const rows = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          assistant("msg_1", [
            { type: "tool", name: "question", state: { status: "completed", input: { question: "Which one?" } } },
          ]),
          assistant("msg_2", [
            { type: "tool", name: "mcp__github__create_issue", state: { status: "completed", input: {} } },
          ]),
        ],
      }),
    )
    expect(foldSummary(rows, false)).toBe("Used 2 tools")
  })

  test("a settled turn carries its wall clock; a live one does not", () => {
    const state = applyWindow(emptyTranscript(), { messages: [message("msg_1"), ...work] })
    const settled = turnsOf(rowsOf(state))[0]
    // The prompt at 1s; the last message's completed at 3.2s.
    expect(settled?.duration).toBe(2_200)

    const live = turnsOf(
      rowsOf(
        applyWindow(emptyTranscript(), {
          messages: [message("msg_1"), assistant("msg_2", [{ type: "text", text: "Writ" }])],
        }),
      ),
    )[0]
    expect(live?.duration).toBeUndefined()
  })

  test("a running tool keeps its turn live, and a streaming answer keeps the caret on", () => {
    const running = applyWindow(emptyTranscript(), {
      messages: [
        message("msg_1"),
        assistant("msg_2", [
          { type: "tool", name: "shell", state: { status: "running", input: { command: "sleep 1" } } },
        ]),
      ],
    })
    const streaming = applyWindow(emptyTranscript(), {
      messages: [message("msg_1"), assistant("msg_2", [{ type: "text", text: "Writ" }])],
    })

    expect(turnsOf(rowsOf(running))[0]?.live).toBe(true)
    const reply = turnsOf(rowsOf(streaming))[0]?.reply
    expect(reply?.streaming).toBe(true)
  })

  test("prose between tool calls is work, so only the last answer is the reply", () => {
    const state = applyWindow(emptyTranscript(), {
      messages: [
        message("msg_1"),
        assistant("msg_2", [
          { type: "text", text: "Let me look." },
          { type: "tool", name: "read", state: { status: "running", input: { path: "a.ts" } } },
        ]),
        assistant("msg_3", [{ type: "text", text: "It is fixed." }]),
      ],
    })
    const turn = turnsOf(rowsOf(state))[0]
    expect(turn?.reply?.text).toBe("It is fixed.")
    expect(turn?.work.map((row) => row.kind)).toEqual(["reply", "tool"])
  })
})

describe("what a message becomes on the page", () => {
  test("the reader's words are a prompt, the agent's are a reply", () => {
    const rows = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          message("msg_1"),
          assistant("msg_2", [{ type: "text", text: "answer" }], { time: { created: 1, streamed: 2 } }),
        ],
      }),
    )
    expect(rows.map((row) => row.kind)).toEqual(["prompt", "reply"])
  })

  test("a tool row carries its verb, target, state, duration and changed files", () => {
    const rows = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          assistant("msg_1", [
            {
              type: "tool",
              name: "edit",
              state: {
                status: "completed",
                input: { path: "src/a.ts" },
                metadata: { files: [{ file: "src/a.ts", additions: 2, deletions: 1, status: "modified" }] },
              },
              time: { created: 1_000, completed: 1_500 },
            },
          ]),
        ],
      }),
    )
    const tool = rows[0]
    expect(tool?.kind).toBe("tool")
    if (tool?.kind !== "tool") return
    expect(tool.verb).toBe("Edited")
    expect(tool.target).toBe("src/a.ts")
    expect(tool.state).toBe("completed")
    expect(tool.duration).toBe(500)
    expect(tool.changes).toEqual([{ file: "src/a.ts", additions: 2, deletions: 1, status: "modified" }])
  })

  test("a failed call says failed and keeps the reason", () => {
    const tool = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          assistant("msg_1", [
            {
              type: "tool",
              name: "shell",
              state: { status: "error", input: { command: "bun test" }, error: { message: "exit 1" } },
            },
          ]),
        ],
      }),
    )[0]
    expect(tool?.kind === "tool" ? tool.state : undefined).toBe("error")
    expect(tool?.kind === "tool" ? tool.detail : undefined).toBe("exit 1")
  })

  test("a shell message is a tool row without going through the assistant", () => {
    const tool = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          {
            id: "msg_1",
            type: "shell",
            command: "bun test",
            status: "exited",
            exit: 1,
            time: { created: 0, completed: 2_000 },
            output: { output: "failing", cursor: 7, size: 7, truncated: false },
          },
        ],
      }),
    )[0]
    expect(tool?.kind === "tool" ? tool.target : undefined).toBe("bun test")
    expect(tool?.kind === "tool" ? tool.state : undefined).toBe("error")
  })

  test("a compaction is a note, not a message row", () => {
    const rows = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          { id: "msg_1", type: "compaction", status: "completed", reason: "auto", summary: "s", time: { created: 0 } },
        ],
      }),
    )
    expect(rows).toHaveLength(1)
    expect(rows[0]?.kind === "note" ? rows[0].text : undefined).toBe("Compacted the context automatically")
  })

  test("bookkeeping the reader does not need produces no row", () => {
    const rows = rowsOf(
      applyWindow(emptyTranscript(), {
        messages: [
          { id: "msg_1", type: "agent-switched", agent: "build", time: { created: 0 } },
          { id: "msg_2", type: "idle", outcome: "succeeded", time: { created: 0 } },
          { id: "msg_3", type: "assistant", content: [] },
          { id: "msg_4", type: "user", text: "", time: { created: 0 } },
        ],
      }),
    )
    expect(rows).toEqual([])
  })
})

describe("the page gives way to the reader, never the other way round", () => {
  test("a reader at the bottom is one who follows new work", () => {
    expect(isAtBottom({ content: 1_000, offset: 700, viewport: 300 })).toBe(true)
    expect(isAtBottom({ content: 1_000, offset: 700 - bottomThreshold - 1, viewport: 300 })).toBe(false)
    // Content shorter than the pane is already all the way down.
    expect(isAtBottom({ content: 100, offset: 0, viewport: 300 })).toBe(true)
  })

  test("content that grows pins a follower to the bottom and leaves a reader alone", () => {
    // Following: the same distance from the bottom as new text arrives.
    expect(anchoredOffset({ content: 1_000, offset: 700, viewport: 300 }, 1_200)).toBe(900)
    // Scrolled up: the offset moves with the growth, so the reader stays on the
    // row they were reading rather than being yanked by a row that grew below them.
    expect(anchoredOffset({ content: 1_000, offset: 200, viewport: 300 }, 1_200)).toBe(400)
    // A row above the reader growing pushes the offset down by exactly the growth.
    expect(anchoredOffset({ content: 1_000, offset: 200, viewport: 300 }, 1_050)).toBe(250)
  })

  test("the offset never leaves the scrollable range", () => {
    // Shrinking content while scrolled up clamps at the top instead of going negative.
    expect(anchoredOffset({ content: 1_000, offset: 200, viewport: 300 }, 400)).toBe(0)
    // A follower whose content grew a great deal lands at the new bottom.
    expect(anchoredOffset({ content: 1_000, offset: 700, viewport: 300 }, 10_000)).toBe(9_700)
  })

  test("day stamps and durations read the way a reader says them", () => {
    const now = new Date(2026, 9, 16, 14, 0, 0).getTime()
    expect(dayStamp(now - 60_000, now)).toBe("Today 13:59")
    expect(dayStamp(now - 86_400_000, now)).toBe("Yesterday 14:00")
    expect(dayStamp(new Date(2026, 9, 12, 9, 4, 0).getTime(), now)).toBe("2026-10-12 09:04")
    expect(durationLabel(400)).toBe("400ms")
    expect(durationLabel(1_500)).toBe("1.5s")
    expect(durationLabel(45_000)).toBe("45s")
    expect(durationLabel(83_000)).toBe("1m 23s")
  })
})
