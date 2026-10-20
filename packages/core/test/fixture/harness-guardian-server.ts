import { Effect } from "effect"
import { HarnessContainedProcess } from "@supercode/core/harness/contained-process"
import { Harness } from "@supercode/schema/harness"
import { SessionID } from "@supercode/schema/session-id"
import { hostEnvironmentLayer } from "./environment"

const [ready, provider, descendant] = process.argv.slice(2)

if (!ready || !provider || !descendant) throw new Error("Expected harness guardian fixture paths.")

await Effect.runPromise(
  Effect.scoped(
    Effect.gen(function* () {
      const adapter = yield* HarnessContainedProcess.make({
        command: () => ({
          executable: process.execPath,
          args: [
            "-e",
            [
              'const fs = require("node:fs")',
              'const { spawn } = require("node:child_process")',
              'const child = spawn(process.execPath, ["-e", "setInterval(() => {}, 60_000)"], { stdio: "ignore" })',
              `fs.writeFileSync(${JSON.stringify(provider)}, String(process.pid))`,
              `fs.writeFileSync(${JSON.stringify(descendant)}, String(child.pid))`,
              `fs.writeFileSync(${JSON.stringify(ready)}, "ready")`,
              "setInterval(() => {}, 60_000)",
            ].join("; "),
          ],
          cwd: process.cwd(),
        }),
        forceKillAfter: "50 millis",
      })
      yield* adapter.spawn({
        sessionID: SessionID.make("ses_harness_guardian_server"),
        launchID: Harness.LaunchID.make("hlaunch_harness_guardian_server"),
        provider: "codex",
      })
      yield* Effect.never
    }).pipe(Effect.provide(hostEnvironmentLayer)),
  ),
)
