import { expect } from "bun:test"
import { LanguageModel, LLM, LLMEvent } from "@supercode/ai"
import { OpenAIChat } from "@supercode/ai/protocols/openai-chat"
import { TestLLM } from "@supercode/ai/testing"
import { Agent } from "@supercode/core/agent"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { EventTable } from "@supercode/core/event/sql"
import { Project } from "@supercode/core/project"
import { ProjectTable } from "@supercode/core/project/sql"
import { AbsolutePath, RelativePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionMessage } from "@supercode/core/session/message"
import { SessionProjector } from "@supercode/core/session/projector"
import { SessionRunnerModel } from "@supercode/core/session/runner/model"
import { SessionStep } from "@supercode/core/session/runner/step"
import { SessionMessageTable, SessionTable } from "@supercode/core/session/sql"
import { Snapshot } from "@supercode/core/snapshot"
import { ToolOutput } from "@supercode/core/tool-output"
import { Money } from "@supercode/schema/money"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { asc, eq } from "drizzle-orm"
import { Cause, Effect, Exit, Fiber, Layer, Option, Stream } from "effect"
import { TestClock } from "effect/testing"
import { testEffect } from "./lib/effect"

const it = testEffect(
  Layer.merge(
    AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, SessionProjector.node, ToolOutput.node]), [
      Bus.node.replace(Bus.configured({ persist: true })),
    ]),
    TestLLM.testLayer(),
  ),
)

for (const fixture of [
  { finish: "stop", toolChoice: undefined },
  { finish: "content-filter", toolChoice: undefined },
  { finish: "stop", toolChoice: "none" },
] as const) {
  it.effect(`settles ${fixture.finish} with tool choice ${fixture.toolChoice ?? "default"}`, () =>
    Effect.gen(function* () {
      const db = (yield* Database.Service).db
      const llm = yield* TestLLM.Test
      const sessionID = Session.ID.create()
      const assistantMessageID = SessionMessage.ID.create()
      const start = Snapshot.ID.make("before")
      const end = Snapshot.ID.make("after")
      const files = [RelativePath.make("changed.ts")]
      let captures = 0
      let executions = 0
      const steps = yield* SessionStep.make.pipe(
        Effect.provide(
          Layer.mock(Snapshot.Service)({
            capture: () => Effect.sync(() => (captures++ === 0 ? start : end)),
            files: (input) => {
              expect(input).toEqual({ from: start, to: end })
              return Effect.succeed(files)
            },
          }),
        ),
      )
      yield* db
        .insert(ProjectTable)
        .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
        .run()
      yield* db
        .insert(SessionTable)
        .values({ id: sessionID, project_id: Project.ID.global, slug: "step", directory: "/project", version: "test" })
        .run()
      const model = SessionRunnerModel.resolved(
        LanguageModel.make({ id: "test-model", provider: "test", route: OpenAIChat.route }),
        {
          capabilities: { tools: true, input: ["text"], output: ["text"] },
          limit: { context: 100_000, output: 1_000 },
          cost: [
            {
              input: Money.USDPerMillionTokens.make(1),
              output: Money.USDPerMillionTokens.make(2),
              cache: { read: Money.USDPerMillionTokens.make(0.1), write: Money.USDPerMillionTokens.make(0.5) },
            },
          ],
        },
      )
      yield* llm.push(
        TestLLM.complete(
          {
            reason: { normalized: fixture.finish },
            usage: {
              inputTokens: 15,
              outputTokens: 6,
              nonCachedInputTokens: 10,
              cacheReadInputTokens: 3,
              cacheWriteInputTokens: 2,
              reasoningTokens: 2,
            },
          },
          LLMEvent.toolCall({ id: "call-test", name: "test", input: {} }),
        ),
      )
      const result = yield* steps
        .attempt({
          isLocationClosed: () => false,
          sessionID,
          assistantMessageID,
          agent: Agent.defaultID,
          model,
          prepared: {
            retry: () => Effect.void,
            request: LLM.request({ model: model.model, prompt: "Run one tool", toolChoice: fixture.toolChoice }),
            options: {},
            executeTool: () =>
              Effect.sync(() => {
                executions++
                return { content: [{ type: "text", text: "Completed tool" }] }
              }),
          },
          retry: (_cause, _error, retry) =>
            Effect.succeed(retry ? { retry: true, attempt: 2, delay: 0 } : { retry: false }),
          recoverContinuation: true,
          recoverOverflow: Effect.succeed(false),
        })
        .pipe(Effect.exit)
      expect(Exit.isSuccess(result)).toBe(fixture.finish === "stop")
      expect(executions).toBe(fixture.toolChoice === "none" ? 0 : 1)
      if (Exit.isSuccess(result))
        expect(result.value).toEqual(
          SessionStep.Outcome.Completed({ needsContinuation: fixture.toolChoice !== "none" }),
        )
      expect(yield* llm.requests()).toHaveLength(1)
      expect(captures).toBe(2)
      const message = yield* db
        .select()
        .from(SessionMessageTable)
        .where(eq(SessionMessageTable.id, assistantMessageID))
        .get()
      expect(message?.data).toMatchObject({
        finish: fixture.finish,
        tokens: { input: 10, output: 4, reasoning: 2, cache: { read: 3, write: 2 } },
        snapshot: { start, end, files },
        content: [{ type: "tool", state: { status: fixture.toolChoice === "none" ? "error" : "completed" } }],
      })
      expect(message?.data).toHaveProperty("cost", expect.closeTo(0.0000233, 10))
      const events = yield* db
        .select({ type: EventTable.type })
        .from(EventTable)
        .where(eq(EventTable.aggregate_id, sessionID))
        .orderBy(asc(EventTable.seq))
        .all()
      const types = events.map((event) => event.type)
      const terminal = fixture.finish === "stop" ? "session.step.ended.1" : "session.step.failed.1"
      expect(types.filter((type) => type === "session.step.streamed.1")).toHaveLength(1)
      expect(types.filter((type) => type === terminal)).toHaveLength(1)
      expect(types.indexOf("session.step.streamed.1")).toBeLessThan(types.indexOf(terminal))
      expect(
        types.indexOf(fixture.toolChoice === "none" ? "session.tool.failed.2" : "session.tool.success.2"),
      ).toBeLessThan(types.indexOf(terminal))
    }),
  )
}

const attemptStream = Effect.fn(function* (
  response: TestLLM.Response,
  options: { readonly chunkTimeout?: number; readonly timeout?: number | false } = {},
) {
  const db = (yield* Database.Service).db
  const llm = yield* TestLLM.Test
  const sessionID = Session.ID.create()
  const steps = yield* SessionStep.make.pipe(
    Effect.provide(
      Layer.mock(Snapshot.Service)({
        capture: () => Effect.succeed(Snapshot.ID.make("snap")),
        files: () => Effect.succeed([]),
      }),
    ),
  )
  yield* db
    .insert(ProjectTable)
    .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
    .run()
  yield* db
    .insert(SessionTable)
    .values({ id: sessionID, project_id: Project.ID.global, slug: "stall", directory: "/project", version: "test" })
    .run()
  const model = {
    ...SessionRunnerModel.resolved(
      LanguageModel.make({ id: "test-model", provider: "test", route: OpenAIChat.route }),
      {
        capabilities: { tools: true, input: ["text"], output: ["text"] },
        limit: { context: 100_000, output: 1_000 },
        cost: [],
      },
    ),
    ...options,
  }
  yield* llm.push(response)
  const fiber = yield* steps
    .attempt({
      isLocationClosed: () => false,
      sessionID,
      assistantMessageID: SessionMessage.ID.create(),
      agent: Agent.defaultID,
      model,
      prepared: {
        retry: () => Effect.void,
        request: LLM.request({ model: model.model, prompt: "hello" }),
        options: {},
        executeTool: () => Effect.succeed({ content: [] }),
      },
      retry: () => Effect.succeed({ retry: false }),
      recoverContinuation: false,
      recoverOverflow: Effect.succeed(false),
    })
    .pipe(Effect.exit, Effect.forkChild)
  // Stream timers start once the request is made; advancing the clock earlier would not reach them.
  yield* llm.wait(1)
  return fiber
})

// The step settles asynchronously after its stream fails; a live bound keeps a regression from hanging the suite.
const settled = (fiber: Fiber.Fiber<Exit.Exit<unknown, unknown>>) =>
  TestClock.withLive(Fiber.await(fiber).pipe(Effect.timeoutOption("2 seconds"))).pipe(
    Effect.map((exit) => {
      if (Option.isNone(exit)) return "still running"
      if (Exit.isFailure(exit.value)) return Cause.pretty(exit.value.cause)
      return Exit.isFailure(exit.value.value) ? Cause.pretty(exit.value.value.cause) : "completed"
    }),
  )

it.effect("fails a stalled model stream with a retryable transport error instead of hanging", () =>
  Effect.gen(function* () {
    const fiber = yield* attemptStream(TestLLM.hangAfter())
    yield* TestClock.adjust("11 minutes")
    expect(yield* settled(fiber)).toContain("produced no data for 600s")
  }),
)

it.effect("uses the provider chunkTimeout as the stream idle bound", () =>
  Effect.gen(function* () {
    const fiber = yield* attemptStream(TestLLM.hangAfter(), { chunkTimeout: 5_000 })
    yield* TestClock.adjust("4 seconds")
    expect(fiber.pollUnsafe()).toBeUndefined()
    yield* TestClock.adjust("2 seconds")
    expect(yield* settled(fiber)).toContain("produced no data for 5s")
  }),
)

it.effect("bounds a whole attempt by the provider timeout even while data keeps arriving", () =>
  Effect.gen(function* () {
    const trickle = Stream.concat(
      Stream.fromIterable([LLMEvent.stepStart({ index: 0 }), LLMEvent.textStart({ id: "text" })]),
      Stream.fromEffectRepeat(Effect.sleep("1 second").pipe(Effect.as(LLMEvent.textDelta({ id: "text", text: "." })))),
    )
    const fiber = yield* attemptStream(trickle, { chunkTimeout: 2_000, timeout: 5_000 })
    yield* TestClock.adjust("4 seconds")
    expect(fiber.pollUnsafe()).toBeUndefined()
    yield* TestClock.adjust("2 seconds")
    expect(yield* settled(fiber)).toContain("exceeded the provider timeout of 5s")
  }),
)

it.effect("records a failed checkpoint without failing the step", () =>
  Effect.gen(function* () {
    const db = (yield* Database.Service).db
    const llm = yield* TestLLM.Test
    const sessionID = Session.ID.create()
    const assistantMessageID = SessionMessage.ID.create()
    let captures = 0
    const steps = yield* SessionStep.make.pipe(
      Effect.provide(
        Layer.mock(Snapshot.Service)({
          // The start checkpoint succeeds; the end checkpoint hits a locked snapshot index.
          capture: () =>
            captures++ === 0
              ? Effect.succeed(Snapshot.ID.make("before"))
              : Effect.fail(new Snapshot.Error({ operation: "capture", message: "index.lock exists" })),
        }),
      ),
    )
    yield* db
      .insert(ProjectTable)
      .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
      .run()
    yield* db
      .insert(SessionTable)
      .values({ id: sessionID, project_id: Project.ID.global, slug: "lock", directory: "/project", version: "test" })
      .run()
    const model = SessionRunnerModel.resolved(
      LanguageModel.make({ id: "test-model", provider: "test", route: OpenAIChat.route }),
      {
        capabilities: { tools: true, input: ["text"], output: ["text"] },
        limit: { context: 100_000, output: 1_000 },
        cost: [],
      },
    )
    yield* llm.push(TestLLM.text("Done", "text-done"))
    const result = yield* steps.attempt({
      isLocationClosed: () => false,
      sessionID,
      assistantMessageID,
      agent: Agent.defaultID,
      model,
      prepared: {
        retry: () => Effect.void,
        request: LLM.request({ model: model.model, prompt: "hello" }),
        options: {},
        executeTool: () => Effect.succeed({ content: [] }),
      },
      retry: () => Effect.succeed({ retry: false }),
      recoverContinuation: false,
      recoverOverflow: Effect.succeed(false),
    })

    expect(result).toEqual(SessionStep.Outcome.Completed({ needsContinuation: false }))
    const message = yield* db
      .select()
      .from(SessionMessageTable)
      .where(eq(SessionMessageTable.id, assistantMessageID))
      .get()
    expect(message?.data).toMatchObject({ finish: "stop", snapshot: { start: "before", failed: true } })
    expect(message?.data).not.toHaveProperty("snapshot.files")
  }),
)
