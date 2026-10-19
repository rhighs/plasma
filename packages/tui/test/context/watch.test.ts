import { expect, test } from "bun:test"
import { liveWatchers, lostWatchers, markLostWatchers, upsertWatch, watchesFor } from "../../src/context/watch"

const watch = (id: string, state: "running" | "paused" | "stopped", command = "tail -f app.log") =>
  ({
    id,
    sessionID: "ses_watch",
    command,
    cwd: "/tmp/project",
    state,
    idleTimeoutMs: 0,
    maxRuntimeMs: 0,
    restarts: 0,
    injections: 1,
    maxInjections: 100,
    workflowRuns: 0,
    matched: 3,
    suppressed: 0,
    started: 1,
  }) as const

test("a watcher joins its session newest first and updates in place", () => {
  upsertWatch(watch("w1", "running"))
  upsertWatch(watch("w2", "running", "vite"))
  expect(watchesFor("ses_watch").map((item) => item.id)).toEqual(["w2", "w1"])

  upsertWatch({ ...watch("w1", "paused"), injections: 4 })
  expect(watchesFor("ses_watch").map((item) => item.id)).toEqual(["w2", "w1"])
  expect(watchesFor("ses_watch").find((item) => item.id === "w1")).toMatchObject({ state: "paused", injections: 4 })
})

test("a stopped watcher keeps its row but drops out of the live line", () => {
  upsertWatch(watch("w3", "running"))
  upsertWatch(watch("w3", "stopped"))
  expect(liveWatchers("ses_watch").map((item) => item.id)).not.toContain("w3")
  expect(watchesFor("ses_watch").map((item) => item.id)).toContain("w3")
  expect(liveWatchers("ses_other")).toEqual([])
})

test("a watcher missing after a restart is lost, one the server still holds is not, and a stopped one is left alone", () => {
  upsertWatch({ ...watch("l1", "running"), sessionID: "ses_lost" })
  upsertWatch({ ...watch("l2", "paused"), sessionID: "ses_lost" })
  upsertWatch({ ...watch("l3", "stopped"), sessionID: "ses_lost" })
  markLostWatchers("ses_lost", ["l2"])
  expect(lostWatchers("ses_lost").map((item) => item.id)).toEqual(["l1"])
  expect(liveWatchers("ses_lost").map((item) => item.id)).toEqual(["l2"])
})
