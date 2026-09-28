import { expect } from "bun:test"
import { Deferred, Effect, Fiber, Layer } from "effect"
import { ChildProcessSpawner } from "effect/unstable/process"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Config } from "@supercode/core/config"
import { Environment } from "@supercode/core/environment/index"
import { Location } from "@supercode/core/location"
import { Shell } from "@supercode/core/shell"
import { Global } from "@supercode/util/global"
import { hostEnvironmentLayer } from "./fixture/environment"
import { tempGlobalLayer } from "./fixture/global"
import { tempLocationLayer } from "./fixture/location"
import { it } from "./lib/effect"

const alive = (pid: number) => {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

const exited = (pid: number) =>
  Effect.gen(function* () {
    const deadline = Date.now() + 3_000
    while (alive(pid)) {
      if (Date.now() > deadline) return false
      yield* Effect.sleep("20 millis")
    }
    return true
  })

const live = process.platform === "win32" ? it.live.skip : it.live

live("kills a command whose create is interrupted before its ID is returned", () =>
  Effect.gen(function* () {
    const spawned = yield* Deferred.make<number>()
    const handoff = yield* Deferred.make<void>()
    // The real process starts, then the handoff to create stalls, as a slow output file open would.
    const environment = Layer.effect(
      Environment.Service,
      Effect.gen(function* () {
        const host = yield* Environment.Service
        return Environment.Service.of({
          ...host,
          spawner: ChildProcessSpawner.make((command) =>
            host.spawner.spawn(command).pipe(
              Effect.tap((handle) => Deferred.succeed(spawned, handle.pid)),
              Effect.tap(() => Deferred.await(handoff)),
            ),
          ),
        })
      }),
    ).pipe(Layer.provide(hostEnvironmentLayer))

    yield* Effect.gen(function* () {
      const shell = yield* Shell.Service
      const creating = yield* shell.create({ shell: "sh", command: "sleep 60", timeout: 0 }).pipe(Effect.forkChild)
      const pid = yield* Deferred.await(spawned)
      expect(alive(pid)).toBe(true)

      yield* Fiber.interrupt(creating)
      yield* Deferred.succeed(handoff, undefined)

      expect(yield* exited(pid)).toBe(true)
      expect(yield* shell.list()).toEqual([])
    }).pipe(
      Effect.provide(
        AppNodeBuilder.build(Shell.node, [
          Location.node.replace(tempLocationLayer),
          Global.node.replace(tempGlobalLayer),
          Config.node.replace(Config.testLayer()),
          Environment.node.replace(environment),
        ]),
      ),
    )
  }),
)
