import { describe, expect, mock, test } from "bun:test"
import { DateTime } from "effect"

/**
 * Bun cannot parse react-native's Flow entry (`import typeof`), so the platform
 * module is stubbed before the screen modules are loaded. Nothing under test
 * renders; the stub only lets the graph load, and it is a superset of the
 * primitives the four screens touch.
 */
mock.module("react-native", () => ({
  ActivityIndicator: () => null,
  Pressable: () => null,
  ScrollView: () => null,
  StyleSheet: { hairlineWidth: 1 },
  Switch: () => null,
  Text: () => null,
  TextInput: () => null,
  View: () => null,
  useColorScheme: () => "dark",
  useWindowDimensions: () => ({ width: 390, height: 844 }),
}))

const { resolve } = await import("../src/theme/resolve.js")
const { sessionState, sessionStateColor, sessionStateLabel } = await import("../src/components/sessions.js")
const { cappedMachines, filterSessionsByTab, matchesSessionQuery, sessionPageSize, silentMachines, workspaceNames } =
  await import("../src/screens/sessions.js")
const { newSessionHero, workspaceKindLabel } = await import("../src/screens/new-session.js")
const { diffFileCap, diffRangeLabel, diffState } = await import("../src/screens/diff.js")
const { isCommandQuery, matchRank, searchDestinations, searchSessionEntries } = await import("../src/screens/search.js")

import type { RemoteFrame } from "@supercode/schema/remote-frame"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import type { MachineSessions, SessionEntry } from "../src/data/index.js"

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

const machine = (id: string, name: string, status: RemoteMachine.Status): RemoteMachine.Info => ({
  id: RemoteMachine.ID.make(id),
  name,
  generation: 0,
  status,
  metadata_only: false,
  created: DateTime.makeUnsafe(0),
})

describe("the session card's state vocabulary", () => {
  test("a wait outranks a run, a run outranks an old outcome, and each outcome has its own word", () => {
    // The index reports the machine's status and its last outcome; a live turn
    // outranks a finished one, and an approval outranks both, because a turn
    // that is held on a person is not work in progress.
    expect(sessionState({ status: "running", outcome: "failed" })).toBe("running")
    expect(sessionState({ status: "running", outcome: "failed", awaitingApproval: true })).toBe("awaiting-approval")
    expect(sessionState({ status: "idle", outcome: "failed" })).toBe("failed")
    expect(sessionState({ status: "idle", outcome: "interrupted" })).toBe("interrupted")
    expect(sessionState({ status: "idle", outcome: "succeeded" })).toBe("done")
    expect(sessionState({ status: "idle" })).toBe("idle")
  })

  test("every state has its own word, so the colour is never the only cue", () => {
    const states = ["running", "awaiting-approval", "failed", "interrupted", "done", "idle"] as const
    const labels = states.map((state) => sessionStateLabel(state))
    expect(new Set(labels).size).toBe(states.length)
    expect(new Set(labels).has("")).toBe(false)
  })

  test("the states that call for different answers never share a colour", () => {
    // "Needs approval", "Failed", "Working…" and "Done" are four different
    // decisions for the reader; a list that paints any two of them alike is the
    // failure the port's brief names.
    for (const scheme of ["dark", "light"] as const) {
      const theme = resolve(scheme)
      const colours = (["running", "awaiting-approval", "failed", "done"] as const).map((state) =>
        sessionStateColor(theme, state),
      )
      expect(new Set(colours).size).toBe(colours.length)
    }
  })

  test("a user's custom theme moves the state colours with it", () => {
    const custom = resolve("dark", { overrides: { status: { working: "#123456" } } })
    expect(sessionStateColor(custom, "running")).toBe("#123456")
  })
})

describe("what a list query can find", () => {
  test("a query matches the fields the index carries", () => {
    const item = { ...entry("sc_1", { title: "Fix the parser", workspace_id: "ws_1" }), machineName: "workstation" }
    expect(matchesSessionQuery(item, "parser")).toBe(true)
    expect(matchesSessionQuery(item, "sc_1")).toBe(true)
    expect(matchesSessionQuery(item, "workstation")).toBe(true)
    expect(matchesSessionQuery(item, "ws_1")).toBe(true)
    expect(matchesSessionQuery(item, "typed a phrase from the transcript")).toBe(false)
    // An empty query is not a filter.
    expect(matchesSessionQuery(item, "  ")).toBe(true)
  })

  test("the tabs read the same grouping the sections do", () => {
    const entries = [
      entry("sc_failed", { outcome: "failed", last_activity_at: 10 }),
      entry("sc_running", { status: "running", last_activity_at: 30 }),
      entry("sc_done", { outcome: "succeeded", last_activity_at: 20 }),
    ]
    expect(filterSessionsByTab(entries, "all").map((item) => item.session.session_id)).toEqual([
      "sc_failed",
      "sc_running",
      "sc_done",
    ])
    expect(filterSessionsByTab(entries, "attention").map((item) => item.session.session_id)).toEqual(["sc_failed"])
    expect(filterSessionsByTab(entries, "running").map((item) => item.session.session_id)).toEqual(["sc_running"])
    expect(filterSessionsByTab(entries, "finished").map((item) => item.session.session_id)).toEqual(["sc_done"])
  })

  test("a machine that did not answer is reported, not treated as empty", () => {
    const machines = [machine("mch_1", "workstation", "online"), machine("mch_2", "laptop", "offline")]
    const answeredMachine = machines[0]
    const unansweredMachine = machines[1]
    if (answeredMachine === undefined || unansweredMachine === undefined) throw new Error("test machines are missing")
    const answered: ReadonlyArray<MachineSessions> = [{ machine: answeredMachine, revision: 1, sessions: [] }]
    expect(silentMachines(machines, answered).map((item) => item.id)).toEqual([unansweredMachine.id])
    expect(silentMachines(machines, [])).toHaveLength(2)
  })

  test("a full page is disclosed, because older sessions exist behind it", () => {
    const full = {
      machine: machine("mch_1", "workstation", "online"),
      revision: 1,
      sessions: Array.from({ length: sessionPageSize }, (_, index) => session(`sc_${index}`)),
    }
    const partial = { ...full, machine: machine("mch_2", "laptop", "online"), sessions: [session("sc_x")] }
    expect(cappedMachines([full, partial]).map((list) => list.machine.id)).toEqual([full.machine.id])
    expect(cappedMachines([full, partial], "mch_2")).toEqual([])
  })

  test("workspace ids resolve to names only for what the caller looked up", () => {
    const names = workspaceNames([
      { workspace_id: "ws_1", project_id: "p", kind: "project", name: "supercode", directory: "/s" },
    ])
    expect(names["ws_1"]).toBe("supercode")
    expect(names["ws_2"]).toBeUndefined()
  })
})

describe("starting a session", () => {
  test("the hero names the machine once there is one", () => {
    expect(newSessionHero(undefined)).toBe("What should we work on?")
    expect(newSessionHero("workstation")).toBe("What should we work on in workstation?")
  })

  test("every workspace kind the machine can report has a word", () => {
    expect(workspaceKindLabel("project")).toBe("project")
    expect(workspaceKindLabel("worktree")).toBe("worktree")
    expect(workspaceKindLabel("directory")).toBe("directory")
  })
})

describe("why a diff cannot be read", () => {
  test("the five reasons are distinct statements, in precedence order", () => {
    expect(diffState({ sessionFound: false, machineStatus: "online", metadataOnly: false }).state).toBe(
      "unknown-session",
    )
    expect(diffState({ sessionFound: true, machineStatus: "revoked", metadataOnly: true }).state).toBe("revoked")
    // A policy the account set outranks a machine that is merely away: one is a
    // decision, the other a wait.
    expect(diffState({ sessionFound: true, machineStatus: "offline", metadataOnly: true }).state).toBe("policy")
    expect(diffState({ sessionFound: true, machineStatus: "offline", metadataOnly: false }).state).toBe("offline")
    expect(diffState({ sessionFound: true, machineStatus: "online", metadataOnly: false }).state).toBe("unsupported")
  })

  test("no two reasons read the same, so a reader cannot act on the wrong one", () => {
    const statements = [
      diffState({ sessionFound: false, machineStatus: "online", metadataOnly: false }),
      diffState({ sessionFound: true, machineStatus: "revoked", metadataOnly: true }),
      diffState({ sessionFound: true, machineStatus: "offline", metadataOnly: true }),
      diffState({ sessionFound: true, machineStatus: "offline", metadataOnly: false }),
      diffState({ sessionFound: true, machineStatus: "online", metadataOnly: false }),
    ]
    expect(new Set(statements.map((statement) => statement.title)).size).toBe(statements.length)
    expect(new Set(statements.map((statement) => statement.body)).size).toBe(statements.length)
  })

  test("the range is stated in words, and a running turn says so", () => {
    const now = 1_000_000_000
    expect(diffRangeLabel(session("sc_1", { last_activity_at: now - 5 * 60_000 }), now)).toContain("last turn")
    expect(diffRangeLabel(session("sc_1", { status: "running" }), now)).toContain("still running")
  })

  test("the file cap is a stated number rather than a silent truncation", () => {
    expect(diffFileCap).toBe(1000)
  })
})

describe("the command palette", () => {
  test("a leading '>' switches the list to commands", () => {
    expect(isCommandQuery(">")).toBe(true)
    expect(isCommandQuery("  > inbox")).toBe(true)
    expect(isCommandQuery("inbox")).toBe(false)
  })

  test("ranking prefers a prefix over a word start over a substring", () => {
    const prefix = matchRank("inbox", ["inbox"])
    const wordStart = matchRank("inbox", ["open the inbox"])
    const substring = matchRank("inbox", ["xxxinbox"])
    expect(prefix).toBeGreaterThan(wordStart)
    expect(wordStart).toBeGreaterThan(substring)
    expect(substring).toBeGreaterThan(0)
    expect(matchRank("nothing", ["inbox"])).toBe(0)
  })

  test("destinations filter on their own words, and '>' alone lists them all", () => {
    const destinations = [
      { id: "inbox", label: "Approvals inbox", keywords: "triage", onPress: () => {} },
      { id: "new", label: "New session", onPress: () => {} },
      { id: "settings", label: "Settings", onPress: () => {} },
    ]
    expect(searchDestinations(destinations, ">").map((item) => item.id)).toEqual(["inbox", "new", "settings"])
    expect(searchDestinations(destinations, "> triage").map((item) => item.id)).toEqual(["inbox"])
    expect(searchDestinations(destinations, "session").map((item) => item.id)).toEqual(["new"])
    expect(searchDestinations(destinations, "nothing")).toEqual([])
  })

  test("an empty query shows recent work, and a query ranks then falls back to recency", () => {
    const entries = [
      entry("sc_old", { title: "Parser", last_activity_at: 1 }),
      entry("sc_new", { title: "Parser fix", last_activity_at: 9 }),
      entry("sc_other", { title: "Docs", last_activity_at: 20 }),
    ]
    expect(searchSessionEntries(entries, "").map((item) => item.session.session_id)).toEqual([
      "sc_other",
      "sc_new",
      "sc_old",
    ])
    // Both match; the newer one wins because the rank is equal.
    expect(searchSessionEntries(entries, "parser").map((item) => item.session.session_id)).toEqual(["sc_new", "sc_old"])
    expect(searchSessionEntries(entries, "docs")).toHaveLength(1)
    expect(searchSessionEntries(entries, "nothing")).toEqual([])
  })

  test("a session id is a first-class query, because a link carries one", () => {
    const entries = [entry("sc_abc123", { title: "Unrelated title" })]
    expect(searchSessionEntries(entries, "sc_abc123")).toHaveLength(1)
  })
})
