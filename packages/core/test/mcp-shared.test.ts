import fs from "node:fs/promises"
import path from "node:path"
import { pathToFileURL } from "node:url"
import { expect } from "bun:test"
import { Effect, Layer, Schedule } from "effect"
import { Global } from "@opencode/util/global"
import { LayerNode } from "@opencode/util/effect/layer-node"
import { AppNodeBuilder } from "@opencode/core/effect/app-node-builder"
import { LocationServiceMap } from "@opencode/core/location-services"
import { Location } from "@opencode/core/location"
import { Mcp } from "@opencode/core/mcp/index"
import { Plugin } from "@opencode/core/plugin"
import { AbsolutePath } from "@opencode/core/schema"
import { Database } from "../src/database/database"
import { Bus } from "../src/bus"
import { offlineModels } from "./fixture/models"
import { tmpdirScoped } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"

const where = (mcp: Mcp.Interface) =>
  Effect.gen(function* () {
    yield* Effect.gen(function* () {
      const status = (yield* mcp.servers()).find((server) => server.name === "shared")?.status
      if (status?.status !== "connected") return yield* Effect.fail(status)
    }).pipe(Effect.retry({ times: 500, schedule: Schedule.spaced("20 millis") }))
    const content = (yield* mcp.callTool({ server: "shared", name: "where" })).content[0]
    if (content?.type !== "text") throw new Error("Expected a text result")
    return JSON.parse(content.text) as { pid: number; cwd: string; roots: string[] }
  })

testEffect(Layer.empty).live(
  "runs a global-config MCP server once for every loaded location and stops it with the app",
  () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const [home, config, data, first, second] = ["home", "config", "data", "first", "second"].map((name) =>
        path.join(tmp.path, name),
      )
      yield* Effect.promise(() => Promise.all([home, config, data, first, second].map((dir) => fs.mkdir(dir))))
      yield* Effect.promise(() =>
        Bun.write(
          path.join(config, "opencode.json"),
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
      const app = AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, LocationServiceMap.node]), [
        Global.node.replace(
          Global.layerWith({
            home,
            config,
            data,
            cache: path.join(tmp.path, "cache"),
            state: path.join(tmp.path, "state"),
            tmp: path.join(tmp.path, "tmp"),
          }),
        ),
        offlineModels,
      ])

      const servers = yield* Effect.gen(function* () {
        const locations = yield* LocationServiceMap.Service
        return yield* Effect.forEach([first, second], (directory) =>
          Effect.gen(function* () {
            const plugins = yield* Plugin.Service
            yield* plugins.awaitActivation
            const mcp = yield* Mcp.Service
            return yield* where(mcp)
          }).pipe(
            Effect.provide(locations.get(Location.Ref.make({ directory: AbsolutePath.make(directory) }))),
            Effect.scoped,
          ),
        )
      }).pipe(Effect.provide(app))

      // The second location borrowed the first one's process, which now serves both projects.
      expect(servers[1]?.pid).toBe(servers[0]?.pid)
      expect(servers[1]?.cwd).toBe(home)
      expect(servers[1]?.roots).toEqual([first, second].map((directory) => pathToFileURL(directory).href))
      expect(yield* Effect.try(() => process.kill(servers[0]!.pid, 0)).pipe(Effect.isSuccess)).toBe(false)
    }),
  60_000,
)
