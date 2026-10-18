import { SecurityLog } from "@supercode/control/security/log"
import { Effect } from "effect"
import { describe, expect, test } from "bun:test"
import {
  databaseUrl,
  openClient,
  pairMachine,
  register,
  startControlPlane,
  unique,
  type MachineFixture,
} from "./support"

/**
 * Log redaction.
 *
 * The control plane is a trusted relay: content passes through it in transit,
 * so a log line is the cheapest place to leak it permanently. These tests run
 * real payloads — a prompt's text, the machine's answer, the directories of a
 * published snapshot — through the real code paths and assert none of it
 * reaches the process's log output.
 *
 * The assertions read the production sink, so they cover lines written from
 * the ambient runtime and from the Bun callbacks that run in their own
 * runtimes; nothing is exempt because of where it was written. The second test
 * proves the guarantee is the logger's field allowlist rather than luck: a
 * payload handed to the logger as a field is redacted.
 */
describe.skipIf(databaseUrl === undefined)("log redaction", () => {
  const promptMarker = `PROMPT-${unique}-PAYLOAD`
  const answerMarker = `ANSWER-${unique}-PAYLOAD`
  const directoryMarker = `/secret/${unique}/workspace`
  const titleMarker = `TITLE-${unique}-PAYLOAD`

  test("relayed payloads never appear in a log line", async () => {
    const lines: string[] = []
    SecurityLog.setSink((line) => void lines.push(line))
    const harness = await startControlPlane()
    try {
      const owner = await register(harness.base, "redact-owner")
      const machine: MachineFixture = await pairMachine(harness.base, {
        access: owner.access,
        name: `redact-${unique}`,
        snapshot: Effect.succeed({
          workspaces: [
            {
              workspace_id: "ws_redact",
              project_id: "prj_redact",
              kind: "project",
              name: "redact",
              directory: directoryMarker,
            },
          ],
          sessions: [
            {
              session_id: "sc_redact",
              workspace_id: "ws_redact",
              title: titleMarker,
              status: "running",
              last_activity_at: Date.now(),
            },
          ],
        }),
      })
      const client = await openClient(harness.base, owner.access)
      try {
        client.send({
          t: "req",
          id: "redact_prompt",
          method: "session.prompt",
          params: {
            machine_id: machine.machineID,
            sessionID: "sc_redact",
            text: promptMarker,
            answer: answerMarker,
          },
        })
        const answer = await client.waitFor((frame) => frame.id === "redact_prompt")
        expect(answer.ok).toBe(true)
        // Give the machine's snapshot and any follow-up logging time to land.
        await client.settle(250)
      } finally {
        client.close()
        await machine.stop()
      }

      // The run must have logged something, or "no payload in the logs" would
      // be true for the wrong reason. The connection line is written from a
      // Bun callback in its own runtime, so its presence also proves the
      // capture spans more than the ambient runtime.
      const written = lines.join("\n")
      expect(lines.length).toBeGreaterThan(0)
      expect(written).toContain("Machine connected")
      expect(written).not.toContain(promptMarker)
      expect(written).not.toContain(answerMarker)
      expect(written).not.toContain(directoryMarker)
      expect(written).not.toContain(titleMarker)
    } finally {
      await harness.stop()
      SecurityLog.setSink()
    }
  })

  test("a payload passed as a structured log field is redacted", async () => {
    const lines: string[] = []
    SecurityLog.setSink((line) => void lines.push(line))
    try {
      await SecurityLog.runIsolated(
        Effect.logInfo("A relay step that leaked what it was holding", {
          params: { text: promptMarker },
          answer: { data: answerMarker },
          snapshot: { workspaces: [{ directory: directoryMarker }] },
        }),
      )

      expect(lines).toHaveLength(1)
      const line = lines[0] ?? ""
      expect(line).not.toContain(promptMarker)
      expect(line).not.toContain(answerMarker)
      expect(line).not.toContain(directoryMarker)
      // The keys survive, so the line still says what was withheld.
      expect(line).toContain("params")
      expect(line).toContain("[redacted]")
    } finally {
      SecurityLog.setSink()
    }
  })
})
