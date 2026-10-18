// Simulates long coding sessions and reports how local storage grows and what maintenance reclaims.
//
//   bun run script/bench-storage-growth.ts [--steps 2000] [--sessions 10] [--tool-bytes 8000] [--aged 0.5]
//                                          [--prune 0.5] [--json out.json] [--keep]
//
// Every step captures a snapshot, streams text, runs one tool and ends, publishing the durable events the runner
// publishes, against a temp database (real pragmas, migrations and projector) and a temp Git project (real
// Snapshot service). Between steps it edits a source file and, every 50 steps, rewrites a large untracked log.
// Steps are spread evenly over `--sessions` sessions.
//
// Then, as if the earliest `--aged` fraction of steps had happened a month ago, it backdates the snapshot objects
// they wrote and runs the product's own maintenance: Snapshot.maintain(), deleting the oldest `--prune` fraction of
// sessions the way Session.remove does (what `supercode session prune` calls), and `supercode db vacuum` once the database is
// closed.
import fs from "fs/promises"
import os from "os"
import path from "path"
import { $ } from "bun"
import { sql } from "drizzle-orm"
import { Effect, Logger } from "effect"
import { Agent } from "@supercode/schema/agent"
import { Model } from "@supercode/schema/model"
import { Money } from "@supercode/schema/money"
import { Project } from "@supercode/schema/project"
import { Provider } from "@supercode/schema/provider"
import { Session } from "@supercode/schema/session"
import { SessionMessage } from "@supercode/schema/session-message"
import { Global } from "@supercode/util/global"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { AppNodeBuilder } from "../src/effect/app-node-builder"
import { Bus } from "../src/bus"
import { Database } from "../src/database/database"
import { Location } from "../src/location"
import { ProjectTable } from "../src/project/sql"
import { AbsolutePath, RelativePath } from "../src/schema"
import { SessionEvent } from "../src/session/event"
import { SessionProjector } from "../src/session/projector"
import { SessionTable } from "../src/session/sql"
import { Snapshot } from "../src/snapshot"

const args = process.argv.slice(2)
const flag = (name: string, fallback: number) => {
  const index = args.indexOf(`--${name}`)
  return index === -1 ? fallback : Number(args[index + 1])
}
const steps = flag("steps", 2000)
const sessionCount = flag("sessions", 10)
const toolBytes = flag("tool-bytes", 8000)
const aged = flag("aged", 0.5)
const prune = flag("prune", 0.5)
const jsonIndex = args.indexOf("--json")
const jsonPath = jsonIndex === -1 ? undefined : args[jsonIndex + 1]

const root = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), "supercode-storage-bench-")))
const project = path.join(root, "project")
const data = path.join(root, "data")
const database = path.join(data, "bench.db")
const sources = 50
await fs.mkdir(path.join(project, "src"), { recursive: true })
await fs.mkdir(path.join(project, "out"), { recursive: true })
await Promise.all(
  Array.from({ length: sources }, (_, index) =>
    Bun.write(path.join(project, "src", `file-${index}.ts`), lines(`file ${index}`, 100)),
  ),
)
await $`git init -q && git add . && git -c user.email=bench@supercode -c user.name=bench commit -qm init`
  .cwd(project)
  .quiet()

const projectID = Project.ID.make("bench-project")
const sessions = Array.from({ length: sessionCount }, (_, index) =>
  Session.ID.make(`ses_bench_${String(index).padStart(4, "0")}`),
)
const model = Model.Ref.make({ id: Model.ID.make("bench"), providerID: Provider.ID.make("bench") })
const tokens = { input: 1000, output: 200, reasoning: 0, cache: { read: 0, write: 0 } }

const program = Effect.gen(function* () {
  const db = (yield* Database.Service).db
  const bus = yield* Bus.Service
  const snapshot = yield* Snapshot.Service
  yield* db
    .insert(ProjectTable)
    .values([{ id: projectID, worktree: AbsolutePath.make(project), sandboxes: [] }])
    .run()
    .pipe(Effect.orDie)
  yield* db
    .insert(SessionTable)
    .values(sessions.map((id) => ({ id, project_id: projectID, slug: id, directory: project, version: "bench" })))
    .run()
    .pipe(Effect.orDie)
  const pageStats = Effect.gen(function* () {
    const pages = yield* db.get<{ page_count: number }>(sql`PRAGMA page_count`)
    const free = yield* db.get<{ freelist_count: number }>(sql`PRAGMA freelist_count`)
    return { pages: pages?.page_count, freePages: free?.freelist_count }
  })

  const started = performance.now()
  const walPeak = { bytes: 0 }
  const agedObjects = { files: [] as string[], oldest: undefined as Snapshot.ID | undefined }
  const last = { start: undefined as Snapshot.ID | undefined, file: RelativePath.make("src/file-0.ts") }
  for (let step = 1; step <= steps; step++) {
    const file = RelativePath.make(`src/file-${step % sources}.ts`)
    yield* Effect.promise(async () => {
      await fs.appendFile(path.join(project, file), `// step ${step}: ${"x".repeat(step % 97)}\n`)
      if (step % 50 === 0)
        await Bun.write(path.join(project, "out", `run-${(step / 50) % 5}.log`), lines(`run ${step}`, 4000))
    })
    const base = {
      sessionID: sessions[Math.min(sessionCount - 1, Math.floor(((step - 1) * sessionCount) / steps))],
      assistantMessageID: SessionMessage.ID.make(`msg_bench_${String(step).padStart(6, "0")}`),
    }
    const start = yield* snapshot.capture()
    if (step === 1) agedObjects.oldest = start
    yield* bus.publish(SessionEvent.Step.Started, {
      ...base,
      agent: Agent.ID.make("build"),
      model,
      snapshot: start,
      started: Date.now(),
    })
    const text = `Step ${step}: ${lines("reasoning about the change", 12)}`
    yield* bus.publish(SessionEvent.Text.Started, { ...base, ordinal: 0 })
    yield* Effect.forEach(
      Array.from({ length: 10 }, (_, index) => text.slice(index * 100, index * 100 + 100)),
      (delta) => bus.publish(SessionEvent.Text.Delta, { ...base, ordinal: 0, delta }),
      { discard: true },
    )
    yield* bus.publish(SessionEvent.Text.Ended, { ...base, ordinal: 0, text })
    const id = `call_${step}`
    const input = { filePath: path.join(project, file) }
    yield* bus.publish(SessionEvent.Tool.Input.Started, { ...base, id, name: "edit" })
    yield* bus.publish(SessionEvent.Tool.Input.Ended, { ...base, id, text: JSON.stringify(input) })
    yield* bus.publish(SessionEvent.Tool.Called, { ...base, id, input, executed: true })
    yield* bus.publish(SessionEvent.Tool.Success, {
      ...base,
      id,
      content: [{ type: "text", text: lines(`output ${step}`, Math.ceil(toolBytes / 40)).slice(0, toolBytes) }],
      executed: true,
    })
    const end = yield* snapshot.capture()
    const files = start && end ? yield* snapshot.files({ from: start, to: end }) : []
    yield* bus.publish(SessionEvent.Step.Ended, {
      ...base,
      finish: step % 10 === 0 ? "stop" : "tool-calls",
      cost: Money.USD.zero,
      tokens,
      snapshot: end,
      files,
    })
    last.start = start
    last.file = file
    if (step === Math.floor(steps * aged)) agedObjects.files = yield* Effect.promise(() => looseObjects())
    if (step % 100 === 0) walPeak.bytes = Math.max(walPeak.bytes, yield* Effect.promise(() => size(`${database}-wal`)))
  }
  const elapsed = performance.now() - started
  const afterRun = {
    bytes: yield* Effect.promise(() => size(database)),
    walBytes: yield* Effect.promise(() => size(`${database}-wal`)),
    walPeakBytes: walPeak.bytes,
    ...(yield* pageStats),
  }

  const deleted = sessions.slice(0, Math.floor(sessionCount * prune))
  yield* Effect.forEach(
    deleted,
    (sessionID) => bus.publish(SessionEvent.Deleted, { sessionID }).pipe(Effect.andThen(bus.remove(sessionID))),
    { discard: true },
  )
  const afterPrune = { sessionsDeleted: deleted.length, ...(yield* pageStats) }

  const snapshotDirectory = yield* Effect.promise(() => repository())
  const beforeMaintenance = yield* Effect.promise(() => usage(snapshotDirectory))
  // Pretend the earliest steps happened a month ago and that the last maintenance was just as long ago.
  yield* Effect.promise(async () => {
    const old = new Date(Date.now() - 30 * 24 * 60 * 60 * 1000)
    await Promise.all(agedObjects.files.map((file) => fs.utimes(file, old, old).catch(() => undefined)))
    await Bun.write(path.join(snapshotDirectory, "supercode-maintenance"), "0")
  })
  const maintenanceStarted = performance.now()
  yield* snapshot.maintain()
  const maintenanceMs = performance.now() - maintenanceStarted
  const afterMaintenance = yield* Effect.promise(() => usage(snapshotDirectory))
  const undo = (tree: Snapshot.ID | undefined, file: RelativePath) =>
    tree
      ? snapshot
          .restore({ files: new Map([[file, tree]]) })
          .pipe(Effect.match({ onSuccess: () => "restored", onFailure: (error) => error.message }))
      : Effect.succeed("no snapshot")

  return {
    steps,
    sessions: sessionCount,
    toolBytes,
    runSeconds: +(elapsed / 1000).toFixed(1),
    msPerStep: +(elapsed / steps).toFixed(1),
    database: { afterRun, afterPrune },
    snapshot: {
      beforeMaintenance,
      afterMaintenance,
      maintenanceMs: Math.round(maintenanceMs),
      agedObjects: agedObjects.files.length,
      undoOldestStep: yield* undo(agedObjects.oldest, RelativePath.make("src/file-1.ts")),
      undoLastStep: yield* undo(last.start, last.file),
    },
  }
})

const layer = AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, SessionProjector.node, Snapshot.node]), [
  Database.node.replace(Database.configured({ path: database })),
  Global.node.replace(Global.layerWith({ data, config: path.join(root, "config") })),
  Location.node.replace(Location.boundNode(Location.Ref.make({ directory: AbsolutePath.make(project) }))),
])

const run = await Effect.runPromise(
  program.pipe(Effect.provide(layer), Effect.provide(Logger.layer([])), Effect.scoped),
)
const afterClose = { bytes: await size(database), walBytes: await size(`${database}-wal`) }
const vacuum = Bun.spawnSync(
  [process.execPath, "run", path.join(import.meta.dir, "../../cli/src/index.ts"), "db", "vacuum"],
  {
    // The CLI's bunfig preload only applies from its own package directory.
    cwd: path.join(import.meta.dir, "../../cli"),
    env: {
      ...process.env,
      SUPERCODE_DB: database,
      XDG_DATA_HOME: path.join(root, "xdg-data"),
      XDG_CONFIG_HOME: path.join(root, "xdg-config"),
      XDG_STATE_HOME: path.join(root, "xdg-state"),
      XDG_CACHE_HOME: path.join(root, "xdg-cache"),
    },
  },
)
const result = {
  ...run,
  database: {
    ...run.database,
    afterClose,
    afterVacuum: {
      bytes: await size(database),
      walBytes: await size(`${database}-wal`),
      output: (vacuum.stdout.toString() + vacuum.stderr.toString()).trim(),
    },
  },
}
console.log(JSON.stringify(result, null, 2))
if (jsonPath) await Bun.write(jsonPath, JSON.stringify(result, null, 2))
if (!args.includes("--keep")) await fs.rm(root, { recursive: true, force: true })

function lines(prefix: string, count: number) {
  return Array.from(
    { length: count },
    (_, index) => `${prefix} line ${index} ${(index * 2654435761) % 1000003}\n`,
  ).join("")
}

async function size(file: string) {
  return (await Bun.file(file).exists()) ? Bun.file(file).size : 0
}

async function repository() {
  const [found] = await Array.fromAsync(new Bun.Glob("snapshot/*/*").scan({ cwd: data, onlyFiles: false }))
  if (!found) throw new Error("snapshot repository not found")
  return path.join(data, found)
}

async function looseObjects() {
  const directory = await repository()
  return (await Array.fromAsync(new Bun.Glob("objects/[0-9a-f][0-9a-f]/*").scan({ cwd: directory }))).map((file) =>
    path.join(directory, file),
  )
}

async function usage(directory: string) {
  const files = await Array.fromAsync(new Bun.Glob("**/*").scan({ cwd: directory, dot: true }))
  const stats = await Promise.all(files.map((file) => fs.stat(path.join(directory, file))))
  return {
    files: files.length,
    looseObjects: files.filter((file) => /^objects\/[0-9a-f]{2}\//.test(file)).length,
    packs: files.filter((file) => file.endsWith(".pack")).length,
    apparentBytes: stats.reduce((total, stat) => total + stat.size, 0),
    allocatedBytes: stats.reduce((total, stat) => total + stat.blocks * 512, 0),
  }
}
