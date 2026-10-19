import { expect } from "bun:test"
import { LanguageModel, ToolDefinition } from "@supercode/ai"
import { OpenAIChat } from "@supercode/ai/protocols"
import { Agent } from "@supercode/core/agent"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { EventTable } from "@supercode/core/event/sql"
import { InstructionDiscovery } from "@supercode/core/instruction-discovery"
import { Instructions } from "@supercode/core/instructions/index"
import { InstructionBuiltIns } from "@supercode/core/instructions/builtins"
import { Location } from "@supercode/core/location"
import { Mcp } from "@supercode/core/mcp/index"
import { McpInstructions } from "@supercode/core/mcp/instructions"
import { ID } from "@supercode/core/model"
import { Plugin } from "@supercode/core/plugin"
import { PluginHooks } from "@supercode/core/plugin/hooks"
import { PluginSupervisor } from "@supercode/core/plugin/supervisor"
import { Project } from "@supercode/core/project"
import { Provider } from "@supercode/core/provider"
import { ReferenceInstructions } from "@supercode/core/reference/instructions"
import { AbsolutePath } from "@supercode/core/schema"
import { SessionContext } from "@supercode/core/session/context"
import { SessionContextBreakdown } from "@supercode/core/session/context-breakdown"
import { SessionEvent } from "@supercode/core/session/event"
import { InstructionState } from "@supercode/core/session/instruction-state"
import { SessionMessage } from "@supercode/core/session/message"
import { SessionProjector } from "@supercode/core/session/projector"
import { SessionRunnerModel } from "@supercode/core/session/runner/model"
import { SessionSchema } from "@supercode/core/session/schema"
import { InstructionStateTable, SessionTable } from "@supercode/core/session/sql"
import { SessionStore } from "@supercode/core/session/store"
import { SkillInstructions } from "@supercode/core/skill/instructions"
import { Tool } from "@supercode/core/tool"
import { Money } from "@supercode/schema/money"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { asc, eq } from "drizzle-orm"
import { Effect, Layer, Schema } from "effect"
import { testEffect } from "./lib/effect"

const sessionID = SessionSchema.ID.make("ses_breakdown_test")
const modelRef = { id: ID.make("breakdown-model"), providerID: Provider.ID.make("test") }
const model = LanguageModel.make({ id: "breakdown-model", provider: "test", route: OpenAIChat.route })
let projectInstructions = "Project rule. ".repeat(40)

const source = (key: string, read: () => string) =>
  Instructions.make({
    key: Instructions.Key.make(key),
    codec: Schema.toCodecJson(Schema.String),
    read: Effect.sync(read),
    render: { initial: String, changed: (_previous, current) => current },
  })

const it = testEffect(
  AppNodeBuilder.build(
    LayerNode.group([
      Database.node,
      Bus.node,
      Project.node,
      SessionProjector.node,
      SessionStore.node,
      Agent.node,
      InstructionBuiltIns.node,
      SessionContext.node,
      PluginHooks.node,
      Mcp.node,
    ]),
    [
      Bus.node.replace(Bus.configured({ persist: true })),
      SessionRunnerModel.node.replace(
        Layer.mock(SessionRunnerModel.Service)({
          resolve: () =>
            Effect.succeed(
              SessionRunnerModel.resolved(model, {
                capabilities: { tools: true, input: ["text"], output: ["text"] },
                cost: [],
                limit: { context: 200_000, input: 150_000, output: 32_000 },
              }),
            ),
        }),
      ),
      InstructionBuiltIns.node.replace(
        Layer.mock(InstructionBuiltIns.Service, {
          load: () => Effect.succeed(source("core/environment", () => "<env>working directory</env>")),
          session: (sessionID) => Effect.succeed(source("core/session", () => `Session ID: ${sessionID}`)),
        }),
      ),
      InstructionDiscovery.node.replace(
        Layer.mock(InstructionDiscovery.Service, {
          project: true,
          global: true,
          load: () => Effect.succeed(source("core/instructions", () => projectInstructions)),
        }),
      ),
      SkillInstructions.node.replace(
        Layer.mock(SkillInstructions.Service, {
          load: () => Effect.succeed(source("core/skill-guidance", () => "Skill: review. ".repeat(10))),
        }),
      ),
      ReferenceInstructions.node.replace(
        Layer.mock(ReferenceInstructions.Service, {
          load: () => Effect.succeed(source("core/reference-guidance", () => "Reference guidance. ".repeat(10))),
        }),
      ),
      McpInstructions.node.replace(
        Layer.mock(McpInstructions.Service, { load: () => Effect.succeed(Instructions.empty) }),
      ),
      Mcp.node.replace(
        Layer.mock(Mcp.Service, {
          servers: () =>
            Effect.succeed([
              { name: "docs", status: { status: "connected" } },
              { name: "broken", status: { status: "failed", error: "spawn ENOENT" } },
              { name: "off", status: { status: "disabled" } },
            ]),
          tools: () =>
            Effect.succeed([
              {
                server: Mcp.ServerName.make("docs"),
                name: "search",
                description: "Search",
                inputSchema: { type: "object" },
              } satisfies Mcp.Tool,
            ]),
        }),
      ),
      Tool.node.replace(
        Layer.mock(Tool.Service, {
          snapshot: () =>
            Effect.succeed({
              definitions: [
                ToolDefinition.make({ name: "read", description: "Read a file", inputSchema: { type: "object" } }),
                ToolDefinition.make({
                  name: "docs_search",
                  description: "Search the documentation index. ".repeat(20),
                  inputSchema: { type: "object" },
                }),
              ],
              execute: () => Effect.die(new Error("unused")),
            }),
          transform: () => Effect.die(new Error("unused")),
        }),
      ),
      PluginSupervisor.node.replace(Layer.empty),
      Plugin.node.replace(Layer.mock(Plugin.Service, { awaitActivation: Effect.void })),
      Location.node.replace(Location.boundNode({ directory: AbsolutePath.make("/project") })),
    ],
  ),
)

const setup = Effect.gen(function* () {
  const { db } = yield* Database.Service
  const bus = yield* Bus.Service
  const agents = yield* Agent.Service
  const projects = yield* Project.Service
  const context = yield* SessionContext.Service
  yield* agents.transform((editor) =>
    editor.update(Agent.ID.make("build"), (agent) => {
      agent.mode = "primary"
    }),
  )
  yield* db
    .insert(SessionTable)
    .values({
      id: sessionID,
      project_id: (yield* projects.resolve(AbsolutePath.make("/project"))).id,
      slug: "breakdown-test",
      directory: "/project",
      title: "Breakdown test",
      version: "test",
      agent: Agent.ID.make("build"),
    })
    .run()
    .pipe(Effect.orDie)
  yield* InstructionState.prepare(db, bus, (yield* context.select(sessionID)).instructions, sessionID)
  return { db, bus }
})

const deliver = (bus: Bus.Interface, text: string) =>
  Effect.gen(function* () {
    const inboxID = SessionMessage.ID.create()
    yield* bus.publish(SessionEvent.InboxEnqueued, {
      sessionID,
      inboxID,
      item: { type: "user", payload: { text }, delivery: "steer" },
    })
    yield* bus.publish(SessionEvent.InboxDelivered, { sessionID, inboxID })
  })

const step = (bus: Bus.Interface, input: { text: string; output?: string; input: number }) =>
  Effect.gen(function* () {
    const assistantMessageID = SessionMessage.ID.create()
    yield* bus.publish(SessionEvent.Step.Started, {
      sessionID,
      assistantMessageID,
      agent: Agent.ID.make("build"),
      model: modelRef,
      started: 0,
    })
    yield* bus.publish(SessionEvent.Text.Started, { sessionID, assistantMessageID, ordinal: 0 })
    yield* bus.publish(SessionEvent.Text.Ended, { sessionID, assistantMessageID, ordinal: 0, text: input.text })
    if (input.output !== undefined) {
      yield* bus.publish(SessionEvent.Tool.Input.Started, { sessionID, assistantMessageID, id: "call", name: "read" })
      yield* bus.publish(SessionEvent.Tool.Input.Ended, { sessionID, assistantMessageID, id: "call", text: "{}" })
      yield* bus.publish(SessionEvent.Tool.Called, {
        sessionID,
        assistantMessageID,
        id: "call",
        input: { path: "README.md" },
        executed: false,
      })
      yield* bus.publish(SessionEvent.Tool.Success, {
        sessionID,
        assistantMessageID,
        id: "call",
        content: [{ type: "text", text: input.output }],
        executed: false,
      })
    }
    yield* bus.publish(SessionEvent.Step.Ended, {
      sessionID,
      assistantMessageID,
      finish: input.output === undefined ? "stop" : "tool-calls",
      cost: Money.USD.zero,
      tokens: { input: input.input, output: 50, reasoning: 0, cache: { read: 0, write: 0 } },
    })
  })

const events = (db: Database.Interface["db"]) =>
  db
    .select({ type: EventTable.type })
    .from(EventTable)
    .where(eq(EventTable.aggregate_id, sessionID))
    .orderBy(asc(EventTable.seq))
    .all()
    .pipe(Effect.orDie)

const tokens = (breakdown: Effect.Success<ReturnType<typeof SessionContextBreakdown.inspect>>, category: string) =>
  breakdown.categories.find((item) => item.category === category)?.tokens ?? 0

it.effect("breaks the next request down by category, scaled to measured usage, without writing", () =>
  Effect.gen(function* () {
    projectInstructions = "Project rule. ".repeat(40)
    const { db, bus } = yield* setup
    yield* deliver(bus, "Please read the README and explain it.")
    yield* step(bus, { text: "Reading it.", output: "README contents line. ".repeat(200), input: 4_000 })
    projectInstructions = "Changed project rule. ".repeat(40)
    const before = yield* events(db)
    const instructionState = yield* db.select().from(InstructionStateTable).all().pipe(Effect.orDie)

    const breakdown = yield* SessionContextBreakdown.inspect(sessionID)

    expect(yield* events(db)).toEqual(before)
    expect(yield* db.select().from(InstructionStateTable).all().pipe(Effect.orDie)).toEqual(instructionState)
    expect(breakdown.model).toEqual(modelRef)
    expect(breakdown.limit).toEqual({ context: 200_000, input: 150_000 })
    expect(breakdown.measured).toBe(4_050)
    expect(breakdown.estimated).toBe(true)
    expect(breakdown.total).toBeGreaterThan(4_050)
    expect(breakdown.compaction).toBeUndefined()
    expect(breakdown.categories.map((item) => item.category)).toEqual([
      "system",
      "instructions",
      "skills",
      "conversation",
      "tool_results",
      "tools",
      "mcp",
    ])
    const sum = breakdown.categories.reduce((total, item) => total + item.tokens, 0)
    expect(Math.abs(sum - breakdown.total)).toBeLessThanOrEqual(breakdown.categories.length)
    // The large tool output outweighs everything else, and the MCP tool's long description outweighs the built-in one.
    expect(tokens(breakdown, "tool_results")).toBeGreaterThan(tokens(breakdown, "conversation"))
    expect(tokens(breakdown, "mcp")).toBeGreaterThan(tokens(breakdown, "tools"))
    // The pending instruction change counts with instructions, next to the baseline it will update.
    expect(tokens(breakdown, "instructions")).toBeGreaterThan(tokens(breakdown, "skills"))
  }),
)

it.effect("lists each entry with its provenance and the servers left out", () =>
  Effect.gen(function* () {
    projectInstructions = "Project rule. ".repeat(40)
    const { bus } = yield* setup
    yield* deliver(bus, "Please read the README.")

    const breakdown = yield* SessionContextBreakdown.inspect(sessionID)

    const find = (label: string) => breakdown.items.find((item) => item.label === label)
    expect(find("docs_search")).toMatchObject({ category: "mcp", source: "docs" })
    expect(find("read")).toMatchObject({ category: "tools" })
    expect(find("read")?.source).toBeUndefined()
    expect(find("core/instructions")).toMatchObject({ category: "instructions" })
    expect(find("user")).toMatchObject({ category: "conversation" })
    expect(breakdown.items.map((item) => item.tokens)).toEqual(
      breakdown.items.map((item) => item.tokens).toSorted((a, b) => b - a),
    )
    for (const category of breakdown.categories) {
      const sum = breakdown.items
        .filter((item) => item.category === category.category)
        .reduce((total, item) => total + item.tokens, 0)
      expect(Math.abs(sum - category.tokens)).toBeLessThanOrEqual(breakdown.items.length)
    }
    expect(breakdown.omitted).toEqual([
      { server: "broken", status: "failed", error: "spawn ENOENT" },
      { server: "off", status: "disabled" },
    ])
  }),
)

it.effect("starts at the latest compaction and reports it", () =>
  Effect.gen(function* () {
    projectInstructions = "Project rule. ".repeat(40)
    const { bus } = yield* setup
    yield* deliver(bus, "Old question")
    yield* step(bus, { text: "Old answer", input: 2_000 })
    yield* bus.publish(SessionEvent.Compaction.Started, { sessionID, reason: "auto", recent: "" })
    yield* bus.publish(SessionEvent.Compaction.Ended, {
      sessionID,
      reason: "auto",
      text: "Summary of earlier work. ".repeat(30),
      recent: "",
    })
    yield* deliver(bus, "New question")

    const breakdown = yield* SessionContextBreakdown.inspect(sessionID)

    expect(breakdown.compaction).toMatchObject({ reason: "auto" })
    expect(tokens(breakdown, "compaction")).toBeGreaterThan(0)
    expect(breakdown.measured).toBeUndefined()
    expect(breakdown.estimated).toBe(true)
  }),
)
