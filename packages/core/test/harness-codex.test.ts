import { describe, expect, test } from "bun:test"
import { CodexFrameDecoder } from "@supercode/core/harness/providers/codex/framing"
import {
  CodexNormalizer,
  CodexProtocol,
  threadIDFromConversation,
} from "@supercode/core/harness/providers/codex/normalizer"
import { Harness } from "@supercode/schema/harness"
import { NonNegativeInt } from "@supercode/schema/schema"
import { SessionID } from "@supercode/schema/session-id"

const context = {
  sessionID: SessionID.make("ses_codex_fixture"),
  launchID: Harness.LaunchID.make("hlaunch_codex_fixture"),
  runID: Harness.RunID.make("hrun_codex_fixture"),
  protocol: CodexProtocol.v2,
  nextTranscriptOrdinal: NonNegativeInt.make(0),
}

describe("Codex app-server v2 framing", () => {
  test("keeps split, CRLF, malformed, and later valid frames synchronized", () => {
    const decoder = new CodexFrameDecoder()

    expect(decoder.push('{"method":"thread/started"')).toEqual([])
    expect(
      decoder.push(
        ',"params":{"thread":{"id":"thr_main"}}}\r\nnot-json\n{"method":"turn/started","params":{"turn":{"id":"turn_main"}}}\n',
      ),
    ).toEqual([
      {
        kind: "notification",
        method: "thread/started",
        params: { thread: { id: "thr_main" } },
      },
      { kind: "invalid", reason: "invalid-json" },
      {
        kind: "notification",
        method: "turn/started",
        params: { turn: { id: "turn_main" } },
      },
    ])
  })
})

describe("Codex app-server v2 normalization", () => {
  test("normalizes thread and turn RPC results without waiting for duplicate notifications", () => {
    const normalizer = new CodexNormalizer(context)

    expect(normalizer.observeThread("thr_rpc").facts).toEqual([
      {
        event: Harness.Event.Conversation.Identified,
        data: {
          sessionID: context.sessionID,
          conversation: { id: Harness.ConversationID.make("hconv_codex_thr_rpc"), provider: "codex" },
        },
      },
    ])
    expect(normalizer.acknowledgeTurn("turn_rpc").facts).toEqual([
      {
        event: Harness.Event.Run.DispatchAcknowledged,
        data: { sessionID: context.sessionID, launchID: context.launchID, runID: context.runID },
      },
    ])
    expect(
      normalizer.normalize({
        kind: "notification",
        method: "turn/started",
        params: { threadId: "thr_rpc", turn: { id: "turn_rpc" } },
      }).facts,
    ).toEqual([])
  })

  test("keeps a known resumed thread private and rejects a different thread as a normalizer fact", () => {
    const normalizer = new CodexNormalizer({
      ...context,
      threadID: "thr_saved",
      conversationKnown: true,
    })

    expect(normalizer.observeThread("thr_saved").facts).toEqual([])
    expect(normalizer.observeThread("thr_other").facts).toEqual([])
    expect(
      threadIDFromConversation({
        id: Harness.ConversationID.make("hconv_codex_thr_saved"),
        provider: "codex",
      }),
    ).toBe("thr_saved")
    expect(
      threadIDFromConversation({
        id: Harness.ConversationID.make("hconv_claude_sess_1"),
        provider: "claude",
      }),
    ).toBeUndefined()
  })

  test("treats threadless lifecycle events as the bound primary thread", () => {
    const normalizer = new CodexNormalizer({ ...context, threadID: "thr_main" })

    const facts = [
      normalizer.normalize({
        kind: "notification",
        method: "turn/started",
        params: { turn: { id: "turn_main" } },
      }),
      normalizer.normalize({
        kind: "notification",
        method: "item/agentMessage/delta",
        params: { delta: "still primary" },
      }),
      normalizer.normalize({
        kind: "notification",
        method: "turn/completed",
        params: { turn: { id: "turn_main", status: "completed" } },
      }),
    ].flatMap((result) => result.facts)

    expect(facts).toEqual([
      {
        event: Harness.Event.Run.DispatchAcknowledged,
        data: { sessionID: context.sessionID, launchID: context.launchID, runID: context.runID },
      },
      {
        event: Harness.Event.Transcript.Appended,
        data: {
          sessionID: context.sessionID,
          transcript: { runID: context.runID, ordinal: 0, kind: "output", text: "still primary" },
        },
      },
      {
        event: Harness.Event.Run.Terminalized,
        data: { sessionID: context.sessionID, runID: context.runID, status: "succeeded" },
      },
    ])
  })

  test("normalizes a supported thread, run, output, redacted interaction, work, and terminal fixture", async () => {
    const decoder = new CodexFrameDecoder()
    const normalizer = new CodexNormalizer(context)
    const frames = [
      ...decoder.push(await Bun.file(new URL("./fixture/codex/app-server-v2.jsonl", import.meta.url)).text()),
      ...decoder.finish(),
    ]
    const results = frames.flatMap((frame) => (frame.kind === "invalid" ? [] : [normalizer.normalize(frame)]))
    const facts = results.flatMap((result) => result.facts)

    expect(facts.map((fact) => fact.event.type)).toEqual([
      Harness.Event.Conversation.Identified.type,
      Harness.Event.Run.DispatchAcknowledged.type,
      Harness.Event.Transcript.Appended.type,
      Harness.Event.Transcript.Appended.type,
      Harness.Event.Interaction.Requested.type,
      Harness.Event.Work.Observed.type,
      Harness.Event.Work.Settled.type,
      Harness.Event.Run.Terminalized.type,
    ])
    expect(facts.map((fact) => fact.data)).toEqual([
      {
        sessionID: context.sessionID,
        conversation: { id: Harness.ConversationID.make("hconv_codex_thr_main"), provider: "codex" },
      },
      { sessionID: context.sessionID, launchID: context.launchID, runID: context.runID },
      {
        sessionID: context.sessionID,
        transcript: { runID: context.runID, ordinal: 0, kind: "output", text: "Hello " },
      },
      {
        sessionID: context.sessionID,
        transcript: { runID: context.runID, ordinal: 1, kind: "output", text: "world" },
      },
      {
        sessionID: context.sessionID,
        interaction: {
          id: Harness.InteractionID.make("hint_codex_hrun_codex_fixture_approval_1"),
          runID: context.runID,
          kind: "permission",
          prompt: "Codex requests command approval.",
        },
      },
      {
        sessionID: context.sessionID,
        work: {
          id: Harness.WorkID.make("hwork_codex_hrun_codex_fixture_agent_1"),
          runID: context.runID,
          title: "Codex subagent",
          status: "running",
        },
      },
      {
        sessionID: context.sessionID,
        workID: Harness.WorkID.make("hwork_codex_hrun_codex_fixture_agent_1"),
        status: "settled",
      },
      { sessionID: context.sessionID, runID: context.runID, status: "succeeded" },
    ])
    expect(JSON.stringify(facts)).not.toContain("SUPER_SECRET")
    expect(JSON.stringify(facts)).not.toContain("Secret plan")
    expect(normalizer.snapshot()).toEqual({
      threadID: "thr_main",
      turnID: "turn_main",
      nextTranscriptOrdinal: NonNegativeInt.make(2),
    })
  })

  test("ignores a request from a different thread and refuses an unsupported protocol", () => {
    const normalizer = new CodexNormalizer({ ...context, threadID: "thr_main" })
    const foreign = normalizer.normalize({
      kind: "request",
      id: "foreign",
      method: "item/tool/requestUserInput",
      params: { threadId: "thr_other", questions: [{ question: "Should not appear" }] },
    })
    const incompatible = new CodexNormalizer({ ...context, protocol: "codex-app-server-v1" }).normalize({
      kind: "notification",
      method: "turn/completed",
      params: { threadId: "thr_main", turn: { id: "turn_main", status: "completed" } },
    })

    expect(foreign.facts).toEqual([])
    expect(incompatible).toEqual({ facts: [], diagnostic: "unsupported-protocol" })
  })
})
