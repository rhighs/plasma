import type { Endpoint } from "@plasma/client/effect/service"
import { statSync } from "node:fs"
import { randomUUID } from "node:crypto"
import os from "node:os"
import path from "node:path"
import { Option } from "effect"
import { decodeStateText, type TuiReloadState } from "./reload-state"

export const TUI_BIN = "PLASMA_TUI_BIN"
export const TUI_DEV = "PLASMA_TUI_DEV"
export const TUI_RELOAD_STATE = "PLASMA_TUI_RELOAD_STATE"
export const TUI_RELOAD_EXIT_CODE = 75
export const TUI_HANDSHAKE_VERSION = 1
/** The crate version of plasma-tui; crates/plasma-tui/tests/terminal.rs fails when they drift. */
export const TUI_CLIENT_VERSION = "0.1.0"

export type TuiHandshake = {
  readonly version: typeof TUI_HANDSHAKE_VERSION
  readonly clientVersion: string
  readonly endpoint: {
    readonly url: string
    readonly auth?: { readonly username: string; readonly password: string }
  }
  readonly registrationFile?: string
  readonly args: {
    readonly continue: boolean
    readonly sessionID?: string
    readonly prompt?: string
    readonly screen?: "fullscreen" | "inline"
  }
  readonly initialState?: TuiReloadState
}

export type RunTuiOptions = {
  readonly handshake: TuiHandshake
  readonly reloadStateFile?: string
  readonly environment?: Readonly<Record<string, string | undefined>>
  readonly binary?: TuiBinaryOptions
  /** Aborts when an installed replacement appears; the client must exit so the CLI can relaunch. */
  readonly signal?: AbortSignal
}

export type RunTuiResult = {
  readonly exitCode: number
  readonly reloadState?: TuiReloadState
}

export type TuiBinaryOptions = {
  readonly environment?: Readonly<Record<string, string | undefined>>
  readonly cwd?: string
  readonly executable?: string
  readonly packageRoot?: string
  readonly platform?: NodeJS.Platform
}

export class TuiBinaryMissingError extends Error {
  constructor(message: string) {
    super(message)
    this.name = "TuiBinaryMissingError"
  }
}

export class TuiVersionMismatchError extends Error {
  constructor(
    readonly expected: string,
    readonly actual: string,
    readonly file: string,
  ) {
    super(
      `plasma-tui version mismatch: the CLI expects ${expected}, but ${file} reports ${actual}. Rebuild both from the same revision.`,
    )
    this.name = "TuiVersionMismatchError"
  }
}

const BUILD_INSTRUCTION = `Build it with \`cargo build --release -p plasma-tui\` and install \`target/release/plasma-tui\`
next to the \`plasma\` binary, or set ${TUI_BIN} to its path. For a workspace build,
set ${TUI_DEV}=1 to use \`target/release/plasma-tui\` or \`target/debug/plasma-tui\`
(under $CARGO_TARGET_DIR when it is set).`

export function handshake(
  endpoint: Endpoint,
  input: {
    readonly registrationFile?: string
    readonly args: TuiHandshake["args"]
    readonly initialState?: TuiReloadState
  },
): TuiHandshake {
  return {
    version: TUI_HANDSHAKE_VERSION,
    clientVersion: TUI_CLIENT_VERSION,
    endpoint: {
      url: endpoint.url,
      ...(endpoint.auth ? { auth: { username: endpoint.auth.username, password: endpoint.auth.password } } : {}),
    },
    ...(input.registrationFile === undefined ? {} : { registrationFile: input.registrationFile }),
    args: input.args,
    ...(input.initialState === undefined ? {} : { initialState: input.initialState }),
  }
}

export function reloadStateFile() {
  return path.join(os.tmpdir(), `plasma-tui-reload-${randomUUID()}`)
}

/**
 * Resolve the Rust client without ever consulting the current directory's `target/`.
 * An explicit override wins, then the installed/sidecar layout, then the workspace
 * build guarded by an explicit development opt-in.
 */
export function resolveTuiBinary(options: TuiBinaryOptions = {}) {
  const environment = options.environment ?? process.env
  const cwd = options.cwd ?? process.cwd()
  const executable = path.resolve(options.executable ?? process.execPath)
  const packageRoot = path.resolve(options.packageRoot ?? path.resolve(import.meta.dirname, ".."))
  const platform = options.platform ?? process.platform
  const name = platform === "win32" ? "plasma-tui.exe" : "plasma-tui"
  const runnable = (file: string) => executableFile(file, platform)
  const override = environment[TUI_BIN]?.trim()
  if (override) {
    const file = path.resolve(cwd, override)
    if (runnable(file)) return file
    throw new TuiBinaryMissingError(
      `${TUI_BIN} points to ${file}, which is not an executable file.\n${BUILD_INSTRUCTION}`,
    )
  }
  const release = releaseCandidates(packageRoot, executable, name).find(runnable)
  if (release) return release
  if (environment[TUI_DEV] === "1") {
    const development = developmentCandidates(packageRoot, environment.CARGO_TARGET_DIR, name).find(runnable)
    if (development) return development
  }
  throw new TuiBinaryMissingError(
    `plasma-tui is not installed.\n${BUILD_INSTRUCTION}\n\nLooked in:\n${releaseCandidates(
      packageRoot,
      executable,
      name,
    )
      .map((file) => `  ${file}`)
      .join("\n")}`,
  )
}

/**
 * The client proves itself before use: `--version` must answer, and the answer
 * must be the version this CLI was built to launch.
 */
async function probeTuiBinary(file: string, environment: Readonly<Record<string, string | undefined>>) {
  const child = Bun.spawn([file, "--version"], { stdout: "pipe", stderr: "pipe", env: environment })
  const timer = setTimeout(() => child.kill(), 5_000)
  const [output, error, exitCode] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ])
  clearTimeout(timer)
  if (exitCode !== 0)
    throw new TuiBinaryMissingError(
      `${file} --version exited ${exitCode}: ${(error || output).trim() || "no output"}\n${BUILD_INSTRUCTION}`,
    )
  const version = /^plasma-tui\s+(\S+)/.exec(output.trim())?.[1]
  if (!version)
    throw new TuiBinaryMissingError(
      `${file} --version did not identify plasma-tui: ${output.trim() || "no output"}\n${BUILD_INSTRUCTION}`,
    )
  if (version !== TUI_CLIENT_VERSION) throw new TuiVersionMismatchError(TUI_CLIENT_VERSION, version, file)
}

export async function runTuiProcess(input: RunTuiOptions): Promise<RunTuiResult> {
  const binary = resolveTuiBinary(input.binary)
  const environment = childEnvironment(input)
  await probeTuiBinary(binary, environment)
  const child = Bun.spawn([binary], {
    stdin: "pipe",
    stdout: "inherit",
    stderr: "inherit",
    env: environment,
  })
  const terminate = () => child.kill()
  if (input.signal?.aborted) terminate()
  input.signal?.addEventListener("abort", terminate, { once: true })
  // The child may already be gone (aborted); a closed stdin is not an error.
  try {
    await Promise.resolve(child.stdin.write(JSON.stringify(input.handshake) + "\n"))
    await Promise.resolve(child.stdin.end())
  } catch {}
  const exitCode = await child.exited
  input.signal?.removeEventListener("abort", terminate)
  // A client stopped for an installed replacement cannot exit 75; it keeps the
  // state file current instead, so the relaunch reopens its session.
  const reloadState =
    (exitCode === TUI_RELOAD_EXIT_CODE || input.signal?.aborted) && input.reloadStateFile
      ? await readReloadState(input.reloadStateFile)
      : undefined
  if (input.reloadStateFile)
    await Bun.file(input.reloadStateFile)
      .delete()
      .catch(() => {})
  return { exitCode, reloadState }
}

function childEnvironment(input: RunTuiOptions) {
  const environment = input.environment ?? process.env
  const child = Object.fromEntries(
    Object.entries(environment).filter(
      (entry): entry is [string, string] =>
        entry[1] !== undefined &&
        entry[0] !== "PLASMA_PASSWORD" &&
        entry[0] !== TUI_BIN &&
        entry[0] !== TUI_DEV &&
        entry[0] !== TUI_RELOAD_STATE,
    ),
  )
  return input.reloadStateFile ? { ...child, [TUI_RELOAD_STATE]: input.reloadStateFile } : child
}

async function readReloadState(file: string) {
  const text = await Bun.file(file)
    .text()
    .catch(() => "")
  if (!text) return undefined
  return Option.getOrUndefined(decodeStateText(text))
}

function releaseCandidates(packageRoot: string, executable: string, name: string) {
  // A compiled Bun binary exposes its embedded files under the virtual `/$bunfs`
  // root, so the installed sidecar next to the executable is the only release path.
  const candidates = Bun.isStandaloneExecutable ? [] : [path.join(packageRoot, "dist", name)]
  const runtime = path.basename(executable, path.extname(executable)).toLowerCase()
  if (runtime !== "bun" && runtime !== "node" && runtime !== "nodejs")
    candidates.push(path.join(path.dirname(executable), name))
  return candidates
}

function developmentCandidates(packageRoot: string, cargoTarget: string | undefined, name: string) {
  const workspace = path.resolve(packageRoot, "..", "..")
  // Cargo resolves a relative CARGO_TARGET_DIR against the directory it runs in, the workspace for these builds.
  const target = cargoTarget?.trim() ? path.resolve(workspace, cargoTarget) : path.join(workspace, "target")
  return [path.join(target, "release", name), path.join(target, "debug", name)]
}

function executableFile(file: string, platform: NodeJS.Platform) {
  const info = statSync(file, { throwIfNoEntry: false })
  if (!info?.isFile()) return false
  // Windows reports no execute bits; the `.exe` name is what makes it runnable.
  if (platform === "win32") return true
  return (info.mode & 0o111) !== 0
}
