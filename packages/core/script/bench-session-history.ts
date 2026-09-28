// Measures the per-step cost of assembling session history as a session grows.
//
//   bun run script/bench-session-history.ts [--messages 1000] [--steps 20] [--tool-bytes 4000] [--json out.json]
//
// Seeds an in-memory database with alternating user / assistant(tool) messages and
// times SessionHistory.load, which the runner performs before every model step.
import { heapStats } from "bun:jsc"
import { Agent } from "@supercode/schema/agent"
import { Model } from "@supercode/schema/model"
import { Money } from "@supercode/schema/money"
import { Project } from "@supercode/schema/project"
import { Provider } from "@supercode/schema/provider"
import { Session } from "@supercode/schema/session"
import { SessionMessage } from "@supercode/schema/session-message"
import { DateTime, Effect, Schema } from "effect"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { AppNodeBuilder } from "../src/effect/app-node-builder"
import { Database } from "../src/database/database"
import { Bus } from "../src/bus"
import { ProjectTable } from "../src/project/sql"
import { SessionMessageTable, SessionTable } from "../src/session/sql"
import { SessionHistory } from "../src/session/history"
import { AbsolutePath } from "../src/schema"

const args = process.argv.slice(2)
const flag = (name: string, fallback: number) => {
  const index = args.indexOf(`--${name}`)
  return index === -1 ? fallback : Number(args[index + 1])
}
const messages = flag("messages", 1000)
const steps = flag("steps", 20)
const toolBytes = flag("tool-bytes", 4000)
const jsonIndex = args.indexOf("--json")
const jsonPath = jsonIndex === -1 ? undefined : args[jsonIndex + 1]

const encode = Schema.encodeSync(SessionMessage.Info)
const projectID = Project.ID.make("bench-project")
const sessionID = Session.ID.make("ses_bench")
const payload = "x".repeat(toolBytes)

const row = (seq: number): typeof SessionMessageTable.$inferInsert => {
  const created = Date.UTC(2026, 0, 1) + seq * 1000
  const message =
    seq % 2 === 0
      ? SessionMessage.User.make({
          id: SessionMessage.ID.make(`msg_u_${seq}`),
          type: "user",
          text: `prompt ${seq}`,
          time: { created: DateTime.makeUnsafe(created) },
        })
      : SessionMessage.Assistant.make({
          id: SessionMessage.ID.make(`msg_a_${seq}`),
          type: "assistant",
          agent: Agent.ID.make("build"),
          model: { id: Model.ID.make("bench"), providerID: Provider.ID.make("bench") },
          content: [
            SessionMessage.AssistantTool.make({
              type: "tool",
              id: `call_${seq}`,
              name: "read",
              state: SessionMessage.ToolStateCompleted.make({
                status: "completed",
                input: { path: `/tmp/file-${seq}.ts` },
                content: [{ type: "text", text: payload }],
              }),
              time: {
                created: DateTime.makeUnsafe(created),
                ran: DateTime.makeUnsafe(created + 10),
                completed: DateTime.makeUnsafe(created + 20),
              },
            }),
          ],
          cost: Money.USD.make(0),
          tokens: { input: 10, output: 5, reasoning: 0, cache: { read: 0, write: 0 } },
          time: { created: DateTime.makeUnsafe(created), completed: DateTime.makeUnsafe(created + 30) },
        })
  const encoded = encode(message)
  const { id, type, ...data } = encoded
  return { id: SessionMessage.ID.make(id), session_id: sessionID, type, seq, time_created: created, data }
}

const sample = () => {
  Bun.gc(true)
  const usage = process.memoryUsage()
  return { heapMiB: usage.heapUsed / 1024 / 1024, rssMiB: usage.rss / 1024 / 1024, objects: heapStats().objectCount }
}

const program = Effect.gen(function* () {
  const db = (yield* Database.Service).db
  yield* db
    .insert(ProjectTable)
    .values([{ id: projectID, worktree: AbsolutePath.make("/bench"), name: "bench", sandboxes: [] }])
    .run()
    .pipe(Effect.orDie)
  yield* db
    .insert(SessionTable)
    .values([{ id: sessionID, project_id: projectID, slug: "bench", directory: "/bench", version: "bench" }])
    .run()
    .pipe(Effect.orDie)
  const rows = Array.from({ length: messages }, (_, index) => row(index + 1))
  for (let index = 0; index < rows.length; index += 500)
    yield* db
      .insert(SessionMessageTable)
      .values(rows.slice(index, index + 500))
      .run()
      .pipe(Effect.orDie)

  const before = sample()
  const timings: number[] = []
  for (let step = 0; step < steps; step++) {
    const start = performance.now()
    const loaded = yield* SessionHistory.load(db, sessionID, "latest")
    timings.push(performance.now() - start)
    if (loaded.length !== messages) throw new Error(`expected ${messages} messages, got ${loaded.length}`)
  }
  const after = sample()
  const sorted = timings.toSorted((a, b) => a - b)
  return {
    messages,
    steps,
    toolBytes,
    firstMs: timings[0],
    medianMs: sorted[Math.floor(sorted.length / 2)],
    p95Ms: sorted[Math.floor(sorted.length * 0.95)],
    totalMs: timings.reduce((sum, value) => sum + value, 0),
    heapBeforeMiB: before.heapMiB,
    heapAfterMiB: after.heapMiB,
    rssAfterMiB: after.rssMiB,
  }
})

const result = await Effect.runPromise(
  program.pipe(Effect.provide(AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node])))),
)
console.log(JSON.stringify(result, null, 2))
if (jsonPath) await Bun.write(jsonPath, JSON.stringify(result, null, 2))
