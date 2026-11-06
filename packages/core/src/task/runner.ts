export * as TaskRunner from "./runner.js"

import { ToolFailure } from "@plasma/ai"
import { ConfigModel } from "@plasma/schema/config/model"
import type { Task as TaskSchema } from "@plasma/schema/task"
import { makeLocationNode } from "@plasma/util/effect/app-node"
import { AppProcess } from "@plasma/util/process"
import { AbsolutePath } from "@plasma/schema/schema"
import { Cause, Context, DateTime, Deferred, Effect, Exit, Layer, Schema } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Agent } from "../agent.js"
import { Bus } from "../bus.js"
import { Config } from "../config.js"
import { Job } from "../job.js"
import { Location } from "../location.js"
import { Model } from "../model.js"
import { Permission } from "../permission.js"
import { Session } from "../session.js"
import type { SessionMessage } from "../session/message.js"
import { SessionSchema } from "../session/schema.js"
import { SubagentCompletion } from "../session/subagent-completion.js"
import { SubagentJob } from "../session/subagent-job.js"
import { Task } from "../task.js"
import { Worktree } from "../worktree.js"
import { WorktreeStrategies } from "../worktree/strategies.js"

type Recovery = Extract<Job.Recovery, { kind: "subagent" }>
// Local execution owns local launch claims; admission still serializes with every normal prompt.

const RESTART_PROMPT = "You were interrupted by an operator restart. Continue the task where you stopped and finish it."

// Task IDs are process-unique, and a restart may be requested through a different Location instance than the one
// that launched the task, so restart coordination is process-global like the Jobs it acts on. A wait or block
// counts as an observer; restart hands the new attempt to it, or starts the attempt itself from the launch record.
const observers = new Map<Task.ID, number>()
const restarts = new Set<Task.ID>()
// Completed after the cancelled attempt is fully interrupted, so the new attempt cannot observe the interruption.
const rearmed = new Map<Task.ID, Deferred.Deferred<void>>()
const resumptions = new Map<Task.ID, Effect.Effect<void, ToolFailure>>()

/** A restart the current state does not allow: a settled task, no observable attempt, or the attempt limit. */
export class RestartError extends Schema.TaggedError<RestartError>()("TaskRunner.RestartError", {
  taskID: Schema.String,
  message: Schema.String,
}) {}

export interface LaunchInput {
  readonly parentID: SessionSchema.ID
  readonly title: string
  readonly prompt: string
  readonly agent: string
  /** A model tier, `providerID/modelID`, `providerID/modelID#variant`, or a resolved reference. */
  readonly model?: string | Model.Ref
  /** Lets a primary agent run as the child, for commands that name one. */
  readonly anyAgent?: boolean
  /** Prompt fields beyond the text, such as attachments. */
  readonly extra?: Omit<Parameters<Session.Interface["prompt"]>[0], "sessionID" | "text" | "resume" | "onlyIfIdle">
  /** Continues this child Session instead of starting a new one. */
  readonly sessionID?: SessionSchema.ID
  /** Reserve an idle interrupted child before creating its next task generation. */
  readonly onlyIfIdle?: Omit<NonNullable<Parameters<Session.Interface["prompt"]>[0]["onlyIfIdle"]>, "taskID">
  /** Runs this task row again instead of creating one. */
  readonly taskID?: Task.ID
  readonly background?: boolean
  readonly workflow?: TaskSchema.WorkflowRef
  readonly teamID?: string
  readonly owner?: string
  readonly isolation?: TaskSchema.Isolation
  readonly timeout?: number
  readonly description?: string
  /** The tool call that asked for the task; its agent's `subagent` permission gates it. */
  readonly source?: { readonly agent: string; readonly messageID: SessionMessage.ID; readonly id: string }
}

export interface Launched {
  readonly task: Task.Info
  readonly sessionID: SessionSchema.ID
  readonly recovery: Recovery
  readonly existing: boolean
}

export type Status = "completed" | "running" | "failed" | "cancelled" | "timed_out"

export interface Result {
  readonly task: Task.Info
  readonly sessionID: SessionSchema.ID
  readonly status: Status
  readonly output: string
}

export interface Interface {
  readonly tiers: Effect.Effect<
    ReadonlyArray<{ readonly tier: ConfigModel.Tier; readonly selection: ConfigModel.Selection }>
  >
  readonly resolveModel: (input: string) => Effect.Effect<Model.Ref, ToolFailure>
  readonly launch: (input: LaunchInput) => Effect.Effect<Launched, ToolFailure>
  /** Blocks a parent turn on the task; the parent's interruption cancels it. */
  readonly block: (launched: Launched, sessionID: SessionSchema.ID) => Effect.Effect<Result>
  /** Waits for the task without blocking any Session; interruption cancels it. */
  readonly wait: (launched: Launched) => Effect.Effect<Result>
  readonly background: (launched: Launched) => Effect.Effect<Result>
  readonly cancel: (sessionID: SessionSchema.ID) => Effect.Effect<SubagentJob.State>
  /**
   * Cancels a task's current attempt and starts one new attempt in the same child Session, leaving siblings
   * untouched. A wait or block that observes the task continues with the new attempt instead of settling it.
   */
  readonly restart: (taskID: Task.ID) => Effect.Effect<Task.Info, Task.NotFoundError | RestartError>
  /** Whether the agent can change files, so concurrent runs need their own worktree. */
  readonly writes: (agent: string) => Effect.Effect<boolean>
}

export class Service extends Context.Service<Service, Interface>()("@plasma/TaskRunner") {}

const status = (job: Job.Status): Status => (job === "error" ? "failed" : job === "running" ? "running" : job)

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const jobs = yield* Job.Service
    const agents = yield* Agent.Service
    const config = yield* Config.Service
    const permission = yield* Permission.Service
    const models = yield* Model.Service
    const tasks = yield* Task.Service
    const worktrees = yield* Worktree.Service
    const strategies = yield* WorktreeStrategies.Service
    const processes = yield* AppProcess.Service
    const subagents = yield* SubagentJob.make
    yield* subagents.observe

    const tiers = Effect.map(config.entries(), (entries) =>
      ConfigModel.Tier.literals.flatMap((tier) => {
        const selection = entries
          .flatMap((entry) => (entry.type === "document" ? [entry.info.model_tiers?.[tier]] : []))
          .findLast((selection) => selection !== undefined)
        return selection === undefined ? [] : [{ tier, selection }]
      }),
    )

    const tierModel = Effect.fn("TaskRunner.tierModel")(function* (tier: ConfigModel.Tier) {
      const configured = (yield* tiers).find((item) => item.tier === tier)
      if (configured === undefined)
        return yield* new ToolFailure({
          message: `Model tier "${tier}" is not configured. Set model_tiers.${tier} in the config, or omit the model to use the agent's model.`,
        })
      return Model.Ref.make({
        id: configured.selection.model,
        providerID: configured.selection.providerID,
        ...(configured.selection.variant === undefined ? {} : { variant: configured.selection.variant }),
      })
    })

    const resolveModel = Effect.fn("TaskRunner.resolveModel")(function* (input: string) {
      const ref = Schema.is(ConfigModel.Tier)(input)
        ? yield* tierModel(input)
        : yield* Effect.try({
            try: () => Model.Ref.parse(input),
            catch: () =>
              new ToolFailure({
                message: `Invalid model "${input}". Use a model tier (fast, standard, strong), "providerID/modelID", or "providerID/modelID#variant".`,
              }),
          })
      const model = (yield* models.available()).find(
        (model) => model.providerID === ref.providerID && model.id === ref.id,
      )
      if (model === undefined)
        return yield* new ToolFailure({
          message: `Model "${ref.providerID}/${ref.id}" is not available. Use the models tool to see what is available.`,
        })
      if (ref.variant !== undefined && !model.variants.some((variant) => variant.id === ref.variant))
        return yield* new ToolFailure({
          message:
            model.variants.length === 0
              ? `Model "${ref.providerID}/${ref.id}" has no variants. Omit the variant.`
              : `Variant "${ref.variant}" is not available for "${ref.providerID}/${ref.id}". Available: ${model.variants.map((variant) => variant.id).join(", ")}.`,
        })
      return ref
    })

    const session = (sessionID: SessionSchema.ID, label: string) =>
      sessions
        .get(sessionID)
        .pipe(Effect.mapError((error) => new ToolFailure({ message: `${label} not found: ${sessionID}`, error })))

    const git = Effect.fnUntraced(function* (directory: string, args: string[]) {
      const result = yield* processes
        .run(ChildProcess.make("git", args, { cwd: directory, stdin: "ignore" }), { maxOutputBytes: 64 * 1024 })
        .pipe(Effect.option)
      if (result._tag === "None" || result.value.exitCode !== 0) return undefined
      return result.value.stdout.toString("utf8").trim()
    })

    const isolate = Effect.fnUntraced(function* (parent: SessionSchema.Info, taskID: Task.ID) {
      const base = yield* git(parent.location.directory, ["rev-parse", "HEAD"])
      const created = yield* worktrees
        .create({ projectID: parent.projectID, name: `task-${taskID.slice(-8)}` }, strategies)
        .pipe(
          Effect.mapError(
            (error) => new ToolFailure({ message: `Could not create an isolated worktree: ${String(error)}`, error }),
          ),
        )
      return { directory: created.directory, ...(base ? { base } : {}) } satisfies TaskSchema.Worktree
    })

    // A worktree with no changes and no commits goes away; anything else stays, on a branch when it has commits.
    const release = Effect.fnUntraced(function* (task: Task.Info) {
      const tree = task.worktree
      if (!tree || tree.kept !== undefined) return { task, note: "" }
      const dirty = (yield* git(tree.directory, ["status", "--porcelain"])) ?? "unknown"
      const ahead = tree.base
        ? Number((yield* git(tree.directory, ["rev-list", "--count", `${tree.base}..HEAD`])) ?? 1)
        : 1
      if (dirty === "" && ahead === 0) {
        const parent = yield* sessions.get(task.parentID).pipe(Effect.option)
        const removed =
          parent._tag === "Some"
            ? yield* worktrees
                .remove({ projectID: parent.value.projectID, directory: tree.directory, force: false }, strategies)
                .pipe(
                  Effect.as(true),
                  Effect.orElseSucceed(() => false),
                )
            : false
        const next = yield* tasks.patch(task.id, { worktree: { ...tree, kept: !removed } }).pipe(Effect.orDie)
        return { task: next, note: removed ? "" : `\n\nThe task's worktree is kept at ${tree.directory}.` }
      }
      const branch =
        ahead > 0 && (yield* git(tree.directory, ["branch", `plasma/${task.id}`])) !== undefined
          ? `plasma/${task.id}`
          : undefined
      const next = yield* tasks
        .patch(task.id, { worktree: { ...tree, kept: true, ...(branch ? { branch } : {}) } })
        .pipe(Effect.orDie)
      return {
        task: next,
        note: [
          "",
          "",
          `The task's changes are kept in the worktree ${tree.directory}${branch ? ` on branch ${branch}` : ""}${dirty ? " (with uncommitted changes)" : ""}.`,
          "Review them and merge them into the main checkout; plasma never deletes a worktree that has changes.",
        ].join("\n"),
      }
    })

    const launch: Interface["launch"] = Effect.fn("TaskRunner.launch")(
      function* (input) {
        const parent = yield* session(input.parentID, "Parent session")
        let current = parent
        let depth = 0
        while (current.parentID) {
          depth++
          current = yield* session(current.parentID, "Parent session")
        }
        const limit = Config.latest(yield* config.entries(), "experimental")?.subagent_depth ?? 3
        if (depth >= limit)
          return yield* new ToolFailure({
            message: `Subagent depth limit reached (${limit}). Increase "experimental.subagent_depth" to allow nested subagents.`,
          })
        const agent = yield* agents.resolve(input.agent)
        if (agent === undefined) return yield* new ToolFailure({ message: `Unknown agent: ${input.agent}` })
        if (agent.mode === "primary" && !input.anyAgent)
          return yield* new ToolFailure({ message: `Agent ${input.agent} cannot run as a subagent` })
        if (input.source)
          yield* permission
            .assert({
              action: "subagent",
              resources: [agent.id],
              save: [agent.id],
              sessionID: input.parentID,
              agent: Agent.ID.make(input.source.agent),
              source: { type: "tool", messageID: input.source.messageID, id: input.source.id },
            })
            .pipe(Effect.mapError((error) => new ToolFailure({ message: `Subagent denied: ${agent.id}`, error })))

        const existing = input.sessionID === undefined ? undefined : yield* session(input.sessionID, "Subagent session")
        if (existing !== undefined && existing.parentID !== input.parentID)
          return yield* new ToolFailure({ message: `Session ${existing.id} is not a child of the current session` })
        if (input.onlyIfIdle) {
          if (!existing) return yield* new ToolFailure({ message: "Resume requires an existing child session" })
          const current = yield* session(existing.id, "Subagent session")
          if (
            (yield* sessions.active).has(existing.id) ||
            (yield* jobs.get(existing.id))?.status === "running" ||
            (yield* sessions
              .inbox(existing.id)
              .pipe(
                Effect.mapError(
                  (error) => new ToolFailure({ message: `Subagent session not found: ${existing.id}`, error }),
                ),
              )).length > 0 ||
            current.outcome !== input.onlyIfIdle.outcome ||
            (current.time.idle && DateTime.toEpochMillis(current.time.idle)) !== input.onlyIfIdle.idle
          )
            return yield* new ToolFailure({
              message: `Session ${existing.id} is active, has pending work, or changed before resume`,
            })
        }
        const override =
          input.model === undefined
            ? undefined
            : typeof input.model === "string"
              ? yield* resolveModel(input.model)
              : input.model
        // Continuing with a different agent switches the child, mirroring create semantics
        // where an explicit model wins over the agent's configured model, which wins over the inherited one.
        if (existing !== undefined && !input.onlyIfIdle) {
          const switched = existing.agent !== agent.id
          const model = override ?? (switched ? agent.model : undefined)
          yield* Effect.all([
            switched ? sessions.switchAgent({ sessionID: existing.id, agent: agent.id }) : Effect.void,
            model === undefined ? Effect.void : sessions.switchModel({ sessionID: existing.id, model }),
          ]).pipe(
            Effect.mapError(
              (error) => new ToolFailure({ message: `Failed to switch subagent session: ${existing.id}`, error }),
            ),
          )
        }

        const reopened = input.taskID === undefined ? undefined : yield* tasks.get(input.taskID).pipe(Effect.option)
        const created = yield* Effect.acquireRelease(
          reopened?._tag === "Some"
            ? Effect.succeed(reopened.value)
            : tasks
                .create({
                  title: input.title,
                  ...(input.description ? { description: input.description } : {}),
                  parentID: input.parentID,
                  ...(input.onlyIfIdle && existing
                    ? { sessionID: existing.id, running: true, deferStarted: true }
                    : {}),
                  agent: agent.id,
                  ...(input.model
                    ? {
                        model:
                          typeof input.model === "string" ? input.model : `${input.model.providerID}/${input.model.id}`,
                      }
                    : {}),
                  background: input.background === true,
                  ...(input.isolation ? { isolation: input.isolation } : {}),
                  ...(input.workflow ? { workflow: input.workflow } : {}),
                  ...(input.teamID ? { teamID: input.teamID } : {}),
                  ...(input.owner ? { owner: input.owner } : {}),
                })
                .pipe(Effect.mapError((error) => new ToolFailure({ message: error.message, error }))),
          (task, exit) =>
            Effect.gen(function* () {
              if (Exit.isSuccess(exit)) return
              const current = yield* tasks.get(task.id).pipe(Effect.option)
              if (current._tag === "Some" && current.value.sessionID)
                yield* input.sessionID
                  ? subagents.cancelOwned(current.value.sessionID, task.id)
                  : subagents.cancel(current.value.sessionID, task.id)
              yield* tasks
                .fail(task.id, {
                  status: Cause.hasInterrupts(exit.cause) ? "cancelled" : "failed",
                  error: Cause.hasInterrupts(exit.cause) ? "Task launch interrupted" : "Task launch failed",
                })
                .pipe(Effect.ignore)
            }),
        )
        const worktree =
          existing === undefined && input.isolation === "worktree" && created.worktree === undefined
            ? yield* isolate(parent, created.id)
            : undefined
        if (input.onlyIfIdle)
          yield* tasks
            .notifyStarted(created.id)
            .pipe(
              Effect.mapError((error) => new ToolFailure({ message: "Resume task disappeared before start", error })),
            )
        const model = override ?? agent.model ?? parent.model
        const child =
          existing ??
          (yield* sessions
            .create({
              parentID: input.parentID,
              title: input.title,
              agent: Agent.ID.make(input.agent),
              model,
              ...(worktree
                ? { location: Location.Ref.make({ directory: AbsolutePath.make(worktree.directory) }) }
                : {}),
            })
            .pipe(
              Effect.mapError(
                (error) => new ToolFailure({ message: `Parent session not found: ${input.parentID}`, error }),
              ),
            ))
        if (worktree) yield* tasks.patch(created.id, { worktree }).pipe(Effect.orDie)
        const task = yield* (
          input.onlyIfIdle
            ? Effect.succeed(created)
            : reopened?._tag === "Some"
              ? tasks.reopen(created.id, { sessionID: child.id })
              : tasks.start(created.id, { sessionID: child.id })
        ).pipe(
          Effect.mapError(
            (error) => new ToolFailure({ message: `Task could not start: ${error.message ?? error._tag}`, error }),
          ),
        )

        const recovery: Recovery = {
          kind: "subagent",
          parentSessionID: input.parentID,
          childSessionID: child.id,
          taskID: task.id,
          ...(input.onlyIfIdle ? { resume: true, idle: input.onlyIfIdle.idle } : {}),
          agent: agent.name,
          description: input.title,
          ...(input.timeout ? { timeout: input.timeout } : {}),
        }
        // Standard prompt admission outside the job: Job.start joining a running child skips
        // its run effect, and the default wake starts an idle child or steers a running one.
        yield* subagents
          .start(
            recovery,
            sessions
              .prompt({
                ...input.extra,
                sessionID: child.id,
                text:
                  existing === undefined
                    ? [
                        "You are a subagent spawned by another session.",
                        ...(worktree ? [`You work in an isolated git worktree at ${worktree.directory}.`] : []),
                        input.prompt,
                      ].join("\n")
                    : input.prompt,
                ...(input.background && existing === undefined ? { resume: false } : {}),
                ...(input.onlyIfIdle ? { onlyIfIdle: { ...input.onlyIfIdle, taskID: task.id } } : {}),
              })
              .pipe(
                Effect.mapError(
                  (error) => new ToolFailure({ message: `Failed to prompt subagent: ${child.id}`, error }),
                ),
              ),
            input.onlyIfIdle !== undefined,
          )
          .pipe(
            Effect.catchTag(
              "SubagentJob.StartConflict",
              () => new ToolFailure({ message: `Session ${child.id} is active` }),
            ),
            Effect.tapError((error) => tasks.fail(task.id, { error: error.message }).pipe(Effect.ignore)),
          )
        resumptions.set(
          task.id,
          subagents
            .start(
              recovery,
              sessions
                .prompt({ ...input.extra, sessionID: child.id, text: RESTART_PROMPT })
                .pipe(
                  Effect.mapError(
                    (error) => new ToolFailure({ message: `Failed to resume subagent: ${child.id}`, error }),
                  ),
                ),
            )
            .pipe(
              Effect.catchTag(
                "SubagentJob.StartConflict",
                () => new ToolFailure({ message: `Session ${child.id} is active` }),
              ),
              Effect.asVoid,
            ),
        )
        return { task, sessionID: child.id, recovery, existing: existing !== undefined }
      },
      Effect.scoped,
      (effect, input) => (input.sessionID ? subagents.owned(input.sessionID, effect) : effect),
    )

    const finish = Effect.fnUntraced(function* (launched: Launched, info: Job.Info | undefined) {
      resumptions.delete(launched.task.id)
      rearmed.delete(launched.task.id)
      const settled = info === undefined ? "failed" : status(info.status)
      const output =
        settled === "completed"
          ? (info?.output ?? SubagentCompletion.NO_TEXT)
          : settled === "timed_out"
            ? (info?.error ?? "time limit exceeded")
            : (info?.error ?? (settled === "cancelled" ? "Cancelled" : "The task's job disappeared"))
      const task =
        settled === "completed"
          ? yield* tasks.complete(launched.task.id, output).pipe(
              Effect.catchTag("Task.TransitionError", () => tasks.get(launched.task.id)),
              Effect.orDie,
            )
          : yield* tasks
              .fail(launched.task.id, {
                error: output,
                status: settled === "cancelled" || settled === "timed_out" ? settled : "failed",
              })
              .pipe(Effect.orDie)
      const released = yield* release(task)
      const final: Status =
        released.task.status === "completed" ? "completed" : settled === "completed" ? "failed" : settled
      return {
        task: released.task,
        sessionID: launched.sessionID,
        status: final,
        output: (final === "completed" ? output : (released.task.error ?? output)) + released.note,
      } satisfies Result
    })

    const stop = (launched: Launched) =>
      subagents
        .cancel(launched.sessionID, launched.task.id)
        .pipe(
          Effect.andThen(tasks.fail(launched.task.id, { error: "Cancelled", status: "cancelled" }).pipe(Effect.ignore)),
        )

    const running = (launched: Launched) =>
      tasks.get(launched.task.id).pipe(
        Effect.orDie,
        Effect.map((task) => ({ task, sessionID: launched.sessionID, status: "running" as const, output: "" })),
      )

    // Registers the caller as an observer so a restart hands the new attempt to it instead of starting one.
    const observing = <A, E, R>(taskID: Task.ID, effect: Effect.Effect<A, E, R>) =>
      Effect.acquireUseRelease(
        Effect.sync(() => observers.set(taskID, (observers.get(taskID) ?? 0) + 1)),
        () => effect,
        () =>
          Effect.sync(() => {
            const count = observers.get(taskID) ?? 0
            if (count <= 1) observers.delete(taskID)
            else observers.set(taskID, count - 1)
          }),
      )

    // One attempt that a restart cut short is followed by exactly one more attempt in the same child Session.
    const resume = (launched: Launched) =>
      Effect.gen(function* () {
        const effect = resumptions.get(launched.task.id)
        if (!effect) return false
        const exit = yield* effect.pipe(Effect.exit)
        if (Exit.isSuccess(exit)) return true
        yield* tasks
          .fail(launched.task.id, { error: "The task's restarted attempt could not start" })
          .pipe(Effect.ignore)
        return false
      })

    const block: Interface["block"] = Effect.fn("TaskRunner.block")(function* (launched, sessionID) {
      return yield* observing(
        launched.task.id,
        Effect.gen(function* () {
          while (true) {
            const result = yield* jobs.block({ id: launched.sessionID, sessionID })
            if (result?.type === "backgrounded") {
              yield* subagents.notify(
                launched.recovery,
                result.info.generation ?? result.info.notificationID ?? launched.task.id,
              )
              return yield* running(launched)
            }
            if (result?.type === "finished" && restarts.delete(launched.task.id)) {
              if (yield* resume(launched)) continue
              return yield* finish(launched, undefined)
            }
            return yield* finish(launched, result?.info)
          }
        }).pipe(Effect.onInterrupt(() => stop(launched))),
      )
    })

    const wait: Interface["wait"] = Effect.fn("TaskRunner.wait")(function* (launched) {
      return yield* observing(
        launched.task.id,
        Effect.gen(function* () {
          while (true) {
            const result = yield* jobs.wait({ id: launched.sessionID })
            if (!restarts.delete(launched.task.id)) return yield* finish(launched, result.info)
            const ready = rearmed.get(launched.task.id)
            if (ready) {
              yield* Deferred.await(ready)
              rearmed.delete(launched.task.id)
            }
            if (yield* resume(launched)) continue
            return yield* finish(launched, undefined)
          }
        }).pipe(Effect.onInterrupt(() => stop(launched))),
      )
    })

    const restart: Interface["restart"] = Effect.fn("TaskRunner.restart")(function* (taskID) {
      const task = yield* tasks.get(taskID)
      if (Task.terminal(task.status))
        return yield* new RestartError({ taskID, message: `Task ${taskID} is already ${task.status}` })
      const ceiling = Config.latest(yield* config.entries(), "workflow")?.stall_attempts ?? 5
      const attempt = task.attempt ?? 1
      if (attempt >= ceiling)
        return yield* new RestartError({
          taskID,
          message: `Task ${taskID} has made ${attempt} attempts; raise workflow.stall_attempts or restart the run`,
        })
      const sessionID = task.sessionID
      if (!sessionID)
        return yield* new RestartError({ taskID, message: `Task ${taskID} has no child Session to restart` })
      const watched = (observers.get(taskID) ?? 0) > 0
      const effect = resumptions.get(taskID)
      if (!watched && !effect)
        return yield* new RestartError({
          taskID,
          message: `Task ${taskID} is not running under this server; resume its workflow or start it again`,
        })
      // The guard keeps the cancellation this restart causes from settling the task it restarts.
      yield* tasks.beginRestart(taskID)
      const ready = yield* Deferred.make<void>()
      rearmed.set(taskID, ready)
      if (watched) restarts.add(taskID)
      yield* jobs.cancel(sessionID, { generation: taskID })
      yield* sessions
        .interrupt(sessionID, { awaitSettlement: true })
        .pipe(Effect.orDie, Effect.ensuring(Deferred.succeed(ready, undefined)))
      if (!watched && effect) {
        rearmed.delete(taskID)
        const exit = yield* effect.pipe(Effect.exit)
        if (Exit.isFailure(exit))
          yield* tasks.fail(taskID, { error: "The task's restarted attempt could not start" }).pipe(Effect.ignore)
      }
      return yield* tasks.restarted(taskID)
    })

    const background: Interface["background"] = Effect.fn("TaskRunner.background")(function* (launched) {
      yield* subagents.background(launched.recovery)
      return yield* running(launched)
    })

    const cancel: Interface["cancel"] = subagents.cancel

    const writes: Interface["writes"] = Effect.fn("TaskRunner.writes")(function* (id) {
      const agent = yield* agents.resolve(id)
      if (!agent) return false
      return Permission.evaluate("edit", "*", agent.permissions).effect !== "deny"
    })

    return Service.of({ tiers, resolveModel, launch, block, wait, background, cancel, restart, writes })
  }),
)

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [
    Session.node,
    Job.node,
    Agent.node,
    Config.node,
    Permission.node,
    Model.node,
    Task.node,
    Worktree.node,
    WorktreeStrategies.node,
    AppProcess.node,
    Bus.node,
  ],
})
