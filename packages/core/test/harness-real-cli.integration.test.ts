import { describe, expect } from "bun:test"
import { Effect, References, Schedule } from "effect"
import { sql } from "drizzle-orm"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Environment } from "@supercode/core/environment/index"
import { HarnessConfig } from "@supercode/core/harness/config"
import { HarnessController } from "@supercode/core/harness/controller"
import { HarnessProfile } from "@supercode/core/harness/profile"
import { HarnessProjector } from "@supercode/core/harness/projector"
import { HarnessStore } from "@supercode/core/harness/store"
import { ProjectTable } from "@supercode/core/project/sql"
import { Harness } from "@supercode/schema/harness"
import { Project } from "@supercode/schema/project"
import { AbsolutePath } from "@supercode/schema/schema"
import { SessionID } from "@supercode/schema/session-id"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { hostEnvironmentLayer } from "./fixture/environment"
import { testEffect } from "./lib/effect"

const it = testEffect(
  AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, HarnessProjector.node, HarnessStore.node]), [
    Bus.node.replace(Bus.configured({ persist: false })),
  ]),
)

const realIt = process.env.SUPERCODE_HARNESS_REAL_CLI === "1" ? it.live : it.live.skip

describe("real provider harness CLI", () => {
  realIt("runs one selected provider from an isolated profile and scratch project", () => {
    const input = realCliInput()
    return Effect.gen(function* () {
      const sessionID = SessionID.make(`ses_harness_real_cli_${crypto.randomUUID().replaceAll("-", "")}`)
      const runID = Harness.RunID.make(`hrun_harness_real_cli_${crypto.randomUUID().replaceAll("-", "")}`)
      const db = (yield* Database.Service).db
      const bus = yield* Bus.Service
      const store = yield* HarnessStore.Service
      const settings = launchSettings(input)
      const profileDirectory = HarnessProfile.directoryValidator((yield* Environment.Service).files)

      yield* db
        .insert(ProjectTable)
        .values({ id: Project.ID.global, worktree: AbsolutePath.make(input.project), sandboxes: [] })
        .run()
      yield* db.run(sql`
        INSERT INTO session_v2 (id, project_id, slug, directory, version, time_created, time_updated)
        VALUES (${sessionID}, ${Project.ID.global}, 'harness-real-cli', ${input.project}, 'test', 0, 0)
      `)
      yield* bus.publish(Harness.Event.Bound, { sessionID, provider: input.provider })

      const controller = yield* HarnessController.make({
        store,
        events: { publish: (definition, data) => bus.publish(definition, data).pipe(Effect.asVoid) },
        command: (launch) =>
          HarnessController.launchCommand(launch, settings, input.project, profileDirectory).pipe(
            Effect.flatMap((command) => {
              if (!command || command.environment?.[profileVariable(input.provider)] !== input.profile)
                return Effect.die("The real CLI test did not receive its isolated provider profile.")
              return Effect.succeed(command)
            }),
          ),
      })

      yield* controller.run({
        sessionID,
        id: runID,
        text: "Reply with exactly SUPERCODE_HARNESS_REAL_CLI_OK. Do not use tools or modify files.",
      })
      const snapshot = yield* store.get(sessionID).pipe(
        Effect.repeat({
          until: (value) => value?.lifecycle === "settled" || value?.lifecycle === "recovery-required",
          schedule: Schedule.spaced("250 millis"),
        }),
      )

      expect(snapshot).toMatchObject({
        lifecycle: "settled",
        freshness: "fresh",
        conversation: { provider: input.provider },
        run: { id: runID, dispatch: "acknowledged", status: "succeeded" },
      })
      expect(
        snapshot?.transcript.some(
          (entry) => entry.kind === "output" && entry.text.includes("SUPERCODE_HARNESS_REAL_CLI_OK"),
        ),
      ).toBe(true)
    }).pipe(
      Effect.provide(hostEnvironmentLayer),
      Effect.provideService(References.MinimumLogLevel, "Error"),
      Effect.timeout(`${input.timeout} millis`),
    )
  })
})

function realCliInput() {
  if (process.env.SUPERCODE_HARNESS_REAL_CLI_RUNNER !== "1")
    throw new Error("Run this test through bun run test:harness:real-cli so its home and profile stay isolated.")
  const provider = realCliProvider()
  const executable = process.env.SUPERCODE_HARNESS_REAL_CLI_EXECUTABLE
  const profile = process.env.SUPERCODE_HARNESS_REAL_CLI_PROFILE
  const project = process.env.SUPERCODE_HARNESS_REAL_CLI_PROJECT
  const timeout = Number(process.env.SUPERCODE_HARNESS_REAL_CLI_TIMEOUT_MS)
  if (!executable || !profile || !project || !Number.isInteger(timeout))
    throw new Error("The real CLI lane is missing isolated launch settings.")
  return { provider, executable, profile, project, timeout }
}

function realCliProvider(): Harness.Provider {
  const provider = process.env.SUPERCODE_HARNESS_REAL_CLI_PROVIDER
  if (provider === "codex" || provider === "claude") return provider
  throw new Error("The real CLI lane did not select one provider.")
}

function launchSettings(input: ReturnType<typeof realCliInput>) {
  return {
    enabled: true,
    default: input.provider,
    providers: {
      codex:
        input.provider === "codex"
          ? { enabled: true, executable: input.executable, profile: input.profile }
          : { enabled: false },
      claude:
        input.provider === "claude"
          ? { enabled: true, executable: input.executable, profile: input.profile }
          : { enabled: false },
    },
  } satisfies HarnessConfig.Settings
}

function profileVariable(provider: Harness.Provider) {
  return provider === "codex" ? "CODEX_HOME" : "CLAUDE_CONFIG_DIR"
}
