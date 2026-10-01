import { describe, expect, test } from "bun:test"
import { Deferred, Effect, Fiber, Layer, Schedule, Schema, Stream } from "effect"
import { LanguageModel } from "@supercode/ai"
import { OpenAIChat } from "@supercode/ai/protocols"
import { TestLLM } from "@supercode/ai/testing"
import path from "path"
import { Money } from "@supercode/schema/money"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNodePlatform } from "@supercode/core/effect/app-node-platform"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { makeGlobalNode, makeLocationNode } from "@supercode/util/effect/app-node"
import { Database } from "@supercode/core/database/database"
import { Bus } from "@supercode/core/bus"
import { Config } from "@supercode/core/config"
import { Location } from "@supercode/core/location"
import { Model } from "@supercode/core/model"
import { Provider } from "@supercode/core/provider"
import { AbsolutePath } from "@supercode/core/schema"
import { Agent } from "@supercode/core/agent"
import { Job } from "@supercode/core/job"
import { KV } from "@supercode/core/kv"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Session } from "@supercode/core/session"
import { SessionEvent } from "@supercode/core/session/event"
import { SessionExecution } from "@supercode/core/session/execution"
import { SessionRestart } from "@supercode/core/session/execution/restart"
import { SessionInbox } from "@supercode/core/session/inbox"
import { SessionMessage } from "@supercode/core/session/message"
import { SessionRunnerModel } from "@supercode/core/session/runner/model"
import { SessionStore } from "@supercode/core/session/store"
import { Plugin } from "@supercode/core/plugin"
import { PluginHooks } from "@supercode/core/plugin/hooks"
import { PluginSupervisor } from "@supercode/core/plugin/supervisor"
import { Permission } from "@supercode/core/permission"
import { SubagentJob } from "@supercode/core/session/subagent-job"
import { SubagentTool } from "@supercode/core/tool/plugin/subagent"
import { Tool } from "@supercode/core/tool"
import { tmpdir } from "./fixture/tmpdir"
import { tempGlobalLayer } from "./fixture/global"
import { TaskRunner } from "@supercode/core/task/runner"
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
const completionIt = testEffect(
  Layer.merge(
    completionLLM,
    AppNodeBuilder.build(LayerNode.group([nodes, SessionRestart.node, KV.node]), [
      Global.node.replace(tempGlobalLayer),
      offlineModels,
      PluginSupervisor.node.replace(subagentPluginSupervisor),
      LayerNodePlatform.llmClient.replace(completionLLM),
      SessionRunnerModel.node.replace(
        Layer.succeed(SessionRunnerModel.Service, {
          resolve: () =>
            Effect.succeed(
              SessionRunnerModel.resolved(
                LanguageModel.make({ id: "child", provider: "test", route: OpenAIChat.route }),
                {
                  capabilities: { tools: true, input: ["text"], output: ["text"] },
                  cost: [],
                  limit: { context: 200_000, output: 32_000 },
                },
              ),
            ),
        }),
      ),
    ]),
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
              input: { agent: "reviewer", description: "review", prompt: "review" },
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
              input: { agent: "reviewer", description: "review", prompt: "review" },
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
              input: { agent: "reviewer", description: "slow review", prompt: "review" },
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
              path.join(dir.path, "supercode.json"),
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
            Bun.write(path.join(dir.path, "supercode.json"), JSON.stringify({ experimental: { subagent_timeout: 50 } })),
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
            Bun.write(path.join(dir.path, "supercode.json"), JSON.stringify({ experimental: { subagent_depth: 2 } })),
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
            TestLLM.tool("call-nested", SubagentTool.name, { agent: "reviewer", description: "nested", prompt: "go" }),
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
              input: { agent: "reviewer", description: "review", prompt: "review" },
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
                input: { agent: "primary", description: "primary", prompt: "should fail" },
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

          const general = yield* names("general")
          expect(general).not.toContain(SubagentTool.name)
          expect(general).not.toContain(SubagentTool.cancelName)
          const build = yield* names("build")
          expect(build).toContain(SubagentTool.name)
          expect(build).toContain(SubagentTool.cancelName)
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
                input: { agent: "reviewer", description: "nested", prompt: "should fail" },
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
            Bun.write(path.join(dir.path, "supercode.json"), JSON.stringify({ experimental: { subagent_depth: 2 } })),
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
              input: { agent: "reviewer", description: "nested", prompt: "should run" },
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
              input: { agent: "reviewer", description: "review", prompt: "review this", model: "", sessionID: "" },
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
              input: { agent: "fallback", description: "fallback", prompt: "fallback" },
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
              input: { agent: "reviewer", description: "review", prompt: "review this" },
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
                input: { agent, description: "follow up", prompt: "continue", sessionID },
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
                input: { agent: "reviewer", description: "follow up", prompt: "continue", sessionID: "placeholder" },
              },
            }),
          ).toMatchObject({
            status: "error",
            error: { message: expect.stringContaining('sessionID: Expected a string starting with "sc_" or "ses"') },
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
                input: { agent: "reviewer", description: "review", prompt: "review this", ...input },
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
              path.join(dir.path, "supercode.json"),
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
                input: { agent: "reviewer", description: "review", prompt: "review this", model },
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
                input: { agent: "reviewer", description: "fail review", prompt: "please fail" },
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
          expect(admission?.data.item.payload.text).toMatch(new RegExp(`<subagent sessionID="${childID}" taskID="tsk_\\w+" state="completed"`))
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
          expect(synthetic[0]?.text).toMatch(new RegExp(`<subagent sessionID="${childID}" taskID="tsk_\\w+" state="completed"`))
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
