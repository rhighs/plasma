import type { Workflow } from "@plasma/schema/workflow"
import type { WorkflowScript } from "./script.js"

/** The JSON Schema subset workflow authors use for structured task output. */
export type JsonSchema = Record<string, unknown>

export interface TaskOptions {
  /** Stable step ID. Defaults to one derived from the task's position in the script. */
  readonly id?: string
  readonly title: string
  readonly prompt: string
  /** Defaults to the main agent. */
  readonly agent?: string
  /** A model tier (`fast`, `standard`, `strong`), `providerID/modelID` or `providerID/modelID#variant`. */
  readonly model?: string
  /** Asks for a JSON reply and parses it into `data`. */
  readonly json?: boolean
  /** JSON Schema for `data`; the engine validates the reply and retries with a correction until it matches. */
  readonly schema?: JsonSchema
  /** Continues the Session of an earlier task instead of starting a fresh one. */
  readonly continue?: TaskResult | string
  /** Runs the task in its own git worktree. Concurrent writing tasks get one automatically. */
  readonly isolation?: "worktree"
  readonly timeout?: number
  /** Return a failed result instead of throwing. */
  readonly optional?: boolean
}

export interface TaskResult {
  readonly id: string
  readonly sessionID: string
  readonly status: "completed" | "failed" | "cancelled" | "timed_out"
  readonly text: string
  readonly data?: unknown
  readonly error?: string
}

export interface ShellResult {
  readonly ok: boolean
  readonly code: number
  readonly output: string
}

export interface Check extends ShellResult {
  readonly command: string
}

export interface VerifyResult {
  readonly ok: boolean
  readonly checks: readonly Check[]
}

export interface Context {
  /** Text the run started with, such as the task typed from the Workflow palette command. */
  readonly input: string
  readonly run: { readonly id: string; readonly sessionID: string; readonly workflow: string }
  /** The owner Session's goal, when one is active. */
  readonly goal?: { readonly text: string; readonly criteria: readonly string[] }
  /** Configured verification commands (`workflow.verify`). */
  readonly verifyCommands: readonly string[]
  task(options: TaskOptions): Promise<TaskResult>
  /** Runs independent branches concurrently, bounded by `workflow.max_parallel`. */
  parallel<T>(branches: ReadonlyArray<() => Promise<T>>): Promise<T[]>
  /**
   * Streams items through stages without a barrier between stages: item 3 can be in stage 2 while item 7 is in
   * stage 1. Each stage receives the previous value, the original item and its index. Item concurrency is bounded
   * by `workflow.max_parallel`, and every stage call is a persisted step, so a resume replays it.
   */
  pipeline<T, R>(items: readonly T[], ...stages: ReadonlyArray<PipelineStage>): Promise<R[]>
  shell(
    command: string,
    options?: { readonly id?: string; readonly title?: string; readonly timeout?: number },
  ): Promise<ShellResult>
  /**
   * Runs verification commands. Commands a model proposed pass the owner Session's shell permission rules, so the
   * user may be asked first. Never throws on a failing check.
   */
  verify(options: {
    readonly id?: string
    readonly commands: readonly string[]
    readonly proposed?: boolean
    readonly timeout?: number
  }): Promise<VerifyResult>
  /** Asks the user. Resolves true when approved. */
  approve(options: { readonly id?: string; readonly title: string; readonly message: string }): Promise<boolean>
  /** Records evidence against an acceptance criterion of the owner Session's goal. */
  criterion(options: {
    readonly text: string
    readonly status: "met" | "unmet"
    readonly evidence: string
  }): Promise<void>
  /** Sends a durable message to a Session; `owner` is the Session that started the run. */
  message(to: string, text: string): Promise<void>
  /** Runs `fn` once and replays its JSON result on resume. */
  step<T>(id: string, fn: () => Promise<T>): Promise<T>
  phase(title: string): void
  log(text: string): void
  fail(reason: string): never
}

export interface Script {
  readonly name?: string
  readonly description?: string
  /** Phases declared up front; the UI lists them before the run reaches them. */
  readonly phases?: readonly Phase[]
  /** Refuses to start without input or an active goal, with this message. */
  readonly inputRequired?: string
  readonly run: (ctx: Context) => Promise<unknown>
}

export interface Phase {
  readonly title: string
  readonly detail?: string
}

/** One pipeline stage: receives the previous stage's value, the original item and its index. */
export type PipelineStage = (previous: unknown, item: unknown, index: number) => unknown

export interface Loaded extends Script {
  readonly name: string
  readonly source: Workflow.Source
  readonly path?: string
}

/** A Claude Code-style script: a `meta` literal and a plain-JS body that calls `agent()` and friends. */
export interface ScriptLoaded {
  readonly name: string
  readonly description: string
  readonly whenToUse?: string
  readonly phases?: readonly Phase[]
  readonly source: Workflow.Source
  readonly path?: string
  readonly script: WorkflowScript.Parsed
}
