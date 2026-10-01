import { watch } from "node:fs"
import { realpath, stat } from "node:fs/promises"
import path from "node:path"
import { Option, Schema } from "effect"
import type { TuiReloadState } from "@supercode/tui"
import { selfCommand } from "./util/process"

export const SELF_RELOAD_STATE = "SUPERCODE_SELF_RELOAD_STATE"
export const SELF_RELOAD_EXIT_CODE = 75

const Location = Schema.Struct({
  directory: Schema.String,
  workspaceID: Schema.optional(Schema.String),
})
const Intent = Schema.Union([
  Schema.Struct({ type: Schema.Literal("home"), location: Location }),
  Schema.Struct({ type: Schema.Literal("session"), sessionID: Schema.String }),
])
const ReloadState = Schema.Struct({
  intent: Intent,
  startup: Schema.Struct({
    routeConsumed: Schema.Boolean,
    promptConsumed: Schema.Boolean,
    promptID: Schema.optional(Schema.String),
  }),
})
const Handoff = Schema.Struct({
  fingerprint: Schema.String,
  state: Schema.optional(ReloadState),
})

type SelfReloadHandoff = {
  readonly fingerprint: string
  readonly state?: TuiReloadState
}

export type InstalledExecutable = {
  readonly path: string
  readonly stateFile: string
  readonly fingerprint: string
  readonly handoff?: SelfReloadHandoff
}

type IdentityOptions = {
  readonly standalone?: boolean
  readonly command?: ReadonlyArray<string>
  readonly executable?: string
  readonly environment?: Record<string, string | undefined>
  readonly canonicalize?: (file: string) => Promise<string>
  readonly fingerprint?: (file: string) => Promise<string | undefined>
  readonly consumeHandoff?: (file: string) => Promise<SelfReloadHandoff | undefined>
}

export async function installedExecutable(options: IdentityOptions = {}) {
  if (!(options.standalone ?? Bun.isStandaloneExecutable)) return
  const command = options.command ?? selfCommand()
  const executable = options.executable ?? process.execPath
  if (command.length !== 1 || path.resolve(command[0]) !== path.resolve(executable)) return
  const stateFile = (options.environment ?? process.env)[SELF_RELOAD_STATE]
  if (!stateFile) return
  const canonical = await (options.canonicalize ?? realpath)(executable)
  const fingerprint = await (options.fingerprint ?? executableFingerprint)(canonical)
  if (!fingerprint) return
  const handoff = await (options.consumeHandoff ?? consumeHandoff)(stateFile)
  return { path: canonical, stateFile, fingerprint, handoff } satisfies InstalledExecutable
}

export type ReplacementMonitor = {
  readonly signal: AbortSignal
  readonly replacement: Promise<InstalledExecutable>
  close(): void
}

type ReplacementMonitorOptions = {
  readonly debounce?: number
  readonly observe?: () => Promise<string | undefined>
  readonly subscribe?: (notify: () => void) => () => void
  readonly schedule?: (run: () => void, delay: number) => unknown
  readonly cancel?: (timer: unknown) => void
}

export function watchExecutableReplacement(
  executable: InstalledExecutable,
  options: ReplacementMonitorOptions = {},
): ReplacementMonitor {
  const controller = new AbortController()
  const result = Promise.withResolvers<InstalledExecutable>()
  const observe = options.observe ?? (() => executableFingerprint(executable.path))
  const schedule = options.schedule ?? ((run, delay) => setTimeout(run, delay).unref())
  const cancel = options.cancel ?? ((timer) => clearTimeout(timer as ReturnType<typeof setTimeout>))
  const subscribe = options.subscribe ?? ((notify) => subscribeToExecutable(executable.path, notify))
  let timer: unknown
  let closed = false
  let emitted = false

  const close = () => {
    if (closed) return
    closed = true
    if (timer !== undefined) cancel(timer)
    unsubscribe()
  }
  const inspect = async () => {
    timer = undefined
    if (closed || emitted) return
    const fingerprint = await observe().catch(() => undefined)
    if (!fingerprint || fingerprint === executable.fingerprint || closed || emitted) return
    emitted = true
    close()
    controller.abort()
    result.resolve({ ...executable, fingerprint, handoff: undefined })
  }
  const notify = () => {
    if (closed || emitted) return
    if (timer !== undefined) cancel(timer)
    timer = schedule(() => void inspect(), options.debounce ?? 150)
  }
  const unsubscribe = subscribe(notify)

  return { signal: controller.signal, replacement: result.promise, close }
}

type SelfReloadOptions = IdentityOptions & ReplacementMonitorOptions

export async function createSelfReload(options: SelfReloadOptions = {}) {
  const executable = await installedExecutable(options)
  if (!executable) return
  return { ...watchExecutableReplacement(executable, options), executable }
}

export async function requestInstalledRelaunch(
  executable: InstalledExecutable,
  state: TuiReloadState | undefined,
  writeHandoff: (file: string, handoff: SelfReloadHandoff) => Promise<unknown> = (file, handoff) =>
    Bun.write(file, JSON.stringify(handoff)),
) {
  await writeHandoff(executable.stateFile, { fingerprint: executable.fingerprint, state })
  return SELF_RELOAD_EXIT_CODE
}

async function consumeHandoff(file: string) {
  const text = await Bun.file(file)
    .text()
    .catch(() => "")
  if (!text) return
  await Bun.write(file, "")
  return Option.getOrUndefined(Schema.decodeUnknownOption(Schema.fromJsonString(Handoff))(text))
}

async function executableFingerprint(file: string) {
  return stat(file, { bigint: true })
    .then((info) => [info.dev, info.ino, info.size, info.mtimeNs].join(":"))
    .catch((error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return undefined
      throw error
    })
}

function subscribeToExecutable(file: string, notify: () => void) {
  const watcher = watch(path.dirname(file), { persistent: false }, (_event, name) => {
    if (name !== null && name.toString() !== path.basename(file)) return
    notify()
  })
  return () => watcher.close()
}
