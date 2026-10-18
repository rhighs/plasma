import { describe, expect, test } from "bun:test"
import { DateTime } from "effect"
import type { RemoteFrame } from "@supercode/schema/remote-frame"
import type { RemoteMachine } from "@supercode/schema/remote-machine"
import { relativeTime, sessionTitle } from "../src/data/format.js"
import {
  entriesOf,
  filterEntries,
  groupSessions,
  type SessionEntry,
  type MachineSessions,
} from "../src/data/sessions.js"

const session = (session_id: string, extra: Partial<RemoteFrame.Session> = {}): RemoteFrame.Session => ({
  session_id,
  status: "idle",
  last_activity_at: 1_000,
  ...extra,
})

const entry = (session_id: string, extra: Partial<RemoteFrame.Session> = {}): SessionEntry => ({
  machineID: "mch_1",
  machineName: "workstation",
  machineStatus: "online",
  session: session(session_id, extra),
})

describe("the session list's grouping", () => {
  test("failed work needs attention, running work is named as running, the rest is recent", () => {
    const groups = groupSessions([
      entry("sc_failed", { outcome: "failed", last_activity_at: 10 }),
      entry("sc_running", { status: "running", last_activity_at: 30 }),
      entry("sc_done", { outcome: "succeeded", last_activity_at: 20 }),
      entry("sc_idle", { last_activity_at: 40 }),
    ])
    expect(groups.needsAttention.map((item) => item.session.session_id)).toEqual(["sc_failed"])
    expect(groups.running.map((item) => item.session.session_id)).toEqual(["sc_running"])
    // A failed session that is still running is running work first: the index
    // reports the machine's status, and a live turn outranks an old outcome.
    expect(groups.recent.map((item) => item.session.session_id)).toEqual(["sc_idle", "sc_done"])
  })

  test("each group is ordered by recency, not by arrival", () => {
    const groups = groupSessions([
      entry("sc_old", { outcome: "failed", last_activity_at: 1 }),
      entry("sc_new", { outcome: "failed", last_activity_at: 9 }),
    ])
    expect(groups.needsAttention.map((item) => item.session.session_id)).toEqual(["sc_new", "sc_old"])
  })

  test("entries carry the machine, and filtering keeps machine and session scoped", () => {
    const machine = (id: string, name: string, status: RemoteMachine.Status): RemoteMachine.Info => ({
      id: id as RemoteMachine.ID,
      name,
      generation: 0,
      status,
      metadata_only: false,
      // The contract decodes this field to a DateTime.Utc; the fixture must hold
      // the decoded shape, not the epoch millis it arrives as.
      created: DateTime.makeUnsafe(0),
    })
    const machines: ReadonlyArray<MachineSessions> = [
      { machine: machine("mch_1", "workstation", "online"), revision: 3, sessions: [session("sc_1"), session("sc_2")] },
      { machine: machine("mch_2", "laptop", "offline"), revision: 4, sessions: [session("sc_3")] },
    ]
    const all = entriesOf(machines)
    expect(all).toHaveLength(3)
    expect(filterEntries(all, { machineID: "mch_2" }).map((item) => item.session.session_id)).toEqual(["sc_3"])
    expect(filterEntries(all, { sessionID: "sc_2" }).map((item) => item.machineID)).toEqual(["mch_1"])
    expect(filterEntries(all, { machineID: "mch_1", sessionID: "sc_3" })).toEqual([])
  })
})

describe("how freshness and titles are stated", () => {
  test("relative time stays plain and never renders a fresh value as stale", () => {
    const now = 1_000_000_000
    expect(relativeTime(now, now)).toBe("just now")
    expect(relativeTime(now - 5 * 60_000, now)).toBe("5 min ago")
    expect(relativeTime(now - 3 * 3_600_000, now)).toBe("3 h ago")
    expect(relativeTime(now - 8 * 86_400_000, now)).toBe("8 d ago")
    expect(relativeTime(undefined, now)).toBe("never")
    expect(relativeTime(now - 400 * 86_400_000, now)).toMatch(/^\d{4}-\d{2}-\d{2}$/)
  })

  test("a session without a title falls back to its id, so a row is never blank", () => {
    expect(sessionTitle({ session_id: "sc_1" })).toBe("sc_1")
    expect(sessionTitle({ session_id: "sc_1", title: "   " })).toBe("sc_1")
    expect(sessionTitle({ session_id: "sc_1", title: "Fix the parser" })).toBe("Fix the parser")
  })
})
