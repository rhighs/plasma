export * as HarnessGuardian from "./guardian.js"

/**
 * Private bootstrap for the server-owned containment process.
 *
 * It is deliberately a self-contained Bun CLI program rather than an imported module: a compiled
 * Supercode executable can re-enter Bun with `BUN_BE_BUN=1`, and no source file needs to exist next
 * to the installed binary. The parent sends configuration through fd 4, never argv or the guardian
 * environment, and keeps fd 3 open for exactly as long as the server process remains alive.
 */
export const source = String.raw`
const fs = require("node:fs")
const { spawn } = require("node:child_process")
fs.closeSync(5)

const fail = (message) => {
  process.stderr.write(message + "\n")
  process.exit(1)
}

let config
try {
  const serialized = fs.readFileSync(4, "utf8")
  fs.closeSync(4)
  config = JSON.parse(serialized)
} catch {
  fail("Unable to read the server-owned harness command.")
}

if (
  !config ||
  typeof config.executable !== "string" ||
  !Array.isArray(config.args) ||
  !config.args.every((value) => typeof value === "string") ||
  typeof config.cwd !== "string" ||
  !config.environment ||
  typeof config.environment !== "object"
) {
  fail("Invalid server-owned harness command.")
}

let provider
let stopRequested = false
let terminationStarted = false
let finished = false
let forceTimer
let windowsJob

if (process.platform === "win32") {
  try {
    const { dlopen, ptr } = require("bun:ffi")
    const library = dlopen("kernel32.dll", {
      CreateJobObjectW: { args: ["ptr", "ptr"], returns: "ptr" },
      SetInformationJobObject: { args: ["ptr", "i32", "ptr", "u32"], returns: "i32" },
      OpenProcess: { args: ["u32", "i32", "u32"], returns: "ptr" },
      AssignProcessToJobObject: { args: ["ptr", "ptr"], returns: "i32" },
      TerminateJobObject: { args: ["ptr", "u32"], returns: "i32" },
      CloseHandle: { args: ["ptr"], returns: "i32" },
    })
    const handle = library.symbols.CreateJobObjectW(null, null)
    if (!handle) throw new Error("Unable to create a containment job.")
    const limits = new Uint8Array(144)
    // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE at JOBOBJECT_BASIC_LIMIT_INFORMATION.LimitFlags.
    new DataView(limits.buffer).setUint32(16, 0x00002000, true)
    if (library.symbols.SetInformationJobObject(handle, 9, ptr(limits), limits.byteLength) === 0) {
      library.symbols.CloseHandle(handle)
      throw new Error("Unable to configure a containment job.")
    }
    // Assign the guardian before its provider starts. The provider and every non-breakaway descendant
    // inherit this job, so normal provider exit, server loss, and guardian failure all close one tree.
    const self = library.symbols.OpenProcess(0x0101, 0, process.pid)
    if (!self) {
      library.symbols.CloseHandle(handle)
      throw new Error("Unable to open the containment guardian.")
    }
    try {
      if (library.symbols.AssignProcessToJobObject(handle, self) === 0) {
        library.symbols.CloseHandle(handle)
        throw new Error("Unable to assign the containment guardian.")
      }
    } finally {
      library.symbols.CloseHandle(self)
    }
    windowsJob = { handle, terminate: (code) => library.symbols.TerminateJobObject(handle, code) }
  } catch {
    fail("Unable to establish Windows harness containment.")
  }
}

const terminateProvider = (signal) => {
  if (!provider) return
  if (process.platform === "win32") {
    finish(1)
    return
  }
  try {
    process.kill(-provider.pid, signal)
  } catch {
    if (provider.exitCode === null && provider.signalCode === null) provider.kill(signal)
  }
}

const finish = (code) => {
  if (finished) return
  finished = true
  if (forceTimer) clearTimeout(forceTimer)
  if (windowsJob && windowsJob.terminate(code === null ? 1 : code) !== 0) return
  // The provider has its own POSIX process group. Its direct process may already have exited while
  // ignored-stdio descendants remain, so tear down the remaining group before this guardian reports
  // the direct provider's original exit status.
  if (process.platform !== "win32") terminateProvider("SIGKILL")
  process.exit(code === null ? 1 : code)
}

const stop = () => {
  stopRequested = true
  if (!provider || terminationStarted) return
  terminationStarted = true
  if (process.platform === "win32") return finish(1)
  terminateProvider("SIGTERM")
  if (Number.isFinite(config.forceKillAfter) && config.forceKillAfter >= 0) {
    forceTimer = setTimeout(() => terminateProvider("SIGKILL"), config.forceKillAfter)
  }
}

// Keep handlers installed while stopping: the POSIX group signal below intentionally reaches the
// guardian too, and a one-shot handler would turn the reentrant signal into an uncontained exit.
process.on("SIGTERM", stop)
process.on("SIGINT", stop)

const liveness = fs.createReadStream(null, { fd: 3, autoClose: true })
liveness.once("end", stop)
liveness.once("error", stop)
liveness.resume()

try {
  provider = spawn(config.executable, config.args, {
    cwd: config.cwd,
    env: config.environment,
    // Keep the provider in a separate POSIX group so normal provider exit can reap ignored-stdio
    // descendants without changing the guardian's own exit status.
    detached: process.platform !== "win32",
    stdio: ["pipe", "pipe", "pipe", "ignore", "ignore"],
    windowsHide: true,
  })
} catch {
  fail("Unable to start the server-owned harness process.")
}

provider.once("error", () => finish(1))
// The close event follows stdio drain; exiting on the earlier process event can discard the provider's
// final protocol frame before the server-side bridge has observed it.
provider.once("close", (code) => finish(code))
process.stdin.once("error", stop)
process.stdout.once("error", stop)
process.stderr.once("error", stop)
provider.stdin.once("error", stop)
provider.stdout.once("error", stop)
provider.stderr.once("error", stop)
process.stdin.pipe(provider.stdin)
provider.stdout.pipe(process.stdout)
provider.stderr.pipe(process.stderr)
process.stdin.once("end", () => provider.stdin.end())
if (stopRequested) stop()
`

/** A short bootstrap keeps the static helper implementation out of process-list and launch logs. */
export const args = ["--eval", '(0,eval)(require("node:fs").readFileSync(5, "utf8"))'] as const

export interface Config {
  readonly executable: string
  readonly args: ReadonlyArray<string>
  readonly cwd: string
  readonly environment: Readonly<Record<string, string>>
  readonly forceKillAfter: number
}
