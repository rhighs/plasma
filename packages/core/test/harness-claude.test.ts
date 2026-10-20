import { describe, expect, test } from "bun:test"
import { ClaudeStream } from "@supercode/core/harness/providers/claude/index"
import { Harness } from "@supercode/schema/harness"

const runID = Harness.RunID.make("hrun_claude")
const launchID = Harness.LaunchID.make("hlaunch_claude")

function parser() {
  return ClaudeStream.create({
    protocolVersion: ClaudeStream.protocolVersion,
    launchID,
    runID,
    ids: {
      interaction: (requestID) => Harness.InteractionID.make(`hint_${requestID}`),
      work: (taskID) => Harness.WorkID.make(`hwork_${taskID}`),
    },
  })
}

function transcripts(result: ClaudeStream.Result) {
  return result.facts.flatMap((fact) => (fact.type === "transcript" ? [fact.transcript] : []))
}

describe("ClaudeStream", () => {
  test("requires the supported stream protocol version", () => {
    expect(ClaudeStream.protocolVersion).toBe(1)
    expect(() =>
      ClaudeStream.create({
        protocolVersion: 2,
        launchID,
        runID,
        ids: {
          interaction: (requestID) => Harness.InteractionID.make(`hint_${requestID}`),
          work: (taskID) => Harness.WorkID.make(`hwork_${taskID}`),
        },
      }),
    ).toThrow("Unsupported Claude stream protocol version")
  })

  test("normalizes split, combined, and CRLF stream frames without duplicating the final snapshot", () => {
    const stream = parser()

    expect(
      stream.push(
        '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel',
      ),
    ).toEqual({ facts: [], controls: [], issues: [] })

    const result = stream.push(
      'lo"}}}\r\n{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"Plan"}}}\r\n{"type":"assistant","message":{"content":[{"type":"text","text":"Hello world"},{"type":"thinking","thinking":"Plan"}]}}\r\n',
    )

    expect(transcripts(result)).toEqual([
      { runID, ordinal: 0, kind: "output", text: "Hello" },
      { runID, ordinal: 1, kind: "reasoning", text: "Plan" },
      { runID, ordinal: 2, kind: "output", text: " world" },
    ])
  })

  test("deduplicates tool transcripts between live stream and assistant snapshots", () => {
    const stream = parser()

    const live = stream.push(
      '{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"toolu_1","name":"Bash"}}}\n',
    )
    const snapshot = stream.push(
      '{"type":"assistant","message":{"content":[{"type":"text","text":"Done."},{"type":"tool_use","id":"toolu_1","name":"Bash"},{"type":"server_tool_use","id":"toolu_2","name":"WebFetch"},{"type":"mcp_tool_use","id":"toolu_3","name":"Search"}]}}\n',
    )

    expect([...transcripts(live), ...transcripts(snapshot)]).toEqual([
      { runID, ordinal: 0, kind: "tool", text: "Claude started Bash." },
      { runID, ordinal: 1, kind: "output", text: "Done." },
      { runID, ordinal: 2, kind: "tool", text: "Claude started WebFetch." },
      { runID, ordinal: 3, kind: "tool", text: "Claude started Search." },
    ])
  })

  test("records only a top-level provider session for durable conversation continuity", () => {
    const stream = parser()

    expect(stream.push('{"type":"system","subtype":"init","session_id":"sess_main"}\n').facts).toEqual([
      { type: "conversation.identified", providerSessionID: "sess_main" },
    ])
    expect(stream.push('{"type":"system","subtype":"hook_started","session_id":"sess_hook"}\n').facts).toEqual([])
    expect(
      stream.push('{"type":"assistant","parent_tool_use_id":"toolu_subagent","session_id":"sess_child"}\n').facts,
    ).toEqual([])
    expect(stream.push('{"type":"result","subtype":"success","session_id":"sess_main"}\n').facts).toEqual([
      { type: "run.terminalized", status: "succeeded" },
    ])
    expect(
      ClaudeStream.sessionIDFromConversation({
        id: ClaudeStream.conversationID("sess_main"),
        provider: "claude",
      }),
    ).toBe("sess_main")
  })

  test("reports a generic issue instead of accepting a different session after resume", () => {
    const stream = ClaudeStream.create({
      protocolVersion: ClaudeStream.protocolVersion,
      launchID,
      runID,
      expectedSessionID: "sess_saved",
      ids: {
        interaction: (requestID) => Harness.InteractionID.make(`hint_${requestID}`),
        work: (taskID) => Harness.WorkID.make(`hwork_${taskID}`),
      },
    })

    const result = stream.push('{"type":"system","subtype":"init","session_id":"sess_other"}\n')

    expect(result.facts).toEqual([])
    expect(result.issues).toEqual([
      { kind: "conversation-mismatch", message: "Claude resumed a different conversation." },
    ])
    expect(JSON.stringify(result)).not.toContain("sess_saved")
    expect(JSON.stringify(result)).not.toContain("sess_other")
  })

  test("keeps framing synchronized after malformed and unknown frames", () => {
    const stream = parser()
    const result = stream.push(
      'not json\n{"type":"future_message","secret":"must not surface"}\n{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"still here"}}}\n',
    )

    expect(result.issues).toEqual([
      {
        kind: "malformed-frame",
        message: "Claude stream frame was not valid JSON.",
      },
    ])
    expect(transcripts(result)).toEqual([{ runID, ordinal: 0, kind: "output", text: "still here" }])
  })

  test("bounds an oversized partial frame and resumes at its next newline", () => {
    const stream = parser()

    expect(stream.push("x".repeat(64 * 1024 + 1)).issues).toEqual([
      {
        kind: "oversized-frame",
        message: "Claude stream frame exceeded the size limit.",
      },
    ])
    expect(
      transcripts(
        stream.push(
          '\n{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"recovered"}}}\n',
        ),
      ),
    ).toEqual([{ runID, ordinal: 0, kind: "output", text: "recovered" }])
  })

  test("correlates control requests to a redacted interaction and cancels only the matching request", () => {
    const stream = parser()
    const requested = stream.push(
      '{"type":"control_request","request_id":"request_1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"toolu_1","input":{"command":"cat .env","token":"must not surface"}}}\n',
    )

    expect(requested.facts).toEqual([
      {
        type: "interaction.requested",
        requestID: "request_1",
        interaction: {
          id: Harness.InteractionID.make("hint_request_1"),
          runID,
          kind: "permission",
          prompt: "Claude requests permission to use Bash.",
        },
      },
    ])
    expect(requested.controls).toEqual([
      {
        type: "interaction",
        launchID,
        requestID: "request_1",
        interactionID: Harness.InteractionID.make("hint_request_1"),
      },
    ])

    expect(stream.push('{"type":"control_cancel_request","request_id":"other"}\n')).toEqual({
      facts: [],
      controls: [],
      issues: [],
    })
    expect(stream.push('{"type":"control_cancel_request","request_id":"request_1"}\n').facts).toEqual([
      {
        type: "interaction.cancelled",
        requestID: "request_1",
        interactionID: Harness.InteractionID.make("hint_request_1"),
      },
    ])
  })

  test("leaves provider background work running after a response and settles the stable work record only on its task terminal", () => {
    const stream = parser()
    const started = stream.push(
      '{"type":"system","subtype":"task_started","task_id":"task_1","tool_use_id":"toolu_agent","description":"Review the implementation","task_type":"local_agent","is_backgrounded":true}\n',
    )

    expect(started.facts).toEqual([
      {
        type: "work.observed",
        providerWorkID: "task_1",
        work: {
          id: Harness.WorkID.make("hwork_task_1"),
          runID,
          title: "Review the implementation",
          status: "running",
        },
      },
    ])
    expect(stream.push('{"type":"result","subtype":"success"}\n').facts).toEqual([
      { type: "run.terminalized", status: "succeeded" },
    ])
    expect(
      stream.push('{"type":"system","subtype":"task_updated","task_id":"task_1","patch":{"status":"completed"}}\n')
        .facts,
    ).toEqual([
      {
        type: "work.settled",
        providerWorkID: "task_1",
        workID: Harness.WorkID.make("hwork_task_1"),
        status: "settled",
      },
    ])
  })
})
