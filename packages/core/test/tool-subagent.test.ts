import { describe, expect, test } from "bun:test"
import { Deferred, Effect, Exit, Fiber, Layer, Schedule, Schema, Scope, Stream } from "effect"
import { AIError, AuthenticationError, LanguageModel } from "@plasma/ai"
import { OpenAIChat } from "@plasma/ai/protocols"
import { TestLLM } from "@plasma/ai/testing"
import path from "path"
import { Money } from "@plasma/schema/money"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { LayerNodePlatform } from "@plasma/core/effect/app-node-platform"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Global } from "@plasma/util/global"
import { makeGlobalNode, makeLocationNode } from "@plasma/util/effect/app-node"
import { Database } from "@plasma/core/database/database"
import { SessionTable } from "@plasma/core/session/sql"
import { eq } from "drizzle-orm"
import { Bus } from "@plasma/core/bus"
import { Config } from "@plasma/core/config"
import { Location } from "@plasma/core/location"
import { Model } from "@plasma/core/model"
import { Provider } from "@plasma/core/provider"
import { AbsolutePath } from "@plasma/core/schema"
import { Agent } from "@plasma/core/agent"
import { Job } from "@plasma/core/job"
import { KV } from "@plasma/core/kv"
import { LocationServiceMap } from "@plasma/core/location-service-map"
import { Session } from "@plasma/core/session"
import { SessionEvent } from "@plasma/core/session/event"
import { SessionExecution } from "@plasma/core/session/execution"
import { SessionRestart } from "@plasma/core/session/execution/restart"
import { SessionInbox } from "@plasma/core/session/inbox"
import { SessionMessage } from "@plasma/core/session/message"
import { SessionRunnerModel } from "@plasma/core/session/runner/model"
import { SessionStore } from "@plasma/core/session/store"
import { Plugin } from "@plasma/core/plugin"
import { PluginHooks } from "@plasma/core/plugin/hooks"
import { PluginSupervisor } from "@plasma/core/plugin/supervisor"
import { Permission } from "@plasma/core/permission"
import { SubagentJob } from "@plasma/core/session/subagent-job"
import { SubagentCompletion } from "@plasma/core/session/subagent-completion"
import { SubagentTool } from "@plasma/core/tool/plugin/subagent"
import { Tool } from "@plasma/core/tool"
import { tmpdir } from "./fixture/tmpdir"
import { tempGlobalLayer } from "./fixture/global"
import { TaskRunner } from "@plasma/core/task/runner"
import { Task } from "@plasma/core/task"
import { offlineModels } from "./fixture/models"
import { testEffect } from "./lib/effect"
import { askFor } from "./lib/permission"
import { executeTool, registerToolPlugin, toolIdentity } from "./lib/tool"

const childText = "child final response"
const completedOutput = (sessionID: Session.ID) =>
  expect.stringMatching(
    new RegExp(`^<subagent sessionID="${sessionID}" taskID="tsk_\\w+" state="completed">\n${childText}\n</subagent>$`),
  )
const childModel = Model.Ref.make({ id: Model.ID.make("child"), providerID: Provider.ID.make("test") })
const parentModel = Model.Ref.make({ id: Model.ID.make("parent"), providerID: Provider.ID.make("test") })
const overrideModel = Model.Ref.make({
  id: Model.ID.make("override"),
  providerID: Provider.ID.make("test"),
  variant: Model.VariantID.make("fast"),
})
const tokens = { input: 0, output: 0, reasoning: 0, cache: { read: 0, write: 0 } }

const outputSessionID = (value: unknown) =>
  Schema.decodeUnknownSync(Schema.Struct({ sessionID: Session.ID }))(value).sessionID

const publishTurn = Effect.fn("SubagentTest.publishTurn")(function* (
  bus: Bus.Interface,
  sessionID: Session.ID,
  text: string,
) {
  const assistantMessageID = SessionMessage.ID.create()
  yield* bus.publish(SessionEvent.Step.Started, {
    sessionID,
    assistantMessageID,
    agent: Agent.ID.make("reviewer"),
    model: childModel,
    started: 0,
  })
  yield* bus.publish(SessionEvent.Text.Started, {
    sessionID,
    assistantMessageID,
    ordinal: 0,
  })
  yield* bus.publish(SessionEvent.Text.Ended, {
    sessionID,
    assistantMessageID,
    ordinal: 0,
    text,
  })
  yield* bus.publish(SessionEvent.Step.Ended, {
    sessionID,
    assistantMessageID,
    finish: "stop",
    cost: Money.USD.zero,
    tokens,
  })
})

const executionNode = makeGlobalNode({
  service: SessionExecution.Service,
  layer: Layer.effect(
    SessionExecution.Service,
    Effect.gen(function* () {
      const bus = yield* Bus.Service
      const store = yield* SessionStore.Service
      const completed = new Set<Session.ID>()
      const complete = Effect.fn("SubagentTest.complete")(function* (sessionID: Session.ID) {
        if (completed.has(sessionID)) return
        if ((yield* store.get(sessionID))?.title?.includes("fail")) {
          yield* new SessionRunnerModel.ModelNotSelectedError({ sessionID })
          return
        }
        completed.add(sessionID)
        yield* publishTurn(bus, sessionID, childText)
      })
      return SessionExecution.Service.of({
        active: Effect.succeed(new Set()),
        isActive: () => Effect.succeed(false),
        resume: complete,
        reserveRecovery: () => Effect.succeed(undefined),
        wake: () => Effect.void,
        interrupt: () => Effect.succeed(false),
        awaitIdle: (sessionID) => complete(sessionID).pipe(Effect.exit, Effect.asVoid),
      })
    }),
  ),
  deps: [Bus.node, SessionStore.node],
})

// The joined execution settles with a stale reply while a doorbell rung during its settlement
// has already started a successor that handles the continuation.
const successorExecutionNode = makeGlobalNode({
  service: SessionExecution.Service,
  layer: Layer.effect(
    SessionExecution.Service,
    Effect.gen(function* () {
      const bus = yield* Bus.Service
      const active = new Set<Session.ID>()
      return SessionExecution.Service.of({
        active: Effect.sync(() => new Set(active)),
        isActive: (sessionID) => Effect.sync(() => active.has(sessionID)),
        resume: (sessionID) =>
          publishTurn(bus, sessionID, "stale reply").pipe(Effect.andThen(Effect.sync(() => active.add(sessionID)))),
        reserveRecovery: () => Effect.succeed(undefined),
        wake: () => Effect.void,
        interrupt: () => Effect.succeed(false),
        awaitIdle: (sessionID) => (active.delete(sessionID) ? publishTurn(bus, sessionID, childText) : Effect.void),
      })
    }),
  ),
  deps: [Bus.node],
})

const subagentPluginSupervisor = makeLocationNode({
  name: "test/subagent-plugins",
  layer: Layer.effectDiscard(
    Effect.gen(function* () {
      const hooks = yield* PluginHooks.Service
      yield* registerToolPlugin(
        SubagentTool.Plugin,
        { session: { hook: (name, callback, options) => hooks.register("session", name, callback, options) } },
        (name, callback) => hooks.register("tool", name, callback),
      )
    }),
  ),
  deps: [
    Agent.node,
    Bus.node,
    Config.node,
    Model.node,
    Permission.node,
    Session.node,
    Job.node,
    TaskRunner.node,
    Tool.node,
    PluginHooks.node,
  ],
})

const nodes = LayerNode.group([
  Database.node,
  Bus.node,
  Job.node,
  Task.node,
  SessionStore.node,
  Session.node,
  SessionExecution.node,
  LocationServiceMap.node,
])
const replacements = [
  SessionExecution.node.replace(executionNode),
  Global.node.replace(tempGlobalLayer),
  offlineModels,
] satisfies LayerNode.Replacements
const productionIt = testEffect(AppNodeBuilder.build(nodes, replacements))
const it = testEffect(
  AppNodeBuilder.build(nodes, [...replacements, PluginSupervisor.node.replace(subagentPluginSupervisor)]),
)
const followIt = testEffect(
  AppNodeBuilder.build(nodes, [
    SessionExecution.node.replace(successorExecutionNode),
    Global.node.replace(tempGlobalLayer),
    offlineModels,
    PluginSupervisor.node.replace(subagentPluginSupervisor),
  ]),
)
const completionLLM = TestLLM.testLayer({ fallback: TestLLM.text(childText, "completion") })
const restartIt = testEffect(
  AppNodeBuilder.build(LayerNode.group([Database.node, KV.node, Global.node]), [Global.node.replace(tempGlobalLayer)]),
)
const completionReplacements = [
  Global.node.replace(tempGlobalLayer),
  offlineModels,
  PluginSupervisor.node.replace(subagentPluginSupervisor),
  LayerNodePlatform.llmClient.replace(completionLLM),
  SessionRunnerModel.node.replace(
    Layer.succeed(SessionRunnerModel.Service, {
      resolve: () =>
        Effect.succeed(
          SessionRunnerModel.resolved(LanguageModel.make({ id: "child", provider: "test", route: OpenAIChat.route }), {
            capabilities: { tools: true, input: ["text"], output: ["text"] },
            cost: [],
            limit: { context: 200_000, output: 32_000 },
          }),
        ),
    }),
  ),
] satisfies LayerNode.Replacements
const completionIt = testEffect(
  Layer.merge(
    completionLLM,
    AppNodeBuilder.build(LayerNode.group([nodes, SessionRestart.node, KV.node]), completionReplacements),
  ),
)

// Replies to the child request whose transcript contains `marker`; other turns, including the parent's
// own turns woken by notices, keep the default reply regardless of the order they reach the model.
const replyTo =
  (marker: string, reply: string): TestLLM.Responder =>
  (request) =>
    JSON.stringify(request.messages).includes(marker)
      ? TestLLM.text(reply, "reply")
      : TestLLM.text(childText, "completion")

// Collects the next `count` synthetic notices admitted to the parent, failing fast when they never arrive.
const parentNotices = (parentID: Session.ID, count: number) =>
  Bus.Service.use((bus) =>
    bus.subscribe(SessionEvent.InboxEnqueued).pipe(
      Stream.filter((event) => event.data.sessionID === parentID && event.data.item.type === "synthetic"),
      // Copy the item: asserting on the live event would share it with the admission still in flight.
      Stream.map((event) => structuredClone(event.data.item)),
      Stream.take(count),
      Stream.runCollect,
      Effect.map((notices) => Array.from(notices)),
      Effect.timeout("3 seconds"),
      Effect.forkScoped({ startImmediately: true }),
    ),
  )

const withSubagent = (location: Location.Ref) =>
  Effect.gen(function* () {
    const locations = yield* LocationServiceMap.Service
    yield* Plugin.Service.use((plugins) => plugins.awaitActivation).pipe(Effect.provide(locations.get(location)))
    yield* Provider.Service.use((providers) =>
      providers.transform((editor) => {
        editor.models.update(overrideModel.providerID, overrideModel.id, (model) => {
          model.variants = [{ id: Model.VariantID.make("fast") }]
        })
        editor.models.update(Provider.ID.make("test"), Model.ID.make("plain"), () => {})
      }),
    ).pipe(Effect.provide(locations.get(location)))
    yield* Agent.Service.use((agents) =>
      agents.transform((editor) => {
        // The caller identity used by executeTool; subagent permission asserts against it.
        editor.update(toolIdentity.agent, (agent) => {
          agent.mode = "primary"
          agent.permissions.push({ action: "*", resource: "*", effect: "allow" })
        })
        editor.update(Agent.ID.make("reviewer"), (agent) => {
          agent.mode = "subagent"
          agent.model = childModel
        })
        editor.update(Agent.ID.make("fallback"), (agent) => {
          agent.mode = "subagent"
        })
        editor.update(Agent.ID.make("primary"), (agent) => {
          agent.mode = "primary"
        })
      }),
    ).pipe(Effect.provide(locations.get(location)))
  })

describe("SubagentTool", () => {
  for (const hookFailure of [false, true]) {
    completionIt.live(
      hookFailure
        ? "reports TaskCompleted hook rejection as a failed resume notice"
        : "successfully resumes a genuinely failed child preserving its transcript and model",
      () =>
        Effect.gen(function* () {
          const dir = yield* Effect.acquireRelease(
            Effect.promise(() => tmpdir()),
            (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
          )
          if (hookFailure)
            yield* Effect.promise(() =>
              Bun.write(
                path.join(dir.path, "plasma.json"),
                JSON.stringify({
                  hooks: { TaskCompleted: [{ command: "cat >/dev/null; exit 2" }] },
                }),
              ),
            )
          const sessions = yield* Session.Service
          const jobs = yield* Job.Service
          const tasks = yield* Task.Service
          const bus = yield* Bus.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
          })
          const child = yield* sessions.create({
            parentID: parent.id,
            agent: Agent.ID.make("reviewer"),
            model: childModel,
          })
          yield* withSubagent(parent.location)
          if (hookFailure)
            yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
          if (!hookFailure) {
            yield* llm.push(
              TestLLM.failAfter(
                new AIError({ reason: new AuthenticationError({ message: "Test authentication failure" }) }),
              ),
            )
            yield* sessions.prompt({ sessionID: child.id, text: "Keep the failed original task" })
            yield* sessions.wait(child.id)
            yield* jobs.pendingBackground.pipe(
              Effect.repeat({ until: (pending) => pending.length === 0, schedule: Schedule.spaced("5 millis") }),
            )
            yield* sessions.wait(parent.id)
            expect((yield* sessions.get(child.id)).outcome).toBe("failed")
          }
          const before = yield* sessions.context(child.id)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const notices = yield* parentNotices(parent.id, 1)
          const result = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "resume-failed",
              name: SubagentTool.resumeName,
              input: { sessionID: child.id },
            },
          })
          expect(result.status).toBe("completed")
          expect(yield* Fiber.join(notices)).toMatchObject([
            {
              payload: {
                metadata: {
                  childID: child.id,
                  taskID: result.output?.taskID,
                  state: hookFailure ? "error" : "completed",
                },
              },
            },
          ])
          expect((yield* tasks.list({ sessionID: child.id })).map((task) => task.status)).toEqual([
            hookFailure ? "failed" : "completed",
          ])
          expect((yield* sessions.get(child.id)).model).toMatchObject(childModel)
          expect((yield* sessions.context(child.id)).slice(0, before.length)).toEqual(before)
        }),
    )
  }

  completionIt.live("does not cancel a completed resume while its task completion hook is still running", () =>
    Effect.gen(function* () {
      const dir = yield* Effect.acquireRelease(
        Effect.promise(() => tmpdir()),
        (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
      )
      yield* Effect.promise(() =>
        Bun.write(
          path.join(dir.path, "plasma.json"),
          JSON.stringify({
            hooks: {
              TaskCompleted: [
                {
                  command:
                    "cat >/dev/null; touch completion-started; while [ ! -e completion-proceed ]; do sleep 0.01; done",
                },
              ],
            },
          }),
        ),
      )
      const sessions = yield* Session.Service
      const jobs = yield* Job.Service
      const tasks = yield* Task.Service
      const bus = yield* Bus.Service
      const parent = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
        model: parentModel,
      })
      const child = yield* sessions.create({ parentID: parent.id, agent: Agent.ID.make("reviewer"), model: childModel })
      yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
      yield* withSubagent(parent.location)
      const locations = yield* LocationServiceMap.Service
      const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
      const notices = yield* parentNotices(parent.id, 1)
      const resumed = yield* executeTool(registry, {
        sessionID: parent.id,
        ...toolIdentity,
        call: {
          type: "tool-call",
          id: "resume-completion-race",
          name: SubagentTool.resumeName,
          input: { sessionID: child.id },
        },
      })
      const taskID = Task.ID.make(resumed.output?.taskID)
      yield* Effect.promise(() => Bun.file(path.join(dir.path, "completion-started")).exists()).pipe(
        Effect.repeat({ until: Boolean, schedule: Schedule.spaced("5 millis") }),
        Effect.timeout("3 seconds"),
      )
      expect(yield* jobs.get(child.id)).toMatchObject({ status: "completed", recovery: { taskID } })
      expect((yield* tasks.get(taskID)).status).toBe("running")
      expect(
        yield* executeTool(registry, {
          sessionID: parent.id,
          ...toolIdentity,
          call: {
            type: "tool-call",
            id: "cancel-completion-race",
            name: SubagentTool.cancelName,
            input: { sessionID: child.id },
          },
        }),
      ).toMatchObject({ status: "completed", output: { sessionID: child.id, state: "completed" } })
      expect((yield* tasks.get(taskID)).status).toBe("running")
      yield* Effect.promise(() => Bun.write(path.join(dir.path, "completion-proceed"), ""))
      expect(yield* Fiber.join(notices)).toMatchObject([
        {
          payload: {
            metadata: {
              childID: child.id,
              taskID,
              state: "completed",
            },
          },
        },
      ])
      expect((yield* tasks.get(taskID)).status).toBe("completed")
    }),
  )

  completionIt.live("starts a resumed child's time limit after prompt admission", () =>
    Effect.gen(function* () {
      const dir = yield* Effect.acquireRelease(
        Effect.promise(() => tmpdir()),
        (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
      )
      const sessions = yield* Session.Service
      const jobs = yield* Job.Service
      const tasks = yield* Task.Service
      const bus = yield* Bus.Service
      const parent = yield* sessions.create({
        location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
        model: parentModel,
      })
      const child = yield* sessions.create({ parentID: parent.id, agent: Agent.ID.make("reviewer"), model: childModel })
      yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
      yield* withSubagent(parent.location)
      const locations = yield* LocationServiceMap.Service
      const location = locations.get(parent.location)
      yield* Agent.Service.use((agents) =>
        agents.transform((editor) =>
          editor.update(Agent.ID.make("reviewer"), (agent) => {
            agent.timeout = 30
          }),
        ),
      ).pipe(Effect.provide(location))
      const entered = yield* Deferred.make<void>()
      const proceed = yield* Deferred.make<void>()
      const hooks = yield* PluginHooks.Service.pipe(Effect.provide(location))
      yield* hooks.register("session", "prompt", (event) =>
        event.sessionID !== child.id
          ? Effect.void
          : Deferred.succeed(entered, undefined).pipe(Effect.andThen(Deferred.await(proceed))),
      )
      const registry = yield* Tool.Service.pipe(Effect.provide(location))
      const notices = yield* parentNotices(parent.id, 1)
      const resuming = yield* executeTool(registry, {
        sessionID: parent.id,
        ...toolIdentity,
        call: {
          type: "tool-call",
          id: "resume-after-admission",
          name: SubagentTool.resumeName,
          input: { sessionID: child.id },
        },
      }).pipe(Effect.forkScoped)
      yield* Deferred.await(entered)
      yield* Effect.sleep("75 millis")
      expect(yield* jobs.get(child.id)).toMatchObject({ status: "running", recovery: { timeout: 30 } })
      expect((yield* sessions.get(child.id)).resume).toBeUndefined()
      yield* Deferred.succeed(proceed, undefined)
      const resumed = yield* Fiber.join(resuming)
      const taskID = Task.ID.make(resumed.output?.taskID)
      expect(yield* Fiber.join(notices)).toMatchObject([
        {
          payload: {
            metadata: {
              childID: child.id,
              taskID,
              state: "completed",
            },
          },
        },
      ])
      expect((yield* tasks.get(taskID)).status).toBe("completed")
    }),
  )

  for (const phase of ["permission", "TaskStarted"] as const) {
    completionIt.live(`cancel waits for an in-flight resume at ${phase} and cancels its exact generation`, () =>
      Effect.gen(function* () {
        const dir = yield* Effect.acquireRelease(
          Effect.promise(() => tmpdir()),
          (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
        )
        if (phase === "TaskStarted")
          yield* Effect.promise(() =>
            Bun.write(
              path.join(dir.path, "plasma.json"),
              JSON.stringify({
                hooks: {
                  TaskStarted: [
                    { command: "cat >/dev/null; touch started; while [ ! -e proceed ]; do sleep 0.01; done" },
                  ],
                },
              }),
            ),
          )
        const sessions = yield* Session.Service
        const tasks = yield* Task.Service
        const jobs = yield* Job.Service
        const bus = yield* Bus.Service
        const llm = yield* TestLLM.Test
        const parent = yield* sessions.create({
          location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
          model: parentModel,
        })
        const child = yield* sessions.create({
          parentID: parent.id,
          agent: Agent.ID.make("reviewer"),
          model: childModel,
        })
        yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
        yield* withSubagent(parent.location)
        const locations = yield* LocationServiceMap.Service
        const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
        const hooks = yield* PluginHooks.Service.pipe(Effect.provide(locations.get(parent.location)))
        const waiting = yield* Deferred.make<void>()
        const release = yield* Deferred.make<void>()
        if (phase === "permission")
          yield* hooks.register("permission", "evaluate", (event) =>
            event.action === "subagent"
              ? Deferred.succeed(waiting, undefined).pipe(Effect.andThen(Deferred.await(release)))
              : Effect.void,
          )
        const call = (name: string) =>
          executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: { type: "tool-call", id: name, name, input: { sessionID: child.id } },
          })
        yield* llm.push(TestLLM.hangAfter())
        const resume = yield* call(SubagentTool.resumeName).pipe(Effect.forkScoped)
        if (phase === "permission") yield* Deferred.await(waiting)
        if (phase === "TaskStarted")
          yield* Effect.promise(() => Bun.file(path.join(dir.path, "started")).exists()).pipe(
            Effect.repeat({ until: Boolean, schedule: Schedule.spaced("5 millis") }),
            Effect.timeout("3 seconds"),
          )
        const cancelled = yield* Deferred.make<void>()
        const cancel = yield* call(SubagentTool.cancelName).pipe(
          Effect.tap(() => Deferred.succeed(cancelled, undefined)),
          Effect.forkScoped,
        )
        yield* Effect.yieldNow
        expect(yield* Deferred.isDone(cancelled)).toBe(false)
        yield* Deferred.succeed(release, undefined)
        if (phase === "TaskStarted") yield* Effect.promise(() => Bun.write(path.join(dir.path, "proceed"), ""))
        expect(yield* Fiber.join(resume)).toMatchObject({ status: "completed" })
        expect(yield* Fiber.join(cancel)).toMatchObject({ status: "completed" })
        expect(yield* tasks.list({ sessionID: child.id })).toMatchObject([{ status: "cancelled" }])
        expect(yield* jobs.get(child.id)).toMatchObject({ status: "cancelled" })
        expect((yield* sessions.active).has(child.id)).toBe(false)
      }),
    )
  }

  for (const mutation of ["agent", "model", "variant", "archive", "outcome", "idle"] as const) {
    completionIt.live(`rejects a stale resume after ${mutation} changes during permission`, () =>
      Effect.gen(function* () {
        const dir = yield* Effect.acquireRelease(
          Effect.promise(() => tmpdir()),
          (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
        )
        const sessions = yield* Session.Service
        const tasks = yield* Task.Service
        const jobs = yield* Job.Service
        const bus = yield* Bus.Service
        const database = yield* Database.Service
        const llm = yield* TestLLM.Test
        const parent = yield* sessions.create({
          location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
          model: parentModel,
        })
        const child = yield* sessions.create({
          parentID: parent.id,
          agent: Agent.ID.make("reviewer"),
          model: childModel,
        })
        yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
        yield* withSubagent(parent.location)
        const locations = yield* LocationServiceMap.Service
        const location = locations.get(parent.location)
        const registry = yield* Tool.Service.pipe(Effect.provide(location))
        const hooks = yield* PluginHooks.Service.pipe(Effect.provide(location))
        const waiting = yield* Deferred.make<void>()
        const release = yield* Deferred.make<void>()
        yield* hooks.register("permission", "evaluate", (event) =>
          event.action === "subagent"
            ? Deferred.succeed(waiting, undefined).pipe(Effect.andThen(Deferred.await(release)))
            : Effect.void,
        )
        const pending = yield* executeTool(registry, {
          sessionID: parent.id,
          ...toolIdentity,
          call: {
            type: "tool-call",
            id: "stale-resume",
            name: SubagentTool.resumeName,
            input: { sessionID: child.id },
          },
        }).pipe(Effect.forkScoped)
        yield* Deferred.await(waiting)
        if (mutation === "agent") yield* sessions.switchAgent({ sessionID: child.id, agent: Agent.ID.make("explore") })
        if (mutation === "model") yield* sessions.switchModel({ sessionID: child.id, model: parentModel })
        if (mutation === "variant")
          yield* sessions.switchModel({
            sessionID: child.id,
            model: { ...childModel, variant: Model.VariantID.make("changed") },
          })
        if (mutation === "archive")
          yield* database.db
            .update(SessionTable)
            .set({ time_archived: Date.now() })
            .where(eq(SessionTable.id, child.id))
            .run()
            .pipe(Effect.orDie)
        if (mutation === "outcome") yield* bus.publish(SessionEvent.Execution.Succeeded, { sessionID: child.id })
        if (mutation === "idle")
          yield* database.db
            .update(SessionTable)
            .set({ time_idle: Date.now() + 1000 })
            .where(eq(SessionTable.id, child.id))
            .run()
            .pipe(Effect.orDie)
        const before = yield* sessions.get(child.id)
        yield* Deferred.succeed(release, undefined)
        expect(yield* Fiber.join(pending)).toMatchObject({ status: "error" })
        expect(yield* sessions.get(child.id)).toEqual(before)
        expect((yield* tasks.list({ sessionID: child.id })).map((task) => task.status)).toEqual(
          mutation === "outcome" || mutation === "idle" ? [] : ["failed"],
        )
        expect(yield* jobs.pendingBackground).toEqual([])
        expect((yield* jobs.get(child.id))?.status).not.toBe("running")
        expect(yield* sessions.inbox(child.id)).toEqual([])
        expect((yield* sessions.active).has(child.id)).toBe(false)
        expect(yield* llm.requests()).toEqual([])
        expect(
          yield* database.db
            .select({ claim: SessionTable.time_suspended })
            .from(SessionTable)
            .where(eq(SessionTable.id, child.id))
            .get()
            .pipe(Effect.orDie),
        ).toEqual({ claim: null })
      }),
    )
  }

  restartIt.live("recovers a real hanging session_resume launch across runtime replacement exactly once", () =>
    Effect.gen(function* () {
      const database = yield* Database.Service
      const kv = yield* KV.Service
      const global = yield* Global.Service
      const directory = yield* Effect.acquireRelease(
        Effect.promise(() => tmpdir()),
        (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
      )
      const process = () =>
        Layer.merge(
          completionLLM,
          AppNodeBuilder.build(LayerNode.group([nodes, SessionRestart.node, KV.node]), [
            ...completionReplacements.slice(1),
            Global.node.replace(Layer.succeed(Global.Service, global)),
            Database.node.replace(Layer.succeed(Database.Service, database)),
            KV.node.replace(Layer.succeed(KV.Service, kv)),
          ]),
        ).pipe(Layer.fresh)
      const firstScope = yield* Scope.make()
      yield* Effect.addFinalizer(() => Scope.close(firstScope, Exit.void))
      const first = yield* Layer.buildWithScope(process(), firstScope)
      const launched = yield* Effect.gen(function* () {
        const sessions = yield* Session.Service
        const jobs = yield* Job.Service
        const llm = yield* TestLLM.Test
        const parent = yield* sessions.create({
          location: Location.Ref.make({ directory: AbsolutePath.make(directory.path) }),
          model: parentModel,
        })
        yield* withSubagent(parent.location)
        const locations = yield* LocationServiceMap.Service
        const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
        const call = (name: string, input: Record<string, unknown>) =>
          executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: { type: "tool-call", id: `restart-${name}`, name, input },
          })
        yield* llm.push(TestLLM.hangAfter())
        const initial = yield* call(SubagentTool.name, {
          agent: "reviewer",
          description: "Restarted review",
          prompt: "Preserve real resume history",
          background: true,
        })
        const childID = outputSessionID(initial.metadata)
        yield* llm.wait(1)
        yield* call(SubagentTool.cancelName, { sessionID: childID })
        yield* jobs.pendingBackground.pipe(
          Effect.repeat({ until: (pending) => pending.length === 0, schedule: Schedule.spaced("5 millis") }),
        )
        yield* sessions.wait(parent.id)
        const requests = (yield* llm.requests()).length
        yield* llm.push(TestLLM.hangAfter())
        const result = yield* call(SubagentTool.resumeName, { sessionID: childID })
        expect(result.status).toBe("completed")
        yield* llm.wait(requests + 1)
        const marker = (yield* jobs.pendingBackground).find((job) => job.id === childID)
        expect(marker).toMatchObject({ status: "running", recovery: { taskID: result.output?.taskID, resume: true } })
        if (!marker) return yield* Effect.die("Missing resume marker")
        expect((yield* sessions.get(childID)).resume).toEqual({
          taskID: result.output?.taskID,
          requesterID: parent.id,
        })
        expect(
          yield* database.db
            .select({ claim: SessionTable.time_suspended })
            .from(SessionTable)
            .where(eq(SessionTable.id, childID))
            .get()
            .pipe(Effect.orDie),
        ).toEqual({ claim: expect.any(Number) })
        return { parentID: parent.id, childID, marker }
      }).pipe(Effect.provide(first))
      yield* Scope.close(firstScope, Exit.void)
      const secondScope = yield* Scope.make()
      yield* Effect.addFinalizer(() => Scope.close(secondScope, Exit.void))
      const second = yield* Layer.buildWithScope(process(), secondScope)
      yield* Effect.gen(function* () {
        const sessions = yield* Session.Service
        const jobs = yield* Job.Service
        const tasks = yield* Task.Service
        const restart = yield* SessionRestart.Service
        yield* withSubagent((yield* sessions.get(launched.parentID)).location)
        const notices = yield* parentNotices(launched.parentID, 1)
        yield* restart.resumeSuspendedSessions
        expect(yield* Fiber.join(notices)).toMatchObject([
          {
            payload: {
              metadata: {
                childID: launched.childID,
                taskID: launched.marker.recovery.kind === "subagent" ? launched.marker.recovery.taskID : undefined,
                state: "completed",
              },
            },
          },
        ])
        yield* sessions.wait(launched.parentID)
        yield* jobs.pendingBackground.pipe(
          Effect.repeat({ until: (pending) => pending.length === 0, schedule: Schedule.spaced("5 millis") }),
        )
        const taskID = launched.marker.recovery.kind === "subagent" ? launched.marker.recovery.taskID : undefined
        if (!taskID) return yield* Effect.die("Missing resumed task identity")
        expect((yield* tasks.get(Task.ID.make(taskID))).status).toBe("completed")
        expect((yield* sessions.get(launched.childID)).outcome).toBe("succeeded")
        yield* restart.resumeSuspendedSessions
        yield* sessions.wait(launched.parentID)
        expect(
          (yield* sessions.context(launched.parentID)).filter(
            (message) => message.id === launched.marker.notificationID,
          ),
        ).toHaveLength(1)
        expect(yield* jobs.pendingBackground).toEqual([])
      }).pipe(Effect.provide(second))
    }).pipe(Effect.timeout("10 seconds")),
  )

  completionIt.live("interrupting a slow TaskStarted hook leaves no task, prompt or job running", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(
              path.join(dir.path, "plasma.json"),
              JSON.stringify({
                hooks: {
                  TaskStarted: [
                    { command: "cat >/dev/null; touch started; while [ ! -e proceed ]; do sleep 0.01; done" },
                  ],
                },
              }),
            ),
          )
          const sessions = yield* Session.Service
          const tasks = yield* Task.Service
          const jobs = yield* Job.Service
          const bus = yield* Bus.Service
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
          })
          const child = yield* sessions.create({
            parentID: parent.id,
            agent: Agent.ID.make("reviewer"),
            model: childModel,
          })
          yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const resume = executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "slow-resume",
              name: SubagentTool.resumeName,
              input: { sessionID: child.id },
            },
          })
          const launching = yield* resume.pipe(Effect.forkScoped)
          yield* Effect.promise(() => Bun.file(path.join(dir.path, "started")).exists()).pipe(
            Effect.repeat({ until: Boolean, schedule: Schedule.spaced("5 millis") }),
            Effect.timeout("3 seconds"),
          )
          expect(yield* tasks.list({ sessionID: child.id })).toMatchObject([{ status: "running", sessionID: child.id }])
          expect(yield* jobs.get(child.id)).toBeUndefined()
          yield* Fiber.interrupt(launching)
          expect(yield* tasks.list({ sessionID: child.id })).toMatchObject([{ status: "cancelled" }])
          expect(yield* jobs.get(child.id)).toBeUndefined()
          expect(yield* sessions.inbox(child.id)).toEqual([])
          expect((yield* sessions.get(child.id)).resume).toBeUndefined()
          const overtaken = yield* resume.pipe(Effect.forkScoped)
          yield* tasks.list({ sessionID: child.id }).pipe(
            Effect.repeat({
              until: (rows) => rows.some((task) => task.status === "running"),
              schedule: Schedule.spaced("5 millis"),
            }),
            Effect.timeout("3 seconds"),
          )
          const llm = yield* TestLLM.Test
          yield* llm.push(TestLLM.hangAfter())
          yield* sessions.prompt({ sessionID: child.id, text: "Direct work overtakes the slow hook" })
          yield* llm.wait(1)
          yield* Effect.promise(() => Bun.write(path.join(dir.path, "proceed"), ""))
          expect(yield* Fiber.join(overtaken)).toMatchObject({ status: "error" })
          expect((yield* sessions.active).has(child.id)).toBe(true)
          expect(yield* jobs.get(child.id)).toMatchObject({ status: "running", recovery: { taskID: null } })
          expect((yield* tasks.list({ sessionID: child.id })).map((task) => task.status).toSorted()).toEqual([
            "cancelled",
            "failed",
          ])
          yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "cancel-direct",
              name: SubagentTool.cancelName,
              input: { sessionID: child.id },
            },
          })
          expect(yield* resume).toMatchObject({ status: "completed" })
        }),
      ),
    ),
  )

  for (const continuation of [false, true]) {
    completionIt.live(
      `serializes ${continuation ? "ordinary continuation against resume" : "concurrent resumes"} and rejects a resume overtaken by direct prompt admission`,
      () =>
        Effect.acquireRelease(
          Effect.promise(() => tmpdir()),
          (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
        ).pipe(
          Effect.flatMap((dir) =>
            Effect.gen(function* () {
              const sessions = yield* Session.Service
              const tasks = yield* Task.Service
              const bus = yield* Bus.Service
              const llm = yield* TestLLM.Test
              const parent = yield* sessions.create({
                location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
                model: parentModel,
              })
              const child = yield* sessions.create({
                parentID: parent.id,
                agent: Agent.ID.make("reviewer"),
                model: childModel,
              })
              yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
              yield* withSubagent(parent.location)
              const locations = yield* LocationServiceMap.Service
              const location = locations.get(parent.location)
              const registry = yield* Tool.Service.pipe(Effect.provide(location))
              const hooks = yield* PluginHooks.Service.pipe(Effect.provide(location))
              const ready = yield* Deferred.make<void>()
              const release = yield* Deferred.make<void>()
              let arrivals = 0
              const gate = yield* hooks.register("permission", "evaluate", (event) =>
                Effect.gen(function* () {
                  if (event.action !== "subagent") return
                  arrivals++
                  if (arrivals === 1) yield* Deferred.succeed(ready, undefined)
                  yield* Deferred.await(release)
                }),
              )
              const resume = (id: string) =>
                executeTool(registry, {
                  sessionID: parent.id,
                  ...toolIdentity,
                  call: { type: "tool-call", id, name: SubagentTool.resumeName, input: { sessionID: child.id } },
                })
              yield* llm.push(TestLLM.hangAfter())
              const first = continuation
                ? executeTool(registry, {
                    sessionID: parent.id,
                    ...toolIdentity,
                    call: {
                      type: "tool-call",
                      id: "continue-a",
                      name: SubagentTool.name,
                      input: {
                        sessionID: child.id,
                        agent: "reviewer",
                        description: "Ordinary continuation",
                        prompt: "Continue ordinary work",
                        background: true,
                      },
                    },
                  })
                : resume("resume-a")
              const concurrent = yield* Effect.all([first, resume("resume-b")], { concurrency: "unbounded" }).pipe(
                Effect.forkScoped,
              )
              yield* Deferred.await(ready)
              yield* Deferred.succeed(release, undefined)
              const results = yield* Fiber.join(concurrent)
              expect(results.filter((result) => result.status === "completed")).toHaveLength(1)
              expect(results.filter((result) => result.status === "error")).toHaveLength(1)
              expect(yield* tasks.list({ sessionID: child.id })).toHaveLength(1)
              yield* llm.wait(1)
              expect((yield* sessions.context(child.id)).filter((message) => message.type === "user")).toHaveLength(1)
              yield* gate.dispose
              yield* executeTool(registry, {
                sessionID: parent.id,
                ...toolIdentity,
                call: {
                  type: "tool-call",
                  id: "cancel",
                  name: SubagentTool.cancelName,
                  input: { sessionID: child.id },
                },
              })
              const waiting = yield* Deferred.make<void>()
              const proceed = yield* Deferred.make<void>()
              yield* hooks.register("permission", "evaluate", (event) =>
                event.action !== "subagent"
                  ? Effect.void
                  : Deferred.succeed(waiting, undefined).pipe(Effect.andThen(Deferred.await(proceed))),
              )
              const overtaken = yield* resume("resume-overtaken").pipe(Effect.forkScoped)
              yield* Deferred.await(waiting)
              yield* sessions.prompt({ sessionID: child.id, text: "Direct work wins", resume: false })
              yield* Deferred.succeed(proceed, undefined)
              expect(yield* Fiber.join(overtaken)).toMatchObject({ status: "error" })
              expect(yield* tasks.list({ sessionID: child.id })).toHaveLength(1)
              expect(yield* sessions.inbox(child.id)).toMatchObject([{ payload: { text: "Direct work wins" } }])
            }),
          ),
        ),
    )
  }

  completionIt.live("immediately resumes after cancel without letting the old completion cancel the new task", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const tasks = yield* Task.Service
          const jobs = yield* Job.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const call = (name: string, input: Record<string, unknown>) =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: { type: "tool-call", id: name, name, input },
            })
          yield* llm.serve((request) =>
            JSON.stringify(request.messages).includes("Original child task")
              ? TestLLM.hangAfter()
              : TestLLM.text("parent", "parent"),
          )
          const launched = yield* call(SubagentTool.name, {
            agent: "reviewer",
            description: "Immediate resume",
            prompt: "Original child task",
            background: true,
          })
          const childID = outputSessionID(launched.metadata)
          yield* llm.wait(1)
          const old = (yield* jobs.pendingBackground).find((job) => job.id === childID)
          if (old?.recovery?.kind !== "subagent") return yield* Effect.die("Expected subagent recovery")
          yield* call(SubagentTool.cancelName, { sessionID: childID })
          // No wait for the parent's notice or old background marker before the resume.
          const resumed = yield* call(SubagentTool.resumeName, { sessionID: childID })
          expect(resumed).toMatchObject({ status: "completed" })
          const taskID = Task.ID.make(resumed.output?.taskID)
          expect((yield* tasks.get(taskID)).status).toBe("running")
          // Deliver the previous generation late, as can happen after cancellation or recovery.
          yield* SubagentCompletion.deliver(sessions, jobs, tasks, {
            ...old,
            status: "cancelled",
            recovery: old.recovery,
            resume: false,
          })
          expect((yield* tasks.get(taskID)).status).toBe("running")
          yield* SubagentCompletion.deliver(sessions, jobs, tasks, {
            status: "cancelled",
            recovery: { ...old.recovery, taskID: null },
            resume: false,
          })
          expect((yield* tasks.get(taskID)).status).toBe("running")
          expect((yield* tasks.list({ sessionID: childID })).find((task) => task.id !== taskID)?.status).toBe(
            "cancelled",
          )
          yield* call(SubagentTool.cancelName, { sessionID: childID })
          expect((yield* tasks.get(taskID)).status).toBe("cancelled")
          expect(yield* jobs.get(childID)).toMatchObject({ status: "cancelled", recovery: { taskID } })
          const requests = (yield* llm.requests()).filter((request) =>
            JSON.stringify(request.messages).includes("Original child task"),
          ).length
          const restart = yield* SessionRestart.Service
          yield* restart.resumeSuspendedSessions
          expect(
            (yield* llm.requests()).filter((request) =>
              JSON.stringify(request.messages).includes("Original child task"),
            ),
          ).toHaveLength(requests)
          expect((yield* tasks.get(taskID)).status).toBe("cancelled")
        }),
      ),
    ),
  )

  completionIt.live("explicitly resumes a cancelled child without boot recovery reviving it", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const llm = yield* TestLLM.Test
          const jobs = yield* Job.Service
          const tasks = yield* Task.Service
          const store = yield* SessionStore.Service
          const restart = yield* SessionRestart.Service
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const call = (name: string, input: Record<string, unknown>) =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: { type: "tool-call", id: `call-${name}`, name, input },
            })
          yield* llm.push(TestLLM.hangAfter())
          const launched = yield* call(SubagentTool.name, {
            agent: "reviewer",
            description: "Resumable review",
            prompt: "Preserve this original task",
            background: true,
          })
          const childID = outputSessionID(launched.metadata)
          yield* llm.wait(1)
          expect(yield* call(SubagentTool.resumeName, { sessionID: childID })).toMatchObject({ status: "error" })
          const cancelled = yield* parentNotices(parent.id, 1)
          yield* call(SubagentTool.cancelName, { sessionID: childID })
          yield* sessions.wait(childID)
          yield* Fiber.join(cancelled)
          yield* jobs.pendingBackground.pipe(Effect.repeat({ until: (pending) => pending.length === 0 }))
          yield* sessions.wait(parent.id)
          const before = yield* sessions.context(childID)
          expect(
            before.some((message) => message.type === "user" && message.text.includes("Preserve this original task")),
          ).toBe(true)
          expect((yield* sessions.get(childID)).outcome).toBe("interrupted")
          expect(yield* store.listSuspended()).not.toContain(childID)
          const requests = (yield* llm.requests()).length
          yield* restart.resumeSuspendedSessions
          expect((yield* llm.requests()).length).toBe(requests)
          expect((yield* jobs.get(childID))?.status).toBe("cancelled")
          expect((yield* sessions.get(childID)).outcome).toBe("interrupted")

          const agents = yield* Agent.Service.pipe(Effect.provide(locations.get(parent.location)))
          const denied = yield* agents.transform((editor) =>
            editor.update(toolIdentity.agent, (agent) => {
              agent.permissions.push({ action: "subagent", resource: "reviewer", effect: "deny" })
            }),
          )
          expect(yield* call(SubagentTool.resumeName, { sessionID: childID })).toMatchObject({ status: "error" })
          expect((yield* sessions.get(childID)).outcome).toBe("interrupted")
          expect(yield* tasks.list({ sessionID: childID })).toHaveLength(1)
          yield* denied.dispose

          const completed = yield* parentNotices(parent.id, 1)
          const resumed = yield* call(SubagentTool.resumeName, { sessionID: childID })
          expect(resumed).toMatchObject({
            status: "completed",
            output: { sessionID: childID, status: "running" },
            metadata: { "plasma.session_resume": { sessionID: childID, requesterID: parent.id } },
          })
          expect(yield* Fiber.join(completed)).toMatchObject([
            { payload: { metadata: { childID, state: "completed" } } },
          ])
          const after = yield* sessions.get(childID)
          expect(after).toMatchObject({
            parentID: parent.id,
            agent: "reviewer",
            model: childModel,
            outcome: "succeeded",
          })
          expect(after.resume).toEqual({
            requesterID: parent.id,
            taskID: resumed.output?.taskID,
          })
          expect((yield* sessions.context(childID)).slice(0, before.length)).toEqual(before)
          expect(
            (yield* tasks.list({ sessionID: childID })).find((task) => task.id === resumed.output?.taskID),
          ).toMatchObject({ parentID: parent.id, status: "completed" })
          expect(
            (yield* llm.requests()).some((request) => {
              const text = JSON.stringify(request.messages)
              return text.includes("Preserve this original task") && text.includes("explicitly resumed your work")
            }),
          ).toBe(true)
          expect(yield* call(SubagentTool.resumeName, { sessionID: childID })).toMatchObject({ status: "error" })
        }),
      ),
    ),
  )

  it.live("rejects resume outside the caller's children and before a child has interrupted work", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(
              path.join(dir.path, "plasma.json"),
              JSON.stringify({
                hooks: { TaskCreated: [{ command: "cat >/dev/null; exit 2" }] },
              }),
            ),
          )
          const sessions = yield* Session.Service
          const tasks = yield* Task.Service
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
          })
          const other = yield* sessions.create({ location: parent.location })
          const unrelated = yield* sessions.create({ parentID: other.id, agent: Agent.ID.make("reviewer") })
          const bus = yield* Bus.Service
          yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: unrelated.id, reason: "user" })
          const before = yield* sessions.get(unrelated.id)
          const history = yield* sessions.context(unrelated.id)
          const child = yield* sessions.create({ parentID: parent.id, agent: Agent.ID.make("reviewer") })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const rejected = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "unrelated-resume",
              name: SubagentTool.resumeName,
              input: { sessionID: unrelated.id },
            },
          })
          expect(rejected).toMatchObject({
            status: "error",
            error: { message: `Session ${unrelated.id} is not a child of the current session` },
          })
          expect(yield* sessions.get(unrelated.id)).toEqual(before)
          expect(yield* tasks.list({ sessionID: unrelated.id })).toEqual([])
          const jobs = yield* Job.Service
          expect(yield* jobs.get(unrelated.id)).toBeUndefined()
          expect(yield* jobs.pendingBackground).toEqual([])
          expect(yield* sessions.inbox(unrelated.id)).toEqual([])
          expect(yield* sessions.context(unrelated.id)).toEqual(history)
          expect((yield* sessions.active).has(unrelated.id)).toBe(false)
          const database = yield* Database.Service
          expect(
            yield* database.db
              .select({ claim: SessionTable.time_suspended })
              .from(SessionTable)
              .where(eq(SessionTable.id, unrelated.id))
              .get()
              .pipe(Effect.orDie),
          ).toEqual({ claim: null })
          yield* Effect.forEach([parent.id, other.id, child.id, Session.ID.create()], (sessionID) =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: `resume-${sessionID}`,
                name: SubagentTool.resumeName,
                input: { sessionID },
              },
            }).pipe(Effect.tap((result) => Effect.sync(() => expect(result).toMatchObject({ status: "error" })))),
          )
          expect(yield* tasks.list({ parentID: parent.id })).toEqual([])
          expect(yield* sessions.context(child.id)).toEqual([])
          yield* bus.publish(SessionEvent.Execution.Interrupted, { sessionID: child.id, reason: "user" })
          yield* database.db
            .update(SessionTable)
            .set({ time_archived: Date.now() })
            .where(eq(SessionTable.id, child.id))
            .run()
            .pipe(Effect.orDie)
          const archived = yield* sessions.get(child.id)
          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "archived-resume",
                name: SubagentTool.resumeName,
                input: { sessionID: child.id },
              },
            }),
          ).toMatchObject({ status: "error", error: { message: `Session ${child.id} is archived` } })
          expect(yield* sessions.get(child.id)).toEqual(archived)
          expect(yield* tasks.list({ sessionID: child.id })).toEqual([])
          expect(yield* jobs.get(child.id)).toBeUndefined()
          expect(yield* sessions.inbox(child.id)).toEqual([])
          expect((yield* sessions.active).has(child.id)).toBe(false)
          expect(
            yield* database.db
              .select({ claim: SessionTable.time_suspended })
              .from(SessionTable)
              .where(eq(SessionTable.id, child.id))
              .get()
              .pipe(Effect.orDie),
          ).toEqual({ claim: null })
          yield* database.db
            .update(SessionTable)
            .set({ time_archived: null })
            .where(eq(SessionTable.id, child.id))
            .run()
            .pipe(Effect.orDie)
          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "blocked-resume",
                name: SubagentTool.resumeName,
                input: { sessionID: child.id },
              },
            }),
          ).toMatchObject({ status: "error", error: { message: expect.stringContaining("Blocked by TaskCreated") } })
          expect(yield* tasks.list({ sessionID: child.id })).toEqual([])
          expect(yield* sessions.inbox(child.id)).toEqual([])
        }),
      ),
    ),
  )

  completionIt.live("admits one durable completion across live delivery and restart replay", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Completion recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const jobs = yield* Job.Service
          const bus = yield* Bus.Service
          const admitted = yield* Deferred.make<Job.Background>()
          const notifications: SessionMessage.ID[] = []
          yield* bus.project(SessionEvent.InboxEnqueued, (event) =>
            Effect.gen(function* () {
              if (event.data.sessionID !== parent.id || event.data.item.type !== "synthetic") return
              notifications.push(event.data.inboxID)
              const marker = (yield* jobs.pendingBackground).find((job) => job.notificationID === event.data.inboxID)
              // The marker must survive until admission commits, not merely until delivery starts.
              expect(marker?.status).toBe("completed")
              if (marker) yield* Deferred.succeed(admitted, marker)
            }),
          )

          const result = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-completion-replay",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "background review", prompt: "review", background: true },
            },
          })
          const marker = yield* Deferred.await(admitted)
          yield* jobs.pendingBackground.pipe(Effect.repeat({ until: (pending) => pending.length === 0 }))
          yield* sessions.wait(parent.id)
          const messages = (yield* sessions.context(parent.id)).filter((message) => message.type === "synthetic")
          expect(messages).toEqual([
            expect.objectContaining({
              id: marker.notificationID,
              description: "background review",
              text: expect.stringMatching(
                new RegExp(
                  `^<subagent sessionID="${outputSessionID(result.metadata)}" taskID="tsk_\\w+" state="completed" description="background review">\n${childText}\n</subagent>$`,
                ),
              ),
              metadata: {
                source: "subagent",
                childID: outputSessionID(result.metadata),
                agent: "reviewer",
                state: "completed",
                taskID: expect.any(String),
              },
            }),
          ])

          // Reproduce a crash after admission but before acknowledgment using the real persisted marker.
          const kv = yield* KV.Service
          yield* kv.set(`job.background/${marker.notificationID}`, marker)
          const restart = yield* SessionRestart.Service
          yield* restart.resumeSuspendedSessions
          yield* jobs.pendingBackground.pipe(
            Effect.repeat({ until: (pending) => pending.length === 0 }),
            Effect.timeout("3 seconds"),
          )
          yield* sessions.wait(parent.id)
          expect(notifications).toEqual([marker.notificationID])
          expect((yield* sessions.context(parent.id)).filter((message) => message.type === "synthetic")).toEqual(
            messages,
          )
          expect(yield* jobs.pendingBackground).toEqual([])
        }),
      ),
    ),
  )

  completionIt.live("reports a child turn prompted directly after its background job completed", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const jobs = yield* Job.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Direct prompt recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const first = yield* parentNotices(parent.id, 1)
          const launched = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-direct-prompt",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "background review", prompt: "review", background: true },
            },
          })
          const childID = outputSessionID(launched.metadata)
          expect(yield* Fiber.join(first)).toMatchObject([{ payload: { metadata: { childID, state: "completed" } } }])

          // A plugin or the user prompts the child directly; no subagent job observes that turn.
          const later = yield* parentNotices(parent.id, 1)
          yield* llm.serve(replyTo("one more thing", "direct follow-up reply"))
          yield* sessions.prompt({ sessionID: childID, text: "one more thing" })
          expect(yield* Fiber.join(later)).toMatchObject([
            {
              payload: {
                text: expect.stringContaining("direct follow-up reply"),
                metadata: { source: "subagent", childID, agent: "reviewer", state: "completed" },
              },
            },
          ])
          yield* jobs.pendingBackground.pipe(Effect.repeat({ until: (pending) => pending.length === 0 }))
        }),
      ),
    ),
  )

  completionIt.live("reports a child turn woken by its own background work", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Background work recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const first = yield* parentNotices(parent.id, 1)
          const launched = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-background-work",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "background review", prompt: "start work", background: true },
            },
          })
          const childID = outputSessionID(launched.metadata)
          yield* Fiber.join(first)

          // The child's background shell finishes and wakes it the way the shell tool does.
          const later = yield* parentNotices(parent.id, 1)
          yield* llm.serve(replyTo("Background command finished", "FINAL"))
          yield* sessions.synthetic({
            sessionID: childID,
            text: "Background command finished: DONE",
            description: "sleep 20; echo DONE",
            metadata: { source: "shell", state: "completed" },
          })
          expect(yield* Fiber.join(later)).toMatchObject([
            { payload: { text: expect.stringContaining("FINAL"), metadata: { childID, state: "completed" } } },
          ])
        }),
      ),
    ),
  )

  completionIt.live("does not report foreground or empty child turns again", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const execution = yield* SessionExecution.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Foreground recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const notices = yield* parentNotices(parent.id, 1)
          const settled = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-foreground-once",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "review", prompt: "review", background: false },
            },
          })
          expect(settled).toMatchObject({ status: "completed", metadata: { status: "completed" } })
          const childID = outputSessionID(settled.metadata)
          // A wake with nothing to deliver runs a busy period that produces nothing new.
          yield* execution.wake(childID)
          yield* sessions.wait(childID)
          yield* llm.serve(replyTo("one more thing", "direct follow-up reply"))
          yield* sessions.prompt({ sessionID: childID, text: "one more thing" })
          // Busy periods are observed in order, so the first notice proves the earlier ones stayed quiet.
          expect(yield* Fiber.join(notices)).toMatchObject([
            { payload: { text: expect.stringContaining("direct follow-up reply"), metadata: { childID } } },
          ])
        }),
      ),
    ),
  )

  completionIt.live("does not wake the parent for a child its interrupted call abandoned", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Interrupted recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const notices = yield* parentNotices(parent.id, 1)
          // The child's turn stops only after its stream cleanup, well after its job was cancelled.
          yield* llm.push(TestLLM.hangAfter().pipe(Stream.ensuring(Effect.sleep("50 millis"))))
          const call = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-foreground-interrupted",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "review", prompt: "review", background: false },
            },
          }).pipe(Effect.forkScoped({ startImmediately: true }))
          yield* llm.wait(1)
          const childID = (yield* sessions.list({ parentID: parent.id })).data[0]?.id
          if (childID === undefined) return yield* Effect.die("Expected a child session")
          // The user stops the parent while its foreground subagent is mid-turn.
          yield* Fiber.interrupt(call)
          yield* sessions.wait(childID)
          yield* llm.serve(replyTo("one more thing", "direct follow-up reply"))
          yield* sessions.prompt({ sessionID: childID, text: "one more thing" })
          expect(yield* Fiber.join(notices)).toMatchObject([
            { payload: { text: expect.stringContaining("direct follow-up reply"), metadata: { childID } } },
          ])
        }),
      ),
    ),
  )

  completionIt.live("interrupts a foreground subagent that exceeds its agent's time limit", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Timeout recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          yield* Agent.Service.use((agents) =>
            agents.transform((editor) =>
              editor.update(Agent.ID.make("reviewer"), (agent) => {
                agent.timeout = 50
              }),
            ),
          ).pipe(Effect.provide(locations.get(parent.location)))
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          yield* llm.push(TestLLM.hangAfter())
          const settled = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-foreground-timeout",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "slow review", prompt: "review", background: false },
            },
          })
          const childID = (yield* sessions.list({ parentID: parent.id })).data[0]?.id
          if (childID === undefined) return yield* Effect.die("Expected a child session")
          expect(settled).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: `Subagent timed out (sessionID: ${childID}): Exceeded the time limit of 50ms. The subagent was interrupted; pass its sessionID to continue it.`,
            },
          })
          yield* sessions.wait(childID)
          expect((yield* sessions.get(childID)).outcome).toBe("interrupted")
        }),
      ),
    ),
  )

  completionIt.live("lists configured model tiers in the tool description", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(
              path.join(dir.path, "plasma.json"),
              JSON.stringify({ model_tiers: { fast: "test/override#fast", strong: "test/parent" } }),
            ),
          )
          const sessions = yield* Session.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Tier listing",
          })
          yield* withSubagent(parent.location)

          const descriptions: string[] = []
          yield* llm.serve((request) => {
            const tool = request.tools.find((tool) => tool.name === SubagentTool.name)
            if (tool?.description !== undefined) descriptions.push(tool.description)
            return TestLLM.text(childText, "completion")
          })
          yield* sessions.prompt({ sessionID: parent.id, text: "which tiers exist?" })
          yield* sessions.wait(parent.id)
          expect(descriptions[0]).toEndWith(
            "\n\nModel tiers (pass the tier name as model):\n- fast: test/override#fast\n- strong: test/parent",
          )
        }),
      ),
    ),
  )

  completionIt.live("reports a background subagent that exceeds the default time limit as timed out", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(path.join(dir.path, "plasma.json"), JSON.stringify({ experimental: { subagent_timeout: 50 } })),
          )
          const sessions = yield* Session.Service
          const jobs = yield* Job.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Background timeout recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const notices = yield* parentNotices(parent.id, 2)
          yield* llm.push(TestLLM.hangAfter())
          const launched = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-background-timeout",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "slow review", prompt: "review", background: true },
            },
          })
          const childID = outputSessionID(launched.metadata)
          yield* sessions.wait(childID)
          expect((yield* sessions.get(childID)).outcome).toBe("interrupted")
          // The interrupted busy period stays covered by the timed-out job: the next notice is a new turn.
          yield* llm.serve(replyTo("one more thing", "direct follow-up reply"))
          yield* sessions.prompt({ sessionID: childID, text: "one more thing" })
          expect(yield* Fiber.join(notices)).toMatchObject([
            {
              payload: {
                text: expect.stringContaining(
                  "Subagent timed out and was interrupted: Exceeded the time limit of 50ms",
                ),
                metadata: { childID, state: "timed_out" },
              },
            },
            { payload: { text: expect.stringContaining("direct follow-up reply"), metadata: { childID } } },
          ])
          yield* jobs.pendingBackground.pipe(Effect.repeat({ until: (pending) => pending.length === 0 }))
        }),
      ),
    ),
  )

  completionIt.live("reports a background subagent waiting on permission and cancels it", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(path.join(dir.path, "plasma.json"), JSON.stringify({ experimental: { subagent_depth: 2 } })),
          )
          const sessions = yield* Session.Service
          const llm = yield* TestLLM.Test
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
            title: "Cancellation recipient",
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const location = locations.get(parent.location)
          // The child's own nested subagent call must be approved first, so it parks on a permission ask.
          yield* askFor((event) => event.action === "subagent" && event.sessionID !== parent.id).pipe(
            Effect.provide(location),
          )
          const registry = yield* Tool.Service.pipe(Effect.provide(location))

          const notices = yield* parentNotices(parent.id, 2)
          yield* llm.push(
            TestLLM.tool("call-nested", SubagentTool.name, {
              agent: "reviewer",
              description: "nested",
              prompt: "go",
              background: false,
            }),
          )
          const launched = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-background-cancel",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "gated review", prompt: "review", background: true },
            },
          })
          const childID = outputSessionID(launched.metadata)
          const status = SubagentJob.status(childID).pipe(Effect.provide(location))
          expect(
            yield* status.pipe(
              Effect.repeat({
                schedule: Schedule.spaced("5 millis"),
                until: (state) => state === "waiting_permission",
              }),
              Effect.timeout("3 seconds"),
            ),
          ).toBe("waiting_permission")

          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "call-cancel",
                name: SubagentTool.cancelName,
                input: { sessionID: childID },
              },
            }),
          ).toMatchObject({ status: "completed", output: { sessionID: childID, state: "cancelled" } })
          yield* sessions.wait(childID)
          expect(yield* status).toBe("cancelled")
          expect((yield* sessions.get(childID)).outcome).toBe("interrupted")

          // The parent gets exactly one cancellation notice before later work on the child.
          yield* llm.serve(replyTo("one more thing", "direct follow-up reply"))
          yield* sessions.prompt({ sessionID: childID, text: "one more thing" })
          expect(yield* Fiber.join(notices)).toMatchObject([
            {
              payload: {
                text: expect.stringContaining('state="cancelled"'),
                metadata: { childID, state: "cancelled" },
              },
            },
            { payload: { text: expect.stringContaining("direct follow-up reply"), metadata: { childID } } },
          ])
        }),
      ),
    ),
  )

  it.live("cancels only children of the calling session", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location })
          const other = yield* sessions.create({ location })
          const unrelated = yield* sessions.create({ parentID: other.id, title: "other" })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const cancel = (sessionID: string, id: string) =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: { type: "tool-call" as const, id, name: SubagentTool.cancelName, input: { sessionID } },
            })

          expect(yield* cancel(unrelated.id, "call-cancel-unrelated")).toEqual({
            status: "error",
            error: { type: "tool.execution", message: `Session ${unrelated.id} is not a child of the current session` },
          })
          const missing = Session.ID.create()
          expect(yield* cancel(missing, "call-cancel-missing")).toEqual({
            status: "error",
            error: { type: "tool.execution", message: `Subagent session not found: ${missing}` },
          })
        }),
      ),
    ),
  )

  followIt.live("returns the result of a successor turn started while the joined turn settled", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({
            location: Location.Ref.make({ directory: AbsolutePath.make(dir.path) }),
            model: parentModel,
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const settled = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-successor",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "review", prompt: "review", background: false },
            },
          })
          expect(settled.content).toEqual([{ type: "text", text: completedOutput(outputSessionID(settled.metadata)) }])
        }),
      ),
    ),
  )

  productionIt.live("registers globally while resolving agents from the caller location", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const session = yield* Session.Service
          const parent = yield* session.create({ location })
          yield* withSubagent(parent.location)

          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          expect((yield* registry.snapshot()).definitions.map((tool) => tool.name)).toContain(SubagentTool.name)
          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "call-primary",
                name: SubagentTool.name,
                input: { agent: "primary", description: "primary", prompt: "should fail", background: false },
              },
            }),
          ).toEqual({
            status: "error",
            error: { type: "tool.execution", message: "Agent primary cannot run as a subagent" },
          })
        }),
      ),
    ),
  )

  productionIt.live("hides subagent tools from agents that deny subagents", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          yield* withSubagent(location)
          const locations = yield* LocationServiceMap.Service
          const names = (id: string) =>
            Effect.gen(function* () {
              const agent = yield* Agent.Service.use((agents) => agents.get(Agent.ID.make(id)))
              const registry = yield* Tool.Service
              return (yield* registry.snapshot(agent?.permissions)).definitions.map((tool) => tool.name)
            }).pipe(Effect.provide(locations.get(location)))

          yield* Agent.Service.use((agents) =>
            agents.transform((editor) =>
              editor.update(Agent.ID.make("leaf"), (agent) => {
                agent.mode = "subagent"
                agent.permissions.push({ action: "subagent", resource: "*", effect: "deny" })
              }),
            ),
          ).pipe(Effect.provide(locations.get(location)))
          const leaf = yield* names("leaf")
          expect(leaf).not.toContain(SubagentTool.name)
          expect(leaf).not.toContain(SubagentTool.cancelName)
          expect(leaf).not.toContain(SubagentTool.resumeName)
          const build = yield* names("build")
          expect(build).toContain(SubagentTool.name)
          expect(build).toContain(SubagentTool.cancelName)
          expect(build).toContain(SubagentTool.resumeName)
        }),
      ),
    ),
  )

  it.live("prevents subagents beyond the default depth", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const root = yield* sessions.create({ location })
          const first = yield* sessions.create({ parentID: root.id, title: "first" })
          const second = yield* sessions.create({ parentID: first.id, title: "second" })
          const parent = yield* sessions.create({ parentID: second.id, title: "parent" })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "call-nested-subagent",
                name: SubagentTool.name,
                input: { agent: "reviewer", description: "nested", prompt: "should fail", background: false },
              },
            }),
          ).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: expect.stringContaining("Subagent depth limit reached (3)"),
            },
          })
          expect((yield* sessions.list({ parentID: parent.id })).data).toHaveLength(0)
        }),
      ),
    ),
  )

  it.live("allows nested subagents up to the configured depth", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(path.join(dir.path, "plasma.json"), JSON.stringify({ experimental: { subagent_depth: 2 } })),
          )
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const root = yield* sessions.create({ location })
          const parent = yield* sessions.create({ parentID: root.id, title: "parent", model: parentModel })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const settled = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-configured-nested-subagent",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "nested", prompt: "should run", background: false },
            },
          })

          expect(settled).toMatchObject({
            status: "completed",
            metadata: { status: "completed" },
            content: [{ type: "text", text: expect.stringContaining(childText) }],
          })
          expect(settled.metadata).toEqual({
            sessionID: outputSessionID(settled.metadata),
            taskID: expect.any(String),
            status: "completed",
          })
          expect((yield* sessions.get(outputSessionID(settled.metadata))).parentID).toBe(parent.id)
        }),
      ),
    ),
  )

  it.live("runs a foreground child session and returns the final assistant text", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location, model: parentModel })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const progress: Tool.Metadata[] = []

          const settled = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            progress: (update) => Effect.sync(() => progress.push(update)),
            call: {
              type: "tool-call",
              id: "call-subagent",
              name: SubagentTool.name,
              input: {
                agent: "reviewer",
                description: "review",
                prompt: "review this",
                background: false,
                model: "",
                sessionID: "",
              },
            },
          })

          const child = yield* sessions.get(outputSessionID(settled.metadata))
          expect(settled.content).toEqual([{ type: "text", text: completedOutput(child.id) }])
          expect(settled).toMatchObject({
            status: "completed",
            metadata: { status: "completed" },
            content: [{ type: "text", text: expect.stringContaining(childText) }],
          })
          expect(settled.metadata).toEqual({ sessionID: child.id, taskID: expect.any(String), status: "completed" })
          expect(progress[0]).toEqual({ sessionID: child.id, status: "running" })
          expect(child).toMatchObject({
            parentID: parent.id,
            location: parent.location,
            agent: "reviewer",
            model: childModel,
          })
          expect((yield* sessions.inbox(child.id)).find((message) => message.type === "user")?.payload.text).toBe(
            "You are a subagent spawned by another session.\nreview this",
          )

          const fallback = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-subagent-fallback",
              name: SubagentTool.name,
              input: { agent: "fallback", description: "fallback", prompt: "fallback", background: false },
            },
          })
          const fallbackChild = yield* sessions.get(outputSessionID(fallback.metadata))
          expect(fallbackChild).toMatchObject({ parentID: parent.id, model: parentModel })
        }),
      ),
    ),
  )

  it.live("continues an existing child session", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location, model: parentModel })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          const first = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-subagent-first",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "review", prompt: "review this", background: false },
            },
          })
          const childID = outputSessionID(first.metadata)
          const second = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-subagent-second",
              name: SubagentTool.name,
              input: {
                agent: "reviewer",
                description: "follow up",
                prompt: "continue this",
                background: false,
                sessionID: childID,
                model: "",
              },
            },
          })

          expect(outputSessionID(second.metadata)).toBe(childID)
          expect((yield* sessions.list({ parentID: parent.id })).data).toHaveLength(1)
          expect((yield* sessions.get(childID)).title).toBe("review")
          expect(
            (yield* sessions.inbox(childID)).flatMap((message) =>
              message.type === "user" ? [message.payload.text] : [],
            ),
          ).toEqual(["You are a subagent spawned by another session.\nreview this", "continue this"])
          expect(second.content).toEqual([{ type: "text", text: completedOutput(childID) }])
        }),
      ),
    ),
  )

  it.live("steers a running child session in the background", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location, model: parentModel })
          const child = yield* sessions.create({
            parentID: parent.id,
            title: "review",
            agent: Agent.ID.make("reviewer"),
            model: childModel,
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const jobs = yield* Job.Service
          yield* jobs.start({ id: child.id, type: SubagentTool.name, run: Effect.never })

          const result = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-running-subagent",
              name: SubagentTool.name,
              input: {
                agent: "reviewer",
                description: "follow up",
                prompt: "continue while running",
                sessionID: child.id,
                background: true,
              },
            },
          })

          expect(result).toMatchObject({
            status: "completed",
            metadata: { sessionID: child.id, status: "running" },
          })
          expect((yield* sessions.inbox(child.id)).find((message) => message.type === "user")?.payload.text).toBe(
            "continue while running",
          )
          expect((yield* jobs.get(child.id))?.status).toBe("running")
          yield* jobs.cancel(child.id)
        }),
      ),
    ),
  )

  it.live("rejects unrelated children and switches agents on continuation", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location, model: parentModel })
          const otherParent = yield* sessions.create({ location, model: parentModel })
          const unrelated = yield* sessions.create({
            parentID: otherParent.id,
            title: "other review",
            agent: Agent.ID.make("reviewer"),
          })
          const switched = yield* sessions.create({
            parentID: parent.id,
            title: "fallback review",
            agent: Agent.ID.make("fallback"),
            model: parentModel,
          })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const call = (sessionID: Session.ID, id: string, agent = "reviewer") =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call" as const,
                id,
                name: SubagentTool.name,
                input: { agent, description: "follow up", prompt: "continue", background: false, sessionID },
              },
            })

          const missing = Session.ID.create()
          expect(yield* call(missing, "call-missing-child")).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: `Subagent session not found: ${missing}`,
            },
          })
          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "call-malformed-child-id",
                name: SubagentTool.name,
                input: {
                  agent: "reviewer",
                  description: "follow up",
                  prompt: "continue",
                  background: false,
                  sessionID: "placeholder",
                },
              },
            }),
          ).toMatchObject({
            status: "error",
            error: {
              message: expect.stringContaining('sessionID: Expected a string starting with "pl_", "sc_" or "ses"'),
            },
          })
          expect(yield* call(parent.id, "call-parent-id")).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: `Session ${parent.id} is not a child of the current session`,
            },
          })
          expect(yield* call(unrelated.id, "call-unrelated-child")).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: `Session ${unrelated.id} is not a child of the current session`,
            },
          })
          expect(yield* call(switched.id, "call-switched-child")).toMatchObject({
            status: "completed",
            metadata: { sessionID: switched.id, status: "completed" },
          })
          expect(yield* sessions.get(switched.id)).toMatchObject({
            agent: "reviewer",
            model: childModel,
          })
          // Switching to an agent without a configured model keeps the child's current model.
          expect(yield* call(switched.id, "call-modelless-switch", "fallback")).toMatchObject({
            status: "completed",
            metadata: { sessionID: switched.id, status: "completed" },
          })
          expect(yield* sessions.get(switched.id)).toMatchObject({
            agent: "fallback",
            model: childModel,
          })
        }),
      ),
    ),
  )

  it.live("runs the child on an explicitly requested model", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location, model: parentModel })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const call = (id: string, input: Record<string, unknown>) =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call" as const,
                id,
                name: SubagentTool.name,
                input: { agent: "reviewer", description: "review", prompt: "review this", background: false, ...input },
              },
            })

          // The requested model beats the agent's configured model.
          const spawned = yield* call("call-override", { model: "test/override#fast", sessionID: "" })
          expect(spawned).toMatchObject({ status: "completed", metadata: { status: "completed" } })
          const child = yield* sessions.get(outputSessionID(spawned.metadata))
          expect(child).toMatchObject({ agent: "reviewer", model: overrideModel })

          // Continuing with a model switches the existing child even when the agent is unchanged.
          const continued = yield* call("call-override-continue", { sessionID: child.id, model: "test/override" })
          expect(continued).toMatchObject({ status: "completed", metadata: { sessionID: child.id } })
          expect((yield* sessions.get(child.id)).model).toEqual({
            id: overrideModel.id,
            providerID: overrideModel.providerID,
            variant: Model.VariantID.make("default"),
          })

          const failures = [
            [
              "not-a-ref",
              'Invalid model "not-a-ref". Use a model tier (fast, standard, strong), "providerID/modelID", or "providerID/modelID#variant".',
            ],
            ["test/missing", 'Model "test/missing" is not available. Use the models tool to see what is available.'],
            ["test/override#slow", 'Variant "slow" is not available for "test/override". Available: fast.'],
            ["test/plain#high", 'Model "test/plain" has no variants. Omit the variant.'],
          ] as const
          for (const [model, message] of failures) {
            expect(yield* call(`call-${model}`, { model })).toEqual({
              status: "error",
              error: { type: "tool.execution", message },
            })
          }
        }),
      ),
    ),
  )

  it.live("runs the child on a configured model tier", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          yield* Effect.promise(() =>
            Bun.write(
              path.join(dir.path, "plasma.json"),
              JSON.stringify({ model_tiers: { fast: "test/override#fast", strong: "test/missing" } }),
            ),
          )
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location, model: parentModel })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const call = (id: string, model: string) =>
            executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call" as const,
                id,
                name: SubagentTool.name,
                input: { agent: "reviewer", description: "review", prompt: "review this", background: false, model },
              },
            })

          // The tier wins over the agent's configured model, like an explicit model does.
          const spawned = yield* call("call-tier", "fast")
          expect(spawned).toMatchObject({ status: "completed", metadata: { status: "completed" } })
          expect(yield* sessions.get(outputSessionID(spawned.metadata))).toMatchObject({
            agent: "reviewer",
            model: overrideModel,
          })
          expect(yield* call("call-unconfigured-tier", "standard")).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message:
                'Model tier "standard" is not configured. Set model_tiers.standard in the config, or omit the model to use the agent\'s model.',
            },
          })
          expect(yield* call("call-unavailable-tier", "strong")).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: 'Model "test/missing" is not available. Use the models tool to see what is available.',
            },
          })
        }),
      ),
    ),
  )

  it.live("returns child runner failures as tool errors", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))

          expect(
            yield* executeTool(registry, {
              sessionID: parent.id,
              ...toolIdentity,
              call: {
                type: "tool-call",
                id: "call-subagent-failure",
                name: SubagentTool.name,
                input: { agent: "reviewer", description: "fail review", prompt: "please fail", background: false },
              },
            }),
          ).toEqual({
            status: "error",
            error: {
              type: "tool.execution",
              message: expect.stringContaining("No model is available for session"),
            },
          })
        }),
      ),
    ),
  )

  it.live("notifies once when background work completes", () =>
    Effect.acquireRelease(
      Effect.promise(() => tmpdir()),
      (dir) => Effect.promise(() => dir[Symbol.asyncDispose]()),
    ).pipe(
      Effect.flatMap((dir) =>
        Effect.gen(function* () {
          const location = Location.Ref.make({ directory: AbsolutePath.make(dir.path) })
          const sessions = yield* Session.Service
          const parent = yield* sessions.create({ location })
          yield* withSubagent(parent.location)
          const locations = yield* LocationServiceMap.Service
          const registry = yield* Tool.Service.pipe(Effect.provide(locations.get(parent.location)))
          const bus = yield* Bus.Service
          const admitted = yield* bus.subscribe(SessionEvent.InboxEnqueued).pipe(
            Stream.filter((event) => event.data.sessionID === parent.id && event.data.item.type === "synthetic"),
            Stream.take(1),
            Stream.runCollect,
            Effect.forkScoped({ startImmediately: true }),
          )

          const settled = yield* executeTool(registry, {
            sessionID: parent.id,
            ...toolIdentity,
            call: {
              type: "tool-call",
              id: "call-background-subagent",
              name: SubagentTool.name,
              input: { agent: "reviewer", description: "background review", prompt: "review", background: true },
            },
          })
          const childID = outputSessionID(settled.metadata)
          expect(settled.metadata).toMatchObject({
            status: "running",
          })
          expect(settled.metadata).toEqual({ sessionID: childID, taskID: expect.any(String), status: "running" })
          expect(settled.content).toEqual([{ type: "text", text: expect.stringContaining(`sessionID: ${childID}`) }])

          const admission = Array.from(yield* Fiber.join(admitted))[0]
          expect(admission?.data.item.type).toBe("synthetic")
          if (admission?.data.item.type !== "synthetic") return yield* Effect.die("Expected synthetic inbox item")
          expect(admission?.data.item.payload.text).toMatch(
            new RegExp(`<subagent sessionID="${childID}" taskID="tsk_\\w+" state="completed"`),
          )
          expect(admission?.data.item.payload).toMatchObject({
            description: "background review",
            metadata: {
              source: "subagent",
              childID,
              agent: "reviewer",
              state: "completed",
            },
          })
          const database = yield* Database.Service
          yield* SessionInbox.promote(database.db, bus, parent.id, "steer")
          const synthetic = (yield* sessions.context(parent.id)).filter((message) => message.type === "synthetic")
          expect(synthetic).toHaveLength(1)
          expect(synthetic[0]?.text).toMatch(
            new RegExp(`<subagent sessionID="${childID}" taskID="tsk_\\w+" state="completed"`),
          )
          expect(synthetic[0]?.text).toContain(childText)
        }),
      ),
    ),
  )
})

describe("SubagentJob.state", () => {
  test("derives task state from the job, the child's execution, and pending asks", () => {
    const cases = [
      [{ active: false, waiting: false }, "queued"],
      [{ job: { status: "running" }, active: false, waiting: false }, "queued"],
      [{ job: { status: "running" }, active: true, waiting: false }, "running"],
      [{ job: { status: "running" }, active: true, waiting: true }, "waiting_permission"],
      [{ job: { status: "completed" }, active: true, waiting: false }, "completed"],
      [{ job: { status: "error" }, active: false, waiting: false }, "failed"],
      [{ job: { status: "cancelled" }, active: true, waiting: true }, "cancelled"],
      [{ job: { status: "timed_out" }, active: false, waiting: false }, "timed_out"],
      [{ active: true, waiting: false }, "running"],
      [{ active: false, waiting: false, outcome: "succeeded" }, "completed"],
      [{ active: false, waiting: false, outcome: "failed" }, "failed"],
      [{ active: false, waiting: false, outcome: "interrupted" }, "cancelled"],
    ] as const
    for (const [input, state] of cases) expect(SubagentJob.state(input)).toBe(state)
  })
})
