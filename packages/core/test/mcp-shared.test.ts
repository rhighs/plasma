import fs from "node:fs/promises"
import path from "node:path"
import { pathToFileURL } from "node:url"
import { expect } from "bun:test"
import { Effect, Layer, Schedule } from "effect"
import { Global } from "@supercode/util/global"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LocationServiceMap } from "@supercode/core/location-services"
import { Location } from "@supercode/core/location"
import { Mcp } from "@supercode/core/mcp/index"
import { Plugin } from "@supercode/core/plugin"
import { AbsolutePath } from "@supercode/core/schema"
import { Database } from "../src/database/database"
import { Bus } from "../src/bus"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const setup = (root: string) =>
  Effect.gen(function* () {
    const [home, config, data, first, second] = ["home", "config", "data", "first", "second"].map((name) =>
      path.join(root, name),
    )
    yield* Effect.promise(() => Promise.all([home, config, data, first, second].map((dir) => fs.mkdir(dir))))
    const app = AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, LocationServiceMap.node]), [
      Global.node.replace(
        Global.layerWith({
          home,
          config,
          data,
          cache: path.join(root, "cache"),
          state: path.join(root, "state"),
          tmp: path.join(root, "tmp"),
        }),
      ),
      offlineModels,
    ])
    return { home, config, first, second, app }
  })

const withMcp = <A, E>(directory: string, use: (mcp: Mcp.Interface) => Effect.Effect<A, E>) =>
  Effect.gen(function* () {
    const locations = yield* LocationServiceMap.Service
    return yield* Effect.gen(function* () {
      const plugins = yield* Plugin.Service
      yield* plugins.awaitActivation
      return yield* use(yield* Mcp.Service)
    }).pipe(
      Effect.provide(locations.get(Location.Ref.make({ directory: AbsolutePath.make(directory) }))),
      Effect.scoped,
    )
  })

const connected = (mcp: Mcp.Interface, name: string) =>
  Effect.gen(function* () {
    const status = (yield* mcp.servers()).find((server) => server.name === name)?.status
    if (status?.status !== "connected") return yield* Effect.fail(status)
  }).pipe(Effect.retry({ times: 500, schedule: Schedule.spaced("20 millis") }))

const where = (mcp: Mcp.Interface) =>
  Effect.gen(function* () {
    yield* connected(mcp, "shared")
    const content = (yield* mcp.callTool({ server: "shared", name: "where" })).content[0]
    if (content?.type !== "text") throw new Error("Expected a text result")
    return JSON.parse(content.text) as { pid: number; cwd: string; roots: string[] }
  })

const alive = (pid: number) => Effect.try(() => process.kill(pid, 0)).pipe(Effect.isSuccess)

testEffect(Layer.empty).live(
  "runs a global-config MCP server once for every loaded location and stops it with the app",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const { home, config, first, second, app } = yield* setup(tmp.path)
      yield* Effect.promise(() =>
        Bun.write(
          path.join(config, "supercode.json"),
          JSON.stringify({
            mcp: {
              servers: {
                shared: {
                  type: "local",
                  command: [process.execPath, path.join(import.meta.dir, "fixture/mcp-roots.ts")],
                },
              },
            },
          }),
        ),
      )

      const servers = yield* Effect.forEach([first, second], (directory) => withMcp(directory, where)).pipe(
        Effect.provide(app),
      )

      // The second location borrowed the first one's process, which now serves both projects.
      expect(servers[1]?.pid).toBe(servers[0]?.pid)
      expect(servers[1]?.cwd).toBe(home)
      expect(servers[1]?.roots).toEqual([first, second].map((directory) => pathToFileURL(directory).href))
      expect(yield* alive(servers[0]!.pid)).toBe(false)
    }),
  60_000,
)

const testShutdown = process.platform === "win32" ? testEffect(Layer.empty).live.skip : testEffect(Layer.empty).live
testShutdown(
  "stops every location's MCP servers at app shutdown within the service killer's grace",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const { first, second, app } = yield* setup(tmp.path)
      const directories = [first, second]
      yield* Effect.forEach(directories, (directory) =>
        Effect.promise(() =>
          Bun.write(
            path.join(directory, "supercode.json"),
            JSON.stringify({
              mcp: {
                servers: {
                  stubborn: {
                    type: "local",
                    command: [process.execPath, path.join(import.meta.dir, "fixture/mcp-stubborn.ts")],
                    environment: { MCP_PID_FILE: path.join(directory, "pid") },
                  },
                },
              },
            }),
          ),
        ),
      )

      const started = yield* Effect.forEach(directories, (directory) =>
        withMcp(directory, (mcp) => connected(mcp, "stubborn")),
      ).pipe(Effect.andThen(Effect.sync(() => Date.now())), Effect.provide(app))
      const elapsed = Date.now() - started

      const pids = yield* Effect.forEach(directories, (directory) =>
        Effect.promise(() => fs.readFile(path.join(directory, "pid"), "utf8")).pipe(Effect.map(Number)),
      )
      yield* Effect.addFinalizer(() =>
        Effect.forEach(pids, (pid) => Effect.try(() => process.kill(pid, "SIGKILL")).pipe(Effect.ignore)),
      )
      expect(pids).toHaveLength(2)
      expect(yield* Effect.filter(pids, alive)).toEqual([])
      // Each location takes about 2s to stop a server that ignores EOF and SIGTERM. The standalone server is
      // SIGKILLed 3s after SIGTERM, so locations closing one after another would orphan the later servers.
      expect(elapsed).toBeLessThan(3_000)
    }),
  60_000,
)
