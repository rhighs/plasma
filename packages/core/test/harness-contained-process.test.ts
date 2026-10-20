import fs from "node:fs/promises"
import path from "node:path"
import { describe, expect, test } from "bun:test"
import { Effect, Schedule } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { HarnessConfig } from "@supercode/core/harness/config"
import { HarnessContainedProcess } from "@supercode/core/harness/contained-process"
import { HarnessGuardian } from "@supercode/core/harness/guardian"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"
import { recordingEnvironmentLayer } from "./fixture/environment"
import { tmpdirScoped } from "./fixture/tmpdir"

const input = {
  sessionID: SessionID.make("ses_contained_process"),
  launchID: Harness.LaunchID.make("hlaunch_contained_process"),
  provider: "codex" as const,
}

const waitForFile = (file: string) =>
  Effect.tryPromise(() => fs.readFile(file, "utf8")).pipe(
    Effect.retry({ times: 100, schedule: Schedule.spaced("10 millis") }),
  )

const waitForExit = (pid: number) =>
  Effect.gen(function* () {
    const alive = yield* Effect.try(() => process.kill(pid, 0)).pipe(Effect.isSuccess)
    if (alive) return yield* Effect.fail(new Error(`Process ${pid} is still alive`))
  }).pipe(Effect.retry({ times: 100, schedule: Schedule.spaced("10 millis") }))

const providerTree = (ready: string, descendant: string) =>
  [
    'const fs = require("node:fs")',
    'const { spawn } = require("node:child_process")',
    'const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 60_000)"], { stdio: "ignore" })',
    `fs.writeFileSync(${JSON.stringify(descendant)}, String(child.pid))`,
    `fs.writeFileSync(${JSON.stringify(ready)}, "ready")`,
    "setInterval(() => {}, 60_000)",
  ].join("; ")

const providerThatExits = (ready: string, descendant: string) =>
  [
    'const fs = require("node:fs")',
    'const { spawn } = require("node:child_process")',
    'const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 60_000)"], { stdio: "ignore" })',
    `fs.writeFileSync(${JSON.stringify(descendant)}, String(child.pid))`,
    `fs.writeFileSync(${JSON.stringify(ready)}, "ready")`,
    "process.exit(23)",
  ].join("; ")

describe("HarnessContainedProcess", () => {
  test("spawns only its server-constructed command with a minimal child environment", async () => {
    const spawns: ChildProcess.Command[] = []
    const inherited = process.env.SUPERCODE_HARNESS_SHOULD_NOT_INHERIT
    const inheritedCodexHome = process.env.CODEX_HOME
    const inheritedClaudeConfig = process.env.CLAUDE_CONFIG_DIR
    process.env.SUPERCODE_HARNESS_SHOULD_NOT_INHERIT = "secret"
    process.env.CODEX_HOME = "host-codex-profile"
    process.env.CLAUDE_CONFIG_DIR = "host-claude-profile"

    try {
      const observed = await Effect.runPromise(
        Effect.scoped(
          Effect.gen(function* () {
            const directory = yield* tmpdirScoped("supercode-harness-contained-")
            const output = path.join(directory.path, "environment.json")
            const adapter = yield* HarnessContainedProcess.make({
              command: () => ({
                executable: process.execPath,
                args: [
                  "-e",
                  `require("node:fs").writeFileSync(${JSON.stringify(output)}, JSON.stringify({ configured: process.env.HARNESS_CONFIGURED, codex: process.env.CODEX_HOME, claude: process.env.CLAUDE_CONFIG_DIR, inherited: process.env.SUPERCODE_HARNESS_SHOULD_NOT_INHERIT })); process.exit(23)`,
                ],
                cwd: directory.path,
                environment: { HARNESS_CONFIGURED: "server-owned", CODEX_HOME: "/profiles/codex-isolated" },
              }),
            })
            const owned = yield* adapter.spawn(input)

            expect(Object.keys(owned).toSorted()).toEqual(["stop", "wait"])
            expect(owned).not.toHaveProperty("pid")
            expect(owned).not.toHaveProperty("environment")
            expect(owned).not.toHaveProperty("handle")
            expect(yield* owned.wait).toEqual({ code: 23 })
            return yield* Effect.tryPromise(
              () => Bun.file(output).json() as Promise<Record<string, string | undefined>>,
            )
          }),
        ).pipe(Effect.provide(recordingEnvironmentLayer(spawns))),
      )

      expect(observed).toEqual({ configured: "server-owned", codex: "/profiles/codex-isolated" })
      expect(spawns).toHaveLength(1)
      const command = spawns[0]
      if (!command || !ChildProcess.isStandardCommand(command)) throw new Error("Expected a standard process command")
      expect(command.command).toBe(process.execPath)
      expect(command.args).toEqual(HarnessGuardian.args)
      expect(command.options.extendEnv).toBe(false)
      expect(command.options.env).toMatchObject({ BUN_BE_BUN: "1" })
      expect(command.options.env).not.toHaveProperty("HARNESS_CONFIGURED")
      expect(command.options.env).not.toHaveProperty("SUPERCODE_HARNESS_SHOULD_NOT_INHERIT")
      expect(command.options.env).not.toHaveProperty("CODEX_HOME")
      expect(command.options.env).not.toHaveProperty("CLAUDE_CONFIG_DIR")
      expect(command.options.additionalFds).toMatchObject({
        fd3: { type: "input" },
        fd4: { type: "input" },
        fd5: { type: "input" },
      })
      expect(command.options.stdin).toEqual({ stream: "pipe", endOnDone: false })
      expect(command.options.stdout).toBe("pipe")
      expect(command.options.stderr).toBe("pipe")
      expect(command.options.detached).toBe(process.platform !== "win32")
    } finally {
      if (inherited === undefined) delete process.env.SUPERCODE_HARNESS_SHOULD_NOT_INHERIT
      else process.env.SUPERCODE_HARNESS_SHOULD_NOT_INHERIT = inherited
      if (inheritedCodexHome === undefined) delete process.env.CODEX_HOME
      else process.env.CODEX_HOME = inheritedCodexHome
      if (inheritedClaudeConfig === undefined) delete process.env.CLAUDE_CONFIG_DIR
      else process.env.CLAUDE_CONFIG_DIR = inheritedClaudeConfig
    }
  })

  test("keeps two configured provider profiles isolated across owned children", async () => {
    const spawns: ChildProcess.Command[] = []
    const inheritedCodexHome = process.env.CODEX_HOME
    const inheritedClaudeConfig = process.env.CLAUDE_CONFIG_DIR
    process.env.CODEX_HOME = "host-codex-profile"
    process.env.CLAUDE_CONFIG_DIR = "host-claude-profile"

    try {
      const profiles = await Effect.runPromise(
        Effect.scoped(
          Effect.gen(function* () {
            const directory = yield* tmpdirScoped("supercode-harness-contained-")
            const codexOutput = path.join(directory.path, "codex-environment.json")
            const claudeOutput = path.join(directory.path, "claude-environment.json")
            const adapter = yield* HarnessContainedProcess.make({
              command: (launch) => {
                const profile = launch.provider === "codex" ? "/profiles/codex-isolated" : "/profiles/claude-isolated"
                const environment = HarnessConfig.profileEnvironment(launch.provider, profile)
                if (!environment) throw new Error("Expected a configured provider profile")
                const output = launch.provider === "codex" ? codexOutput : claudeOutput
                return {
                  executable: process.execPath,
                  args: [
                    "-e",
                    `require("node:fs").writeFileSync(${JSON.stringify(output)}, JSON.stringify({ codex: process.env.CODEX_HOME ?? null, claude: process.env.CLAUDE_CONFIG_DIR ?? null }))`,
                  ],
                  cwd: directory.path,
                  environment,
                }
              },
            })
            const codex = yield* adapter.spawn(input)
            const claude = yield* adapter.spawn({
              ...input,
              launchID: Harness.LaunchID.make("hlaunch_contained_process_claude"),
              provider: "claude",
            })
            expect(yield* codex.wait).toEqual({ code: 0 })
            expect(yield* claude.wait).toEqual({ code: 0 })
            return {
              codex: yield* Effect.tryPromise(
                () => Bun.file(codexOutput).json() as Promise<Record<string, string | null>>,
              ),
              claude: yield* Effect.tryPromise(
                () => Bun.file(claudeOutput).json() as Promise<Record<string, string | null>>,
              ),
            }
          }),
        ).pipe(Effect.provide(recordingEnvironmentLayer(spawns))),
      )

      expect(profiles).toEqual({
        codex: { codex: "/profiles/codex-isolated", claude: null },
        claude: { codex: null, claude: "/profiles/claude-isolated" },
      })
      expect(spawns).toHaveLength(2)
      const commands = spawns.map((command) => {
        if (!ChildProcess.isStandardCommand(command)) throw new Error("Expected a standard process command")
        return command
      })
      expect(commands.every((command) => command.args[0] === HarnessGuardian.args[0])).toBe(true)
      expect(commands.every((command) => command.args[1] === HarnessGuardian.args[1])).toBe(true)
      expect(commands.every((command) => command.options.env?.BUN_BE_BUN === "1")).toBe(true)
      expect(commands.every((command) => command.options.env?.CODEX_HOME === undefined)).toBe(true)
      expect(commands.every((command) => command.options.env?.CLAUDE_CONFIG_DIR === undefined)).toBe(true)
      expect(commands.every((command) => command.options.extendEnv === false)).toBe(true)
    } finally {
      if (inheritedCodexHome === undefined) delete process.env.CODEX_HOME
      else process.env.CODEX_HOME = inheritedCodexHome
      if (inheritedClaudeConfig === undefined) delete process.env.CLAUDE_CONFIG_DIR
      else process.env.CLAUDE_CONFIG_DIR = inheritedClaudeConfig
    }
  })

  test("stops only its internally owned child", async () => {
    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-contained-")
          const ready = path.join(directory.path, "ready")
          const adapter = yield* HarnessContainedProcess.make({
            command: () => ({
              executable: process.execPath,
              args: [
                "-e",
                `require("node:fs").writeFileSync(${JSON.stringify(ready)}, "ready"); setInterval(() => {}, 60_000)`,
              ],
              cwd: directory.path,
            }),
            forceKillAfter: "50 millis",
          })
          const owned = yield* adapter.spawn(input)
          yield* waitForFile(ready)
          yield* owned.stop

          expect(yield* owned.wait).toEqual({ code: null })
        }),
      ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
    )
  })

  test("keeps private stdin open while it drains stdout and stderr for the internal bridge", async () => {
    const output: Array<{ readonly stream: "stdout" | "stderr"; readonly text: string }> = []
    let control: HarnessContainedProcess.Control | undefined

    const received = await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-contained-")
          const inputFile = path.join(directory.path, "input")
          const adapter = yield* HarnessContainedProcess.make({
            command: () => ({
              executable: process.execPath,
              args: [
                "-e",
                `const fs = require("node:fs"); process.stdout.write("stdout"); process.stderr.write("stderr"); process.stdin.once("data", (bytes) => { fs.writeFileSync(${JSON.stringify(inputFile)}, bytes); process.exit(0) })`,
              ],
              cwd: directory.path,
            }),
            bridge: {
              started: (_, next) =>
                Effect.sync(() => {
                  control = next
                }),
              output: (_, next) =>
                Effect.sync(() => {
                  output.push({ stream: next.stream, text: new TextDecoder().decode(next.bytes) })
                }),
            },
          })
          const owned = yield* adapter.spawn(input)
          const active = control
          if (!active) return yield* Effect.die(new Error("Expected the internal control bridge"))
          yield* active.write(new TextEncoder().encode("keep-open"))
          expect(yield* owned.wait).toEqual({ code: 0 })
          return yield* waitForFile(inputFile)
        }),
      ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
    )

    expect(received).toBe("keep-open")
    expect(output).toContainEqual({ stream: "stdout", text: "stdout" })
    expect(output).toContainEqual({ stream: "stderr", text: "stderr" })
  })

  test("stops its owned provider tree without targeting an unrelated child", async () => {
    const unrelated = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 60_000)"], {
      stdin: "ignore",
      stdout: "ignore",
      stderr: "ignore",
    })

    try {
      await Effect.runPromise(
        Effect.scoped(
          Effect.gen(function* () {
            const directory = yield* tmpdirScoped("supercode-harness-contained-")
            const ready = path.join(directory.path, "ready")
            const descendant = path.join(directory.path, "descendant")
            const adapter = yield* HarnessContainedProcess.make({
              command: () => ({
                executable: process.execPath,
                args: ["-e", providerTree(ready, descendant)],
                cwd: directory.path,
              }),
              forceKillAfter: "50 millis",
            })
            const owned = yield* adapter.spawn(input)
            yield* waitForFile(ready)
            const descendantPID = Number(yield* waitForFile(descendant))

            yield* owned.stop
            expect(yield* owned.wait).toEqual({ code: null })
            yield* waitForExit(descendantPID)
          }),
        ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
      )

      expect(process.kill(unrelated.pid, 0)).toBe(true)
    } finally {
      unrelated.kill()
      await unrelated.exited
    }
  })

  test("releases its owned provider tree when the server scope closes", async () => {
    const descendantPID = await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-contained-")
          const ready = path.join(directory.path, "ready")
          const descendant = path.join(directory.path, "descendant")
          const adapter = yield* HarnessContainedProcess.make({
            command: () => ({
              executable: process.execPath,
              args: ["-e", providerTree(ready, descendant)],
              cwd: directory.path,
            }),
            forceKillAfter: "50 millis",
          })
          yield* adapter.spawn(input)
          yield* waitForFile(ready)
          return Number(yield* waitForFile(descendant))
        }),
      ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
    )

    await Effect.runPromise(waitForExit(descendantPID))
  })

  test("reaps ignored-stdio descendants when a provider exits normally", async () => {
    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-contained-")
          const ready = path.join(directory.path, "ready")
          const descendant = path.join(directory.path, "descendant")
          const adapter = yield* HarnessContainedProcess.make({
            command: () => ({
              executable: process.execPath,
              args: ["-e", providerThatExits(ready, descendant)],
              cwd: directory.path,
            }),
          })
          const owned = yield* adapter.spawn(input)
          yield* waitForFile(ready)
          const descendantPID = Number(yield* waitForFile(descendant))

          expect(yield* owned.wait).toEqual({ code: 23 })
          yield* waitForExit(descendantPID)
        }),
      ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
    )
  })

  test("releases only its provider tree after forced server loss", async () => {
    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-guardian-loss-")
          const ready = path.join(directory.path, "ready")
          const provider = path.join(directory.path, "provider")
          const descendant = path.join(directory.path, "descendant")
          const unrelated = Bun.spawn([process.execPath, "-e", "setInterval(() => {}, 60_000)"], {
            stdin: "ignore",
            stdout: "ignore",
            stderr: "ignore",
          })
          yield* Effect.addFinalizer(() =>
            Effect.promise(async () => {
              unrelated.kill("SIGKILL")
              await unrelated.exited
            }),
          )
          const server = Bun.spawn(
            [
              process.execPath,
              path.join(import.meta.dir, "fixture", "harness-guardian-server.ts"),
              ready,
              provider,
              descendant,
            ],
            {
              cwd: process.cwd(),
              stdin: "ignore",
              stdout: "ignore",
              stderr: "ignore",
            },
          )
          yield* Effect.addFinalizer(() =>
            Effect.promise(async () => {
              server.kill("SIGKILL")
              await server.exited
            }),
          )
          yield* waitForFile(ready)
          const providerPID = Number(yield* waitForFile(provider))
          const descendantPID = Number(yield* waitForFile(descendant))

          yield* Effect.sync(() => server.kill("SIGKILL"))
          yield* Effect.promise(() => server.exited)
          yield* waitForExit(providerPID)
          yield* waitForExit(descendantPID)

          expect(process.kill(unrelated.pid, 0)).toBe(true)
        }),
      ),
    )
  })

  // Windows terminates an owned descendant tree directly; it has no equivalent graceful group
  // signal, so the cross-platform tree tests above cover its supported containment behavior.
  const interrupt = process.platform === "win32" ? test.skip : test

  interrupt("uses the graceful termination window for an owned child", async () => {
    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-contained-")
          const ready = path.join(directory.path, "ready")
          const settled = path.join(directory.path, "settled")
          const adapter = yield* HarnessContainedProcess.make({
            command: () => ({
              executable: process.execPath,
              args: [
                "-e",
                `const fs = require("node:fs"); fs.writeFileSync(${JSON.stringify(ready)}, "ready"); process.on("SIGTERM", () => { fs.writeFileSync(${JSON.stringify(settled)}, "graceful"); process.exit(0) }); setInterval(() => {}, 60_000)`,
              ],
              cwd: directory.path,
            }),
            forceKillAfter: "50 millis",
          })
          const owned = yield* adapter.spawn(input)
          yield* waitForFile(ready)
          yield* owned.stop

          expect(yield* waitForFile(settled)).toBe("graceful")
          expect(yield* owned.wait).toEqual({ code: 0 })
        }),
      ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
    )
  })

  interrupt("escalates to forced termination for an owned child that ignores graceful shutdown", async () => {
    await Effect.runPromise(
      Effect.scoped(
        Effect.gen(function* () {
          const directory = yield* tmpdirScoped("supercode-harness-contained-")
          const ready = path.join(directory.path, "ready")
          const adapter = yield* HarnessContainedProcess.make({
            command: () => ({
              executable: process.execPath,
              args: [
                "-e",
                `require("node:fs").writeFileSync(${JSON.stringify(ready)}, "ready"); process.on("SIGTERM", () => {}); setInterval(() => {}, 60_000)`,
              ],
              cwd: directory.path,
            }),
            forceKillAfter: "50 millis",
          })
          const owned = yield* adapter.spawn(input)
          yield* waitForFile(ready)
          yield* owned.stop

          expect(yield* owned.wait).toEqual({ code: null })
        }),
      ).pipe(Effect.provide(recordingEnvironmentLayer([]))),
    )
  })
})
