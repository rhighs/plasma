import fs from "node:fs/promises"
import os from "node:os"
import path from "node:path"

const marker = "supercode-harness-real-cli"
const packageRoot = path.resolve(import.meta.dir, "..")
const repositoryRoot = path.resolve(packageRoot, "..", "..")

if (import.meta.main) {
  try {
    await main()
  } catch {
    console.error("The real CLI lane did not start. Check its documented explicit settings and markers.")
    process.exitCode = 1
  }
}

async function main() {
  const provider = requiredProvider()
  const executable = await executablePath()
  const template = await markedDirectory(
    "SUPERCODE_HARNESS_REAL_CLI_PROFILE_TEMPLATE",
    ".supercode-harness-real-cli-profile",
  )
  const project = await markedDirectory("SUPERCODE_HARNESS_REAL_CLI_PROJECT", ".supercode-harness-real-cli-scratch")
  const timeout = timeoutMilliseconds()
  const sandbox = await fs.mkdtemp(path.join(os.tmpdir(), "supercode-harness-real-cli-"))

  try {
    const profile = path.join(sandbox, "profile")
    const home = path.join(sandbox, "home")
    const temporary = path.join(sandbox, "tmp")
    const runtime = path.join(sandbox, "runtime")
    const run = await fs.mkdtemp(path.join(project, "harness-real-cli-"))
    try {
      await Promise.all([
        fs.mkdir(home),
        fs.mkdir(temporary),
        fs.mkdir(runtime),
        fs.cp(template, profile, { recursive: true, dereference: true }),
      ])

      const child = Bun.spawn({
        cmd: [process.execPath, "test", "test/harness-real-cli.integration.test.ts"],
        cwd: packageRoot,
        env: environment({ provider, executable, profile, project: run, timeout, home, temporary, runtime }),
        stdin: "inherit",
        stdout: "inherit",
        stderr: "inherit",
      })
      const deadline = setTimeout(() => child.kill("SIGTERM"), timeout + 15_000)
      const force = setTimeout(() => child.kill("SIGKILL"), timeout + 20_000)
      const interrupt = () => child.kill("SIGTERM")
      process.once("SIGINT", interrupt)
      process.once("SIGTERM", interrupt)
      try {
        process.exitCode = await child.exited
      } finally {
        clearTimeout(deadline)
        clearTimeout(force)
        process.off("SIGINT", interrupt)
        process.off("SIGTERM", interrupt)
      }
    } finally {
      await fs.rm(run, { recursive: true, force: true })
    }
  } finally {
    await fs.rm(sandbox, { recursive: true, force: true })
  }
}

function requiredProvider() {
  if (process.env.SUPERCODE_HARNESS_REAL_CLI !== "1")
    throw new Error("Set SUPERCODE_HARNESS_REAL_CLI=1 before running the real CLI harness lane.")
  const provider = process.env.SUPERCODE_HARNESS_REAL_CLI_PROVIDER
  if (provider === "codex" || provider === "claude") return provider
  throw new Error("SUPERCODE_HARNESS_REAL_CLI_PROVIDER must be codex or claude.")
}

async function executablePath() {
  const value = requiredAbsolutePath("SUPERCODE_HARNESS_REAL_CLI_EXECUTABLE")
  try {
    if ((await fs.stat(value)).isFile()) return value
  } catch {
    // Use one redacted failure below rather than revealing a private executable path.
  }
  throw new Error("SUPERCODE_HARNESS_REAL_CLI_EXECUTABLE must name an existing absolute file.")
}

async function markedDirectory(variable: string, filename: string) {
  const value = requiredAbsolutePath(variable)
  try {
    const [stat, contents] = await Promise.all([fs.stat(value), fs.readFile(path.join(value, filename), "utf8")])
    const directory = await fs.realpath(value)
    if (filename === ".supercode-harness-real-cli-profile" && defaultProfile(directory))
      throw new Error("A normal provider profile cannot seed the real CLI lane.")
    if (filename === ".supercode-harness-real-cli-scratch" && inside(directory, repositoryRoot))
      throw new Error("The repository cannot be the real CLI scratch project.")
    if (stat.isDirectory() && contents.trim() === marker) return directory
  } catch {
    // Use one redacted failure below rather than revealing a private profile or project path.
  }
  throw new Error(`${variable} must name an absolute directory marked for this real CLI lane.`)
}

function requiredAbsolutePath(variable: string) {
  const value = process.env[variable]
  if (value && path.isAbsolute(value)) return value
  throw new Error(`${variable} must be an absolute path.`)
}

function timeoutMilliseconds() {
  const value = process.env.SUPERCODE_HARNESS_REAL_CLI_TIMEOUT_MS
  if (value === undefined) return 120_000
  const timeout = Number(value)
  if (Number.isInteger(timeout) && timeout >= 30_000 && timeout <= 300_000) return timeout
  throw new Error("SUPERCODE_HARNESS_REAL_CLI_TIMEOUT_MS must be an integer between 30000 and 300000.")
}

export function environment(
  input: {
    readonly provider: "codex" | "claude"
    readonly executable: string
    readonly profile: string
    readonly project: string
    readonly timeout: number
    readonly home: string
    readonly temporary: string
    readonly runtime: string
  },
  inherited = process.env,
) {
  return {
    ...Object.fromEntries(Object.entries(inherited).filter(([name]) => forward(name))),
    HOME: input.home,
    USERPROFILE: input.home,
    ...windowsHome(input.home),
    APPDATA: path.join(input.home, "AppData", "Roaming"),
    LOCALAPPDATA: path.join(input.home, "AppData", "Local"),
    TEMP: input.temporary,
    TMP: input.temporary,
    TMPDIR: input.temporary,
    XDG_CONFIG_HOME: path.join(input.home, ".config"),
    XDG_DATA_HOME: path.join(input.home, ".local", "share"),
    XDG_CACHE_HOME: path.join(input.home, ".cache"),
    XDG_STATE_HOME: path.join(input.home, ".local", "state"),
    XDG_RUNTIME_DIR: input.runtime,
    SUPERCODE_HARNESS_REAL_CLI: "1",
    SUPERCODE_HARNESS_REAL_CLI_RUNNER: "1",
    SUPERCODE_HARNESS_REAL_CLI_PROVIDER: input.provider,
    SUPERCODE_HARNESS_REAL_CLI_EXECUTABLE: input.executable,
    SUPERCODE_HARNESS_REAL_CLI_PROFILE: input.profile,
    SUPERCODE_HARNESS_REAL_CLI_PROJECT: input.project,
    SUPERCODE_HARNESS_REAL_CLI_TIMEOUT_MS: String(input.timeout),
  }
}

function forward(name: string) {
  if (/^(?:ANTHROPIC|CLAUDE|CODEX)_/i.test(name)) return false
  if (/^SUPERCODE_HARNESS_REAL_CLI_/i.test(name)) return false
  if (
    name === "HOMEDRIVE" ||
    name === "HOMEPATH" ||
    name === "TEMP" ||
    name === "TMP" ||
    name === "TMPDIR" ||
    name === "XDG_RUNTIME_DIR"
  )
    return false
  return !/(?:^|_)(?:API_KEY|AUTHORIZATION|TOKEN|SECRET|PASSWORD|CREDENTIALS?)$/i.test(name)
}

function windowsHome(home: string) {
  if (process.platform !== "win32") return {}
  const root = path.parse(home).root
  return {
    HOMEDRIVE: root.endsWith(path.sep) ? root.slice(0, -path.sep.length) : root,
    HOMEPATH: `${path.sep}${path.relative(root, home)}`,
  }
}

function defaultProfile(directory: string) {
  return [path.join(os.homedir(), ".codex"), path.join(os.homedir(), ".claude")].some((candidate) =>
    samePath(directory, candidate),
  )
}

function samePath(left: string, right: string) {
  const normalized = (value: string) => {
    const resolved = path.resolve(value).replaceAll("\\", "/")
    return process.platform === "win32" ? resolved.toLowerCase() : resolved
  }
  return normalized(left) === normalized(right)
}

function inside(directory: string, root: string) {
  const relative = path.relative(root, directory)
  return relative === "" || (!relative.startsWith("..") && !path.isAbsolute(relative))
}
