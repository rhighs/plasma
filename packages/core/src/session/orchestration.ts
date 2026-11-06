export * as SessionOrchestration from "./orchestration.js"

import { Channel } from "@plasma/schema/channel"
import { makeLocationNode } from "@plasma/util/effect/app-node"
import { Global } from "@plasma/util/global"
import { and, asc, count, desc, eq, inArray, isNull } from "drizzle-orm"
import { Context, Effect, Layer, Schema } from "effect"
import { ChannelQuery } from "../channel/query.js"
import { Database } from "../database/database.js"
import { Config } from "../config.js"
import { Instructions } from "../instructions/index.js"
import { MailboxTable } from "../mailbox/sql.js"
import { Task } from "../task.js"
import { Team } from "../team.js"
import { WorkflowLoader } from "../workflow/loader.js"
import { WorkflowRunTable, WorkflowStepTable } from "../workflow/sql.js"
import type { SessionSchema } from "./schema.js"
import { SessionStore } from "./store.js"

const Def = Schema.Struct({ name: Schema.String, source: Schema.String, description: Schema.String })
type Def = typeof Def.Type

const State = Schema.Struct({
  workflow: Schema.optionalKey(
    Schema.Struct({
      id: Schema.String,
      name: Schema.String,
      status: Schema.String,
      phase: Schema.optionalKey(Schema.String),
    }),
  ),
  tasks: Schema.Array(
    Schema.Struct({
      id: Schema.String,
      title: Schema.String,
      status: Schema.String,
      owner: Schema.optionalKey(Schema.String),
    }),
  ),
  team: Schema.optionalKey(
    Schema.Struct({
      name: Schema.String,
      members: Schema.Array(Schema.Struct({ name: Schema.String, agent: Schema.String })),
    }),
  ),
  unread: Schema.Number,
})
type State = typeof State.Type

const TASK_LIMIT = 20

/**
 * The phase a run is in: the most recently started phase, or the first planned one before any phase starts.
 * Declared phases are written as pending rows before the run begins, so ordering by creation names the last
 * planned phase rather than the one being worked on.
 */
function current(phases: ReadonlyArray<{ readonly title: string; readonly started: number | null }>) {
  const started = phases.filter((phase): phase is { title: string; started: number } => phase.started !== null)
  if (started.length === 0) return phases[0]
  return started.reduce((latest, phase) => (phase.started > latest.started ? phase : latest))
}

/** Advice for authored workflows; `workflow.size` in the config picks the row. */
const SIZES: Record<string, number> = {
  small: 5,
  medium: 10,
  large: 50,
}

const renderAuthoring = (size: string) =>
  [
    "Dynamic workflows: when a task needs many independent agents, or the user asks for a workflow, write a workflow script and start it with the workflow tool (pass it as `script`) instead of working through the task inline.",
    "A user message that contains the keyword `ultracode` is that request: author a dynamic workflow for the task and start it.",
    ...(SIZES[size]
      ? [
          `This session has the default workflow size guideline: ${size} — keep workflows under ${SIZES[size]} agents. This is a guideline, not a hard limit — follow it unless the user's prompt calls for a different scale. The user can change it with workflow.size in the config.`,
        ]
      : []),
  ].join("\n")

const ULTRACODE = [
  "Ultracode is on for this session: for every substantive task, write a dynamic workflow that fans out agents, has them check each other's work, and returns one result, instead of working through the task inline. Routine edits stay inline.",
  "Turn it off with /ultracode off or /effort high.",
].join("\n")

const entries = (defs: ReadonlyArray<Def>) =>
  defs.flatMap((def) => [
    "  <workflow>",
    `    <name>${def.name}</name>`,
    `    <source>${def.source}</source>`,
    ...(def.description ? [`    <description>${def.description}</description>`] : []),
    "  </workflow>",
  ])

const renderDefs = (defs: ReadonlyArray<Def>) =>
  [
    "Workflows are multi-agent pipelines linked to this session. Start one with the workflow tool when a task fits it; the user starts them from the command palette (ctrl+p → Workflow).",
    "Session goals with acceptance criteria are managed with the goal tool, and by the user with /goal.",
    "<available_workflows>",
    ...entries(defs),
    "</available_workflows>",
  ].join("\n")

const updateDefs = (prev: ReadonlyArray<Def>, cur: ReadonlyArray<Def>) => {
  const diff = Instructions.diffByKey(
    prev,
    cur,
    (def) => def.name,
    (a, b) => a.source !== b.source || a.description !== b.description,
  )
  if (diff.changed.length > 0 || (diff.added.length === 0 && diff.removed.length === 0))
    return ["The available workflows have changed. This list supersedes the previous one.", renderDefs(cur)].join("\n")
  return [
    ...(diff.added.length === 0 ? [] : ["New workflows are available:", ...entries(diff.added)]),
    ...(diff.removed.length === 0
      ? []
      : [`These workflows are no longer available: ${diff.removed.map((def) => def.name).join(", ")}.`]),
  ].join("\n")
}

const renderState = (state: State) =>
  [
    "# Orchestration state",
    ...(state.workflow
      ? [
          `Workflow run ${state.workflow.id} (${state.workflow.name}) is ${state.workflow.status}${state.workflow.phase ? `, phase: ${state.workflow.phase}` : ""}.`,
        ]
      : []),
    ...(state.tasks.length
      ? [
          "Open tasks:",
          ...state.tasks.map(
            (task) => `- ${task.id} [${task.status}] ${task.title}${task.owner ? ` (${task.owner})` : ""}`,
          ),
        ]
      : []),
    ...(state.team
      ? [
          `Team ${state.team.name}: ${state.team.members.map((m) => `${m.name} (${m.agent})`).join(", ") || "no teammates yet"}`,
        ]
      : []),
    ...(state.unread ? [`Unread messages: ${state.unread}. Read them with the message tool.`] : []),
  ].join("\n")

const renderChannels = (digest: ReadonlyArray<Channel.Digest>) =>
  [
    "# Channels",
    ...digest.map(
      (item) =>
        `#${item.name} ${item.unread} unread${item.mentions ? ` · ${item.mentions} mention${item.mentions === 1 ? "" : "s"}` : ""} (last: ${item.lastSender})`,
    ),
    "Read with the channel tool.",
  ].join("\n")

export interface Interface {
  readonly load: (sessionID: SessionSchema.ID) => Effect.Effect<Instructions.List>
}

export class Service extends Context.Service<Service, Interface>()("@plasma/SessionOrchestration") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const { db } = yield* Database.Service
    const global = yield* Global.Service
    const store = yield* SessionStore.Service
    const tasks = yield* Task.Service
    const teams = yield* Team.Service
    const channels = ChannelQuery.make(db, teams)
    const config = yield* Config.Service

    const root = Effect.fnUntraced(function* (session: SessionSchema.Info) {
      let cur = session
      while (cur.parentID) {
        const parent = yield* store.get(cur.parentID)
        if (!parent) return cur
        cur = parent
      }
      return cur
    })

    const defs = (sessionID: SessionSchema.ID) =>
      Effect.gen(function* () {
        const session = yield* store.get(sessionID)
        if (!session || session.parentID) return Instructions.removed
        return WorkflowLoader.list(WorkflowLoader.roots(session, global.config))
          .map((def) => ({ name: def.name, source: def.source, description: def.description ?? "" }))
          .toSorted((a, b) => a.name.localeCompare(b.name))
      })

    const active = (sessionID: SessionSchema.ID) =>
      Effect.gen(function* () {
        const run = yield* db
          .select()
          .from(WorkflowRunTable)
          .where(
            and(
              eq(WorkflowRunTable.session_id, sessionID),
              inArray(WorkflowRunTable.status, ["queued", "running", "waiting", "paused"]),
            ),
          )
          .orderBy(desc(WorkflowRunTable.time_created))
          .get()
        if (!run) return undefined
        const phases = yield* db
          .select({ title: WorkflowStepTable.title, started: WorkflowStepTable.time_started })
          .from(WorkflowStepTable)
          .where(and(eq(WorkflowStepTable.run_id, run.id), eq(WorkflowStepTable.kind, "phase")))
          .orderBy(asc(WorkflowStepTable.time_created))
          .all()
        const phase = current(phases)
        return { id: run.id, name: run.workflow, status: run.status, ...(phase ? { phase: phase.title } : {}) }
      }).pipe(Effect.orDie)

    const unread = (sessionID: SessionSchema.ID) =>
      db
        .select({ n: count() })
        .from(MailboxTable)
        .where(and(eq(MailboxTable.recipient, sessionID), isNull(MailboxTable.time_read)))
        .get()
        .pipe(
          Effect.map((row) => row?.n ?? 0),
          Effect.orDie,
        )

    const state = (sessionID: SessionSchema.ID) =>
      Effect.gen(function* () {
        const session = yield* store.get(sessionID)
        if (!session) return Instructions.removed
        const team = yield* teams.forSession(sessionID)
        const top = yield* root(session)
        const run = session.parentID ? undefined : yield* active(sessionID)
        const open = (
          team
            ? yield* tasks.list({ teamID: team.id, finished: false })
            : yield* tasks.list({ parentID: top.id, finished: false })
        ).slice(0, TASK_LIMIT)
        const value: State = {
          ...(run ? { workflow: run } : {}),
          tasks: open.map((task) => ({
            id: task.id,
            title: task.title,
            status: task.status,
            ...(task.owner ? { owner: task.owner } : {}),
          })),
          ...(team
            ? { team: { name: team.name, members: team.members.map((m) => ({ name: m.name, agent: m.agent })) } }
            : {}),
          unread: yield* unread(sessionID),
        }
        if (!value.workflow && !value.tasks.length && !value.team && !value.unread) return Instructions.removed
        return value
      })

    const digest = (sessionID: SessionSchema.ID) =>
      Effect.map(channels.digest(sessionID), (list) => (list.length ? list : Instructions.removed))

    return Service.of({
      load: (sessionID) =>
        Effect.succeed(
          Instructions.combine([
            Instructions.make<ReadonlyArray<Def>>({
              key: Instructions.Key.make("core/workflows"),
              codec: Schema.toCodecJson(Schema.Array(Def)),
              read: defs(sessionID),
              render: {
                initial: renderDefs,
                changed: updateDefs,
                removed: () => "Workflows are no longer available in this session.",
              },
            }),
            Instructions.make<State>({
              key: Instructions.Key.make("core/orchestration"),
              codec: Schema.toCodecJson(State),
              read: state(sessionID),
              render: {
                initial: renderState,
                changed: (_prev, cur) => renderState(cur),
                removed: () => "No workflow runs, open tasks, team or unread messages remain.",
              },
            }),
            Instructions.make<ReadonlyArray<Channel.Digest>>({
              key: Instructions.Key.make("core/channels"),
              codec: Schema.toCodecJson(Schema.Array(Channel.Digest)),
              read: digest(sessionID),
              render: {
                initial: renderChannels,
                changed: (_prev, cur) => renderChannels(cur),
                removed: () => "No unread channel posts.",
              },
            }),
            Instructions.make<string>({
              key: Instructions.Key.make("core/workflow-authoring"),
              codec: Schema.toCodecJson(Schema.String),
              read: Effect.gen(function* () {
                const session = yield* store.get(sessionID)
                if (!session) return Instructions.removed
                const entries = yield* config.entries()
                return Config.latest(entries, "workflow")?.size ?? "medium"
              }),
              render: {
                initial: renderAuthoring,
                changed: (_previous, current) => renderAuthoring(current),
                removed: () => "Workflow authoring guidance is unavailable.",
              },
            }),
            Instructions.make<boolean>({
              key: Instructions.Key.make("core/ultracode"),
              codec: Schema.toCodecJson(Schema.Boolean),
              read: Effect.gen(function* () {
                const session = yield* store.get(sessionID)
                if (!session) return Instructions.removed
                return session.metadata?.ultracode === true ? true : Instructions.removed
              }),
              render: {
                initial: () => ULTRACODE,
                changed: () => ULTRACODE,
                removed: () => "Ultracode is off for this session.",
              },
            }),
          ]),
        ),
    })
  }),
)

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [Database.node, Global.node, SessionStore.node, Task.node, Team.node, Config.node],
})
