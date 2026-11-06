import { expect } from "bun:test"
import { Plasma } from "@plasma/client"
import { Effect, Schedule } from "effect"
import { withTestLLM } from "../../core/test/fixture/test-llm"
import { tmpdirScoped } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

// Two independent explore agents, so the run has siblings and never asks for a worktree (reads only).
const SCRIPT = `
export default async (ctx) => {
  return await ctx.parallel([
    () => ctx.task({ id: "alpha", title: "Alpha", prompt: "work alpha", agent: "explore" }),
    () => ctx.task({ id: "beta", title: "Beta", prompt: "work beta", agent: "explore" }),
  ])
}
`

const COMPLETE_SCRIPT = `
export default async (ctx) => {
  const result = await ctx.task({ id: "only", title: "Finish", prompt: "finish please", agent: "explore" })
  return result.text
}
`

const eventually = <A, E, R>(effect: Effect.Effect<A, E, R>, until: (value: A) => boolean) =>
  effect.pipe(Effect.repeat({ until, schedule: Schedule.spaced("25 millis") }), Effect.timeout("10 seconds"))

it.live("restarts one workflow task, keeps its sibling, rejects settled tasks and missing ids", () =>
  Effect.gen(function* () {
    const tmp = yield* tmpdirScoped()
    const { replacements } = yield* withTestLLM({ hang: ["work alpha", "work beta"] })
    const handler = yield* ServerFetch.make(
      {
        app: { version: "test-version" },
        database: { path: ":memory:" },
        fs: { filewatcher: false },
        models: { fetch: false },
      },
      { overrides: replacements },
    )
    const api = Plasma.make({
      baseUrl: "http://plasma.local",
      fetch: Object.assign((input: string | URL | Request, init?: RequestInit) => handler(new Request(input, init)), {
        preconnect: fetch.preconnect,
      }),
    })
    const run = yield* Effect.promise(async () => {
      const session = await api.session.create({ location: { directory: tmp.path } })
      const started = await api.workflow.start({ sessionID: session.id, workflow: "dynamic", script: SCRIPT })
      return { session, started }
    })

    // The step records its taskID after launch, so both agent launches are established and restartable.
    yield* eventually(
      Effect.promise(() => api.workflow.get({ runID: run.started.id })),
      (detail) =>
        detail.steps.filter((step) => step.kind === "task").length === 2 &&
        detail.steps.every((step) => step.kind !== "task" || (step.taskID !== undefined && step.state === "running")),
    )
    const tasks = yield* Effect.promise(() => api.task.list({ sessionID: run.session.id }))
    expect(tasks.map((task) => task.status)).toEqual(["running", "running"])
    const alpha = tasks.find((task) => task.title === "Alpha")
    const beta = tasks.find((task) => task.title === "Beta")
    expect(alpha?.workflow).toBeDefined()
    expect(beta?.workflow).toBeDefined()
    expect(alpha?.attempt).toBe(1)
    // A running child that recorded nothing reports no usage rather than a zero.
    expect(alpha?.usage).toBeUndefined()

    const restarted = yield* Effect.promise(() => api.task.restart({ taskID: alpha!.id }))
    expect(restarted.status).toBe("running")
    expect(restarted.attempt).toBe(2)
    expect(restarted.stalled).toBeUndefined()

    // The sibling keeps its step and keeps running.
    const sibling = yield* Effect.promise(() => api.task.get({ taskID: beta!.id }))
    expect(sibling.status).toBe("running")
    expect(sibling.attempt).toBe(1)
    const detail = yield* Effect.promise(() => api.workflow.get({ runID: run.started.id }))
    expect(detail.steps.find((step) => step.id === alpha!.workflow!.stepID)?.attempt).toBe(2)
    expect(detail.steps.find((step) => step.id === beta!.workflow!.stepID)?.attempt).toBe(1)
    expect(detail.run.projection).toMatchObject({ agents: 2 })

    expect(
      yield* Effect.promise(() =>
        api.task.restart({ taskID: "tsk_missing" }).then(
          () => undefined,
          (error: { name?: string }) => error.name,
        ),
      ),
    ).toBe("TaskNotFoundError")

    yield* Effect.promise(() => api.workflow.cancel({ runID: run.started.id }))
    const settled = yield* eventually(
      Effect.promise(() => api.task.get({ taskID: alpha!.id })),
      (task) => task.status === "cancelled",
    )
    expect(settled.status).toBe("cancelled")
    expect(
      yield* Effect.promise(() =>
        api.task.restart({ taskID: alpha!.id }).then(
          () => undefined,
          (error: { name?: string }) => error.name,
        ),
      ),
    ).toBe("ConflictError")

    // A settled task's spend is joined from its child Session, and the run rollup counts it.
    const completed = yield* Effect.promise(async () => {
      const session = await api.session.create({ location: { directory: tmp.path } })
      const started = await api.workflow.start({ sessionID: session.id, workflow: "dynamic", script: COMPLETE_SCRIPT })
      return { session, started }
    })
    const finished = yield* eventually(
      Effect.promise(() => api.workflow.get({ runID: completed.started.id })),
      (detail) => detail.run.status === "completed",
    )
    const done = (yield* Effect.promise(() => api.task.list({ sessionID: completed.session.id })))[0]
    expect(done?.status).toBe("completed")
    expect(done?.attempt).toBe(1)
    const usage = done?.usage
    if (usage === undefined) throw new Error("expected usage joined from the child session")
    expect(usage.tokens.input).toBeGreaterThan(0)
    expect(usage.cost).toBeGreaterThanOrEqual(0)
    expect(finished.run.projection).toEqual({
      agents: 1,
      tokens:
        usage.tokens.input +
        usage.tokens.output +
        usage.tokens.reasoning +
        usage.tokens.cache.read +
        usage.tokens.cache.write,
      projectedTokens:
        usage.tokens.input +
        usage.tokens.output +
        usage.tokens.reasoning +
        usage.tokens.cache.read +
        usage.tokens.cache.write,
    })
  }),
)
