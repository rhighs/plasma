import { expect, it, vi } from "vitest"
import {
  buildReviewSnapshot,
  isFindingStale,
  lineKey,
  parseFindings,
  startReview,
  type ReviewRunState,
  type ReviewerSpec,
  type RunReviewer,
} from "./diffReview"
import { buildUnifiedFile } from "./unifiedDiff"

const diff = buildUnifiedFile("a\nb\nc\n", "a\nB\nc\nd\n")
const src = [{ path: "x.ts", blocks: diff.blocks }]
const specs: ReviewerSpec[] = [
  { id: "claude", label: "Claude Code", harness: "claude" },
  { id: "codex", label: "Codex", harness: "codex" },
]
const item = (o: object) => ({ path: "x.ts", side: "new", startLine: 2, endLine: 2, ...o })
const reply = (...items: object[]) => "```json\n" + JSON.stringify(items) + "\n```"

it("pins a snapshot of the diff lines and detects drift", () => {
  const snap = buildReviewSnapshot(src)
  expect(snap.text).toContain("-2: b")
  expect(snap.text).toContain("+2: B")
  expect(snap.hash).toBe(buildReviewSnapshot(src).hash)
  const finding = { path: "x.ts", side: "new" as const, startLine: 2, endLine: 2 }
  expect(isFindingStale(snap, finding, (k) => snap.lines.get(k))).toBe(false)
  const moved = buildReviewSnapshot([{ path: "x.ts", blocks: buildUnifiedFile("a\nb\nc\n", "a\nZ\nc\nd\n").blocks }])
  expect(isFindingStale(snap, finding, (k) => moved.lines.get(k))).toBe(true)
  expect(snap.lines.get(lineKey("x.ts", "old", 2))).toBe("b")
})

it("parses fenced and bare findings and rejects prose", () => {
  expect(parseFindings(reply(item({ severity: "high", title: "t", detail: "d" })))).toHaveLength(1)
  expect(parseFindings(JSON.stringify([item({ title: "t", severity: "bogus" })]))![0]!.severity).toBe("info")
  expect(parseFindings("looks fine to me")).toBeNull()
  expect(parseFindings(reply({ path: "x.ts", title: "no line" }))).toEqual([])
})

it("runs independent reviewers, dedupes overlapping findings and keeps disagreements", async () => {
  const outputs: Record<string, string> = {
    claude: reply(
      item({ severity: "high", title: "Missing null guard on parse", detail: "crashes" }),
      item({ startLine: 4, endLine: 4, severity: "low", title: "Unrelated naming", detail: "x" }),
    ),
    codex: reply(item({ severity: "low", title: "Null guard missing in parse", detail: "minor" })),
  }
  const run: RunReviewer = async (req) => outputs[req.spec.id]!
  const states: ReviewRunState[] = []
  const handle = startReview({
    snapshot: buildReviewSnapshot(src),
    specs,
    run,
    onChange: (s) => states.push(s),
  })
  const final = await handle.done
  expect(final.phase).toBe("done")
  expect(final.merged).toHaveLength(2)
  const top = final.merged[0]!
  expect(top.severity).toBe("high")
  expect(top.disputed).toBe(true)
  expect(top.votes.map((v) => [v.reviewer, v.severity])).toEqual([
    ["claude", "high"],
    ["codex", "low"],
  ])
  expect(final.merged[1]!.votes).toHaveLength(1)
})

it("sends every reviewer the same pinned prompt and reports real progress", async () => {
  const prompts: string[] = []
  const gates: Array<() => void> = []
  const run: RunReviewer = (req) =>
    new Promise((resolve) => {
      prompts.push(req.prompt)
      req.onEvent()
      req.onEvent()
      gates.push(() => resolve(reply()))
    })
  const states: ReviewRunState[] = []
  const handle = startReview({ snapshot: buildReviewSnapshot(src), specs, run, onChange: (s) => states.push(s) })
  expect(prompts[0]).toBe(prompts[1])
  expect(prompts[0]).toContain("read-only")
  expect(states.at(-1)!.reviewers.map((r) => r.events)).toEqual([2, 2])
  gates[0]!()
  await vi.waitFor(() => expect(states.at(-1)!.reviewers[0]!.status).toBe("done"))
  expect(states.at(-1)!.phase).toBe("running")
  gates[1]!()
  expect((await handle.done).phase).toBe("done")
})

it("cancels all running reviewers, aborts the signal and ignores late results", async () => {
  const signals: AbortSignal[] = []
  const late: Array<() => void> = []
  const run: RunReviewer = (req) =>
    new Promise((resolve) => {
      signals.push(req.signal)
      late.push(() => resolve(reply(item({ severity: "high", title: "late" }))))
    })
  const states: ReviewRunState[] = []
  const handle = startReview({ snapshot: buildReviewSnapshot(src), specs, run, onChange: (s) => states.push(s) })
  handle.cancel()
  expect(signals.every((s) => s.aborted)).toBe(true)
  expect(states.at(-1)!.phase).toBe("cancelled")
  expect(states.at(-1)!.reviewers.map((r) => r.status)).toEqual(["cancelled", "cancelled"])
  late.forEach((fn) => fn())
  const final = await handle.done
  expect(final.phase).toBe("cancelled")
  expect(final.merged).toEqual([])
})

it("isolates a failing or unparseable reviewer from the others", async () => {
  const run: RunReviewer = async (req) => {
    if (req.spec.id === "claude") throw new Error("not connected")
    return "I reviewed it and it is fine"
  }
  const final = await startReview({ snapshot: buildReviewSnapshot(src), specs, run, onChange: () => {} }).done
  expect(final.phase).toBe("done")
  expect(final.reviewers.map((r) => [r.status, r.error])).toEqual([
    ["failed", "not connected"],
    ["failed", "Reviewer did not return a findings list"],
  ])
})
