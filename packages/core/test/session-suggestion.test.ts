import { beforeEach, expect } from "bun:test"
import { AIError, LLMClient, LLMEvent, LanguageModel, type LLMRequest } from "@supercode/ai"
import { OpenAIChat } from "@supercode/ai/protocols"
import { Agent } from "@supercode/core/agent"
import { AgentSettings } from "@supercode/core/agent-settings"
import { Bus } from "@supercode/core/bus"
import { Config } from "@supercode/core/config"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { llmClient } from "@supercode/core/effect/app-node-platform"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Location } from "@supercode/core/location"
import { Model } from "@supercode/core/model"
import { PluginHooks } from "@supercode/core/plugin/hooks"
import { PluginSupervisor } from "@supercode/core/plugin/supervisor"
import { Project } from "@supercode/core/project"
import { ProjectTable } from "@supercode/core/project/sql"
import { Provider } from "@supercode/core/provider"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { SessionEvent } from "@supercode/core/session/event"
import { SessionMessage } from "@supercode/core/session/message"
import { SessionProjector } from "@supercode/core/session/projector"
import { SessionRunnerModel } from "@supercode/core/session/runner/model"
import { SessionTable } from "@supercode/core/session/sql"
import { SessionStore } from "@supercode/core/session/store"
import { SessionSuggestion } from "@supercode/core/session/suggestion"
import { Document, Info } from "@supercode/schema/config"
import { Money } from "@supercode/schema/money"
import { Effect, Fiber, Layer, Ref, Stream } from "effect"
import { testEffect } from "./lib/effect"

let requests: LLMRequest[] = []
let selectedSmall: Model.Info | undefined

const model = LanguageModel.make({
  id: "suggestion-model",
  provider: "test",
  route: OpenAIChat.route,
})
const smallModel = LanguageModel.make({
  id: "suggestion-small",
  provider: "test",
  route: OpenAIChat.route,
})
const cost = [
  {
    input: Money.USDPerMillionTokens.make(1),
    output: Money.USDPerMillionTokens.make(2),
    cache: {
      read: Money.USDPerMillionTokens.make(0.1),
      write: Money.USDPerMillionTokens.make(0.5),
    },
  },
]
const successfulSuggestion = () =>
  Stream.make(
    LLMEvent.textDelta({ id: "suggestion", text: '\n"Run the failing test and fix the assertion"\n' }),
    LLMEvent.stepFinish({
      index: 0,
      reason: { normalized: "stop" },
      usage: {
        inputTokens: 15,
        outputTokens: 6,
        nonCachedInputTokens: 10,
        cacheReadInputTokens: 3,
        cacheWriteInputTokens: 2,
        reasoningTokens: 2,
      },
    }),
    LLMEvent.finish({
      reason: { normalized: "stop" },
    }),
  )
let suggestionStream: () => Stream.Stream<LLMEvent, AIError> = successfulSuggestion
const client = Layer.mock(LLMClient.Service)({
  stream: (request: LLMRequest) => {
    requests.push(request)
    return suggestionStream()
  },
  generate: () => Effect.die("unused"),
})
const models = Layer.mock(SessionRunnerModel.Service)({
  resolve: (session) =>
    Effect.succeed(
      SessionRunnerModel.resolved(session.model?.id === "suggestion-small" ? smallModel : model, {
        capabilities: { tools: true, input: ["text", "image"], output: ["text"] },
        cost,
        limit: { context: 200_000, output: 32_000 },
        variant: session.model?.variant,
      }),
    ),
})
const smallModels = Layer.mock(Model.Service, {
  small: () => Effect.succeed(selectedSmall),
})
const fixture = (config: ReturnType<typeof Config.testLayer>) =>
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      SessionProjector.node,
      SessionStore.node,
      Agent.node,
      PluginHooks.node,
      SessionSuggestion.node,
      AgentSettings.node,
      Config.node,
    ]),
    [
      llmClient.replace(client),
      Model.node.replace(smallModels),
      SessionRunnerModel.node.replace(models),
      Location.node.replace(Location.boundNode({ directory: AbsolutePath.make("/project") })),
      PluginSupervisor.node.replace(Layer.empty),
      Config.node.replace(config),
    ],
  )
const it = testEffect(fixture(Config.testLayer()))
const itDisabled = testEffect(
  fixture(Config.testLayer([new Document({ type: "document", info: new Info({ prompt_suggestion: false }) })])),
)

const insertSession = (id: Session.ID, parentID?: Session.ID) =>
  Effect.gen(function* () {
    const { db } = yield* Database.Service
    yield* db
      .insert(ProjectTable)
      .values({ id: Project.ID.global, worktree: AbsolutePath.make("/project"), sandboxes: [] })
      .onConflictDoNothing()
      .run()
      .pipe(Effect.orDie)
    yield* db
      .insert(SessionTable)
      .values({
        id,
        project_id: Project.ID.global,
        parent_id: parentID,
        slug: id,
        directory: "/project",
        version: "test",
      })
      .onConflictDoNothing()
      .run()
      .pipe(Effect.orDie)
  })

const prompt = (sessionID: Session.ID, text: string) =>
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const messageID = SessionMessage.ID.create()
    yield* bus.publish(SessionEvent.InboxEnqueued, {
      sessionID,
      inboxID: messageID,
      item: { type: "user", payload: { text }, delivery: "steer" },
    })
    yield* bus.publish(SessionEvent.InboxDelivered, {
      sessionID,
      inboxID: messageID,
    })
  })

const assistant = (sessionID: Session.ID, text: string) =>
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const assistantMessageID = SessionMessage.ID.create()
    yield* bus.publish(SessionEvent.Step.Started, {
      sessionID,
      assistantMessageID,
      agent: Agent.ID.make("build"),
      model: Model.Ref.make({ id: Model.ID.make("suggestion-model"), providerID: Provider.ID.make("test") }),
      started: 0,
    })
    yield* bus.publish(SessionEvent.Text.Started, { sessionID, assistantMessageID, ordinal: 0 })
    yield* bus.publish(SessionEvent.Text.Ended, { sessionID, assistantMessageID, ordinal: 0, text })
  })

const small = Model.Info.make({
  ...Model.Info.default(Provider.ID.make("test"), Model.ID.make("suggestion-small")),
  family: Model.Family.make("gpt-luna"),
  capabilities: { tools: false, input: ["text"], output: ["text"] },
  variants: [{ id: Model.VariantID.make("low") }, { id: Model.VariantID.make("none") }],
})

beforeEach(() => {
  requests = []
  selectedSmall = undefined
  suggestionStream = successfulSuggestion
})

const enableSuggestionAgent = Effect.gen(function* () {
  const agents = yield* Agent.Service
  yield* agents.transform((editor) => {
    editor.update(Agent.ID.make("title"), (agent) => {
      agent.mode = "primary"
      agent.hidden = true
    })
  })
})

it.effect("publishes a suggestion built from the recent conversation", () =>
  Effect.gen(function* () {
    yield* enableSuggestionAgent
    const sessionID = Session.ID.make("ses_suggestion_generate")
    yield* insertSession(sessionID)
    yield* prompt(sessionID, "Fix the failing build")
    yield* assistant(sessionID, "The build fails because the lockfile is stale.")

    const bus = yield* Bus.Service
    const fiber = yield* bus
      .subscribe([SessionEvent.PromptSuggestion])
      .pipe(Stream.take(1), Stream.runCollect, Effect.forkScoped)
    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(sessionID)

    const events = yield* Fiber.join(fiber)
    expect(events[0]?.data.suggestion).toBe("Run the failing test and fix the assertion")
    expect(requests).toHaveLength(1)
    expect(requests[0]?.tools).toEqual([])
    expect(requests[0]?.system.map((part) => part.text).join(" ")).toContain("next prompt")
    expect(JSON.stringify(requests[0]?.messages)).toContain("Fix the failing build")
    expect(JSON.stringify(requests[0]?.messages)).toContain("lockfile is stale")

    const store = yield* SessionStore.Service
    expect((yield* store.get(sessionID))?.tokens).toEqual({
      input: 10,
      output: 4,
      reasoning: 2,
      cache: { read: 3, write: 2 },
    })
  }),
)

it.effect("uses the small model from the primary provider", () =>
  Effect.gen(function* () {
    selectedSmall = small
    yield* enableSuggestionAgent
    const sessionID = Session.ID.make("ses_suggestion_small_model")
    yield* insertSession(sessionID)
    yield* prompt(sessionID, "Suggest something for the small model")
    yield* assistant(sessionID, "Done.")

    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(sessionID)

    expect(requests.map((request) => String(request.model.id))).toEqual(["suggestion-small"])
  }),
)

it.effect("does not suggest for subagent sessions", () =>
  Effect.gen(function* () {
    yield* enableSuggestionAgent
    const sessionID = Session.ID.make("ses_suggestion_child")
    yield* insertSession(sessionID, Session.ID.make("ses_suggestion_parent"))
    yield* prompt(sessionID, "Do this subtask")
    yield* assistant(sessionID, "Subtask finished.")

    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(sessionID)

    expect(requests).toHaveLength(0)
  }),
)

itDisabled.effect("does not suggest when prompt_suggestion is disabled", () =>
  Effect.gen(function* () {
    yield* enableSuggestionAgent
    const sessionID = Session.ID.make("ses_suggestion_disabled")
    yield* insertSession(sessionID)
    yield* prompt(sessionID, "Do not suggest here")
    yield* assistant(sessionID, "Acknowledged.")

    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(sessionID)

    expect(requests).toHaveLength(0)
  }),
)

it.effect("a session setting disables suggestions for that session only", () =>
  Effect.gen(function* () {
    yield* enableSuggestionAgent
    const off = Session.ID.make("ses_suggestion_session_off")
    const on = Session.ID.make("ses_suggestion_session_on")
    yield* insertSession(off)
    yield* insertSession(on)
    for (const id of [off, on]) {
      yield* prompt(id, "Anything")
      yield* assistant(id, "Done.")
    }
    const settings = yield* AgentSettings.Service
    const rev = (yield* settings.read(off)).revision
    yield* settings.patch(off, { expected: rev, set: { prompt_suggestion: false } })

    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(off)
    expect(requests).toHaveLength(0)
    yield* suggestion.generate(on)
    expect(requests).toHaveLength(1)
  }),
)

it.effect("publishes nothing when the model fails", () =>
  Effect.gen(function* () {
    yield* enableSuggestionAgent
    const sessionID = Session.ID.make("ses_suggestion_failure")
    yield* insertSession(sessionID)
    yield* prompt(sessionID, "Fail the suggestion model")
    yield* assistant(sessionID, "Working on it.")
    suggestionStream = () => Stream.make(LLMEvent.providerError({ message: "Suggestion model unavailable" }))

    const bus = yield* Bus.Service
    const received = yield* Ref.make<ReadonlyArray<unknown>>([])
    yield* bus.subscribe([SessionEvent.PromptSuggestion]).pipe(
      Stream.runForEach((event) => Ref.update(received, (list) => [...list, event])),
      Effect.forkScoped,
    )
    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(sessionID)
    yield* Effect.yieldNow

    expect(requests).toHaveLength(1)
    expect(yield* Ref.get(received)).toEqual([])
  }),
)

it.effect("suggests nothing before the assistant has answered", () =>
  Effect.gen(function* () {
    yield* enableSuggestionAgent
    const sessionID = Session.ID.make("ses_suggestion_no_answer")
    yield* insertSession(sessionID)
    yield* prompt(sessionID, "Only a user message")

    const suggestion = yield* SessionSuggestion.Service
    yield* suggestion.generate(sessionID)

    expect(requests).toHaveLength(0)
  }),
)
