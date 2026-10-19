import { describe, expect, setDefaultTimeout } from "bun:test"
import { Effect, Layer } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Bus } from "@supercode/core/bus"
import { Database } from "@supercode/core/database/database"
import { FSUtil } from "@supercode/util/fs-util"
import { FileAccess } from "@supercode/core/file-access"
import { AbsolutePath } from "@supercode/core/schema"
import { Location } from "@supercode/core/location"
import { LocationServiceMap } from "@supercode/core/location-service-map"
import { Permission } from "@supercode/core/permission"
import { Plugin } from "@supercode/core/plugin"
import { PluginSupervisor } from "@supercode/core/plugin/supervisor"
import { Session } from "@supercode/core/session"
import { SessionExecution } from "@supercode/core/session/execution"
import { Shell } from "@supercode/core/shell"
import { Tool } from "@supercode/core/tool"
import { WatchTool } from "@supercode/core/tool/plugin/watch"
import { Watch } from "@supercode/core/watch"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { filesystem } from "@supercode/util/effect/app-node-platform"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Global } from "@supercode/util/global"
import { tempGlobalLayer } from "./fixture/global"
import { offlineModels } from "./fixture/models"
import { tmpdir } from "./fixture/tmpdir"
import { testEffect } from "./lib/effect"
import { permissionLayer } from "./lib/permission"
import { executeTool, registerToolPlugin, toolIdentity } from "./lib/tool"

// The tool registry boots a real Location, so start waits for cold plugin activation.
setDefaultTimeout(20_000)

const assertions: Permission.AssertInput[] = []

const permission = permissionLayer({
  assert: (input) => Effect.sync(() => assertions.push(input)),
})

const watchPluginSupervisor = makeLocationNode({
  name: "test/watch-plugins",
  layer: Layer.effectDiscard(registerToolPlugin(WatchTool.Plugin)),
  deps: [FileAccess.node, Permission.node, Session.node, Shell.node, Tool.node, Watch.node],
})

const nodes = LayerNode.group([
  Database.node,
  Bus.node,
  Session.node,
  SessionExecution.node,
  LocationServiceMap.node,
  filesystem,
  FSUtil.node,
  Global.node,
])

const it = testEffect(
  AppNodeBuilder.build(nodes, [
    SessionExecution.node.replace(SessionExecution.noopLayer),
    Permission.node.replace(permission),
    Global.node.replace(tempGlobalLayer),
    offlineModels,
    PluginSupervisor.node.replace(watchPluginSupervisor),
  ]),
)

const withSession = <A, E, R>(
  directory: string,
  body: (registry: Tool.Interface, sessionID: Session.ID) => Effect.Effect<A, E, R>,
) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const location = Location.Ref.make({ directory: AbsolutePath.make(directory) })
    const session = yield* sessions.create({ title: "watch tool test", location })
    const locations = yield* LocationServiceMap.Service
    return yield* Effect.gen(function* () {
      const plugins = yield* Plugin.Service
      yield* plugins.awaitActivation
      const registry = yield* Tool.Service
      return yield* body(registry, session.id)
    }).pipe(Effect.provide(locations.get(location)), Effect.ensuring(locations.invalidate(location)))
  })

const call = (
  sessionID: Session.ID,
  input: typeof WatchTool.Input.Type,
  id: string,
): Parameters<Tool.Snapshot["execute"]>[0] => ({
  sessionID,
  ...toolIdentity,
  call: { type: "tool-call" as const, id, name: "watch", input },
})

describe("watch tool", () => {
  it.live("starts, lists, inspects and stops a watcher through the real registry", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          assertions.length = 0
          return yield* withSession(tmp.path, (registry, sessionID) =>
            Effect.gen(function* () {
              const started = yield* executeTool(
                registry,
                call(sessionID, { action: "start", command: "printf 'boot ok\\n'; sleep 5" }, "call-watch-start"),
              )
              expect(started.status).toBe("completed")
              const id = String(started.output?.id)
              expect(id).toStartWith("wch_")
              expect(started.output).toMatchObject({ count: 1, state: "running" })
              expect(assertions).toMatchObject([
                { action: "watch", resources: ["printf 'boot ok\\n'; sleep 5"], sessionID },
              ])

              const listed = yield* executeTool(registry, call(sessionID, { action: "list" }, "call-watch-list"))
              expect(listed.status).toBe("completed")
              expect(listed.output).toMatchObject({ count: 1 })
              expect(listed.content?.[0]).toMatchObject({
                type: "text",
                text: expect.stringContaining(`${id} [running]`),
              })

              const stopped = yield* executeTool(registry, call(sessionID, { action: "stop", id }, "call-watch-stop"))
              expect(stopped.status).toBe("completed")
              expect(stopped.output).toMatchObject({ count: 1, id, state: "stopped" })

              const status = yield* executeTool(
                registry,
                call(sessionID, { action: "status", id }, "call-watch-status"),
              )
              expect(status.status).toBe("completed")
              expect(status.content?.[0]).toMatchObject({
                type: "text",
                text: expect.stringContaining(`${id} [stopped]`),
              })
            }),
          )
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]().then(() => undefined)),
    ),
  )

  it.live("reports an invalid pattern and an unknown watcher as tool failures", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          assertions.length = 0
          return yield* withSession(tmp.path, (registry, sessionID) =>
            Effect.gen(function* () {
              const invalid = yield* executeTool(
                registry,
                call(sessionID, { action: "start", command: "sleep 1", pattern: "(" }, "call-watch-invalid"),
              )
              expect(invalid).toMatchObject({
                status: "error",
                error: { message: expect.stringContaining("Invalid regular expression: (") },
              })

              const missing = yield* executeTool(
                registry,
                call(sessionID, { action: "status", id: "wch_missing" }, "call-watch-missing"),
              )
              expect(missing).toMatchObject({
                status: "error",
                error: { message: expect.stringContaining("Watcher not found: wch_missing") },
              })
            }),
          )
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]().then(() => undefined)),
    ),
  )

  it.live("asserts the workflow permission and rejects subagent sessions when a workflow is set", () =>
    Effect.acquireUseRelease(
      Effect.promise(() => tmpdir()),
      (tmp) =>
        Effect.gen(function* () {
          assertions.length = 0
          const sessions = yield* Session.Service
          return yield* withSession(tmp.path, (registry, sessionID) =>
            Effect.gen(function* () {
              const started = yield* executeTool(
                registry,
                call(sessionID, { action: "start", command: "sleep 5", workflow: "audit" }, "call-watch-wf"),
              )
              expect(started.status).toBe("completed")
              expect(assertions).toMatchObject([
                { action: "watch", resources: ["sleep 5"], sessionID },
                { action: "workflow", resources: ["audit"], sessionID },
              ])
              yield* executeTool(
                registry,
                call(sessionID, { action: "stop", id: String(started.output?.id) }, "call-watch-wf-stop"),
              )

              const child = yield* sessions.create({ title: "child", parentID: sessionID })
              assertions.length = 0
              const denied = yield* executeTool(
                registry,
                call(child.id, { action: "start", command: "sleep 5", workflow: "audit" }, "call-watch-wf-child"),
              )
              expect(denied).toMatchObject({
                status: "error",
                error: { message: expect.stringContaining("Only a top-level session can start a workflow.") },
              })
              expect(assertions.some((a) => a.action === "workflow")).toBe(false)
            }),
          )
        }),
      (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]().then(() => undefined)),
    ),
  )
})
