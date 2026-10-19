import path from "path"
import { describe, expect } from "bun:test"
import { Effect, Layer } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { Bus } from "@supercode/core/bus"
import { FileAccess } from "@supercode/core/file-access"
import { Location } from "@supercode/core/location"
import { Permission } from "@supercode/core/permission"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { Tool } from "@supercode/core/tool"
import { CodeViewTool } from "@supercode/core/tool/plugin/code-view"
import { CodeView } from "@supercode/schema/code-view"
import { ID, type Payload } from "@supercode/schema/event"
import { location } from "./fixture/location"
import { tmpdirScoped } from "./fixture/tmpdir"
import { it } from "./lib/effect"
import { permissionLayer } from "./lib/permission"
import { executeTool, registerToolPlugin, toolIdentity } from "./lib/tool"

const sessionID = Session.ID.make("ses_code_view_test")

const toolNode = makeLocationNode({
  name: "test/code-view-plugin",
  layer: Layer.effectDiscard(registerToolPlugin(CodeViewTool.Plugin)),
  deps: [Tool.node, FileAccess.node, Permission.node, Bus.node],
})

type Client = (cmd: Payload<typeof CodeView.Event.Command>) => CodeView.Ack["outcome"] | undefined

const withClient = <A, E, R>(
  directory: string,
  client: Client,
  body: (registry: Tool.Interface, sent: Payload<typeof CodeView.Event.Command>[]) => Effect.Effect<A, E, R>,
) => {
  const sent: Payload<typeof CodeView.Event.Command>[] = []
  const listeners: Bus.Subscriber[] = []
  const bus = Layer.mock(Bus.Service, {
    listen: (listener) =>
      Effect.sync(() => {
        listeners.push(listener)
        return Effect.sync(() => void listeners.splice(listeners.indexOf(listener), 1))
      }),
    publish: (definition, data) =>
      Effect.gen(function* () {
        const event = { id: ID.create(), type: definition.type, created: 0, data } as Payload<typeof definition>
        if (definition.type !== CodeView.Event.Command.type) return event
        const cmd = event as unknown as Payload<typeof CodeView.Event.Command>
        sent.push(cmd)
        const outcome = client(cmd)
        if (!outcome) return event
        const ack = {
          id: ID.create(),
          type: CodeView.Event.Acked.type,
          created: 0,
          data: { commandID: cmd.data.commandID, outcome },
        } as Payload<typeof CodeView.Event.Acked>
        yield* Effect.forEach([...listeners], (listener) => listener(ack))
        return event
      }),
  })
  return Effect.gen(function* () {
    return yield* body(yield* Tool.Service, sent)
  }).pipe(
    Effect.provide(
      AppNodeBuilder.build(LayerNode.group([Tool.node, toolNode]), [
        Location.node.replace(
          Layer.succeed(Location.Service, Location.Service.of(location({ directory: AbsolutePath.make(directory) }))),
        ),
        Permission.node.replace(permissionLayer({ assert: () => Effect.void })),
        Bus.node.replace(bus),
      ]),
    ),
  )
}

const call = (input: unknown) => ({
  sessionID,
  ...toolIdentity,
  call: { type: "tool-call" as const, id: "call-code-view", name: "code_view", input },
})

describe("code_view tool", () => {
  it.live("publishes a batched command with revision anchors and reports the client acknowledgement", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const a = path.join(tmp.path, "a.ts")
      const b = path.join(tmp.path, "b.ts")
      yield* Effect.promise(() => Promise.all([Bun.write(a, "const a = 1\n"), Bun.write(b, "const b = 2\n")]))
      yield* withClient(
        tmp.path,
        () => "applied",
        (registry, sent) =>
          Effect.gen(function* () {
            const res = yield* executeTool(
              registry,
              call({
                ops: [
                  { action: "open", path: a, line: 1, endLine: 1, focus: false },
                  { action: "open", path: "b.ts", placement: "split" },
                ],
                reason: "compare",
              }),
            )
            expect(res.status).toBe("completed")
            expect(res.output.delivery).toBe("applied")
            expect(res.output.anchors.map((item: { path: string }) => item.path)).toEqual([a, b])
            expect(sent).toHaveLength(1)
            expect(sent[0].data.sessionID).toBe(sessionID)
            expect(sent[0].data.reason).toBe("compare")
            expect(sent[0].data.ops[1]).toMatchObject({ action: "open", placement: "split" })
            expect(res.output.anchors[0].revision).toHaveLength(16)
          }),
      )
    }),
  )

  it.live("reports a deferred client outcome without claiming the code is visible", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const a = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(a, "x\n"))
      yield* withClient(
        tmp.path,
        () => "deferred",
        (registry) =>
          Effect.gen(function* () {
            const res = yield* executeTool(registry, call({ ops: [{ action: "open", path: a }] }))
            expect(res.output.delivery).toBe("deferred")
            expect(JSON.stringify(res.content)).toContain("did not show")
          }),
      )
    }),
  )

  it.live("rejects the whole batch when an anchor revision is stale, without publishing", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const a = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(a, "x\n"))
      yield* withClient(
        tmp.path,
        () => "applied",
        (registry, sent) =>
          Effect.gen(function* () {
            const res = yield* executeTool(
              registry,
              call({ ops: [{ action: "open", path: a, revision: "0000000000000000" }, { action: "restore" }] }),
            )
            expect(res.status).toBe("error")
            expect(JSON.stringify(res.error)).toContain("changed since revision")
            expect(sent).toHaveLength(0)
          }),
      )
    }),
  )

  it.live(
    "states that no client acknowledged when nothing answers",
    () =>
      Effect.gen(function* () {
        const tmp = yield* tmpdirScoped()
        const a = path.join(tmp.path, "a.ts")
        yield* Effect.promise(() => Bun.write(a, "x\n"))
        yield* withClient(
          tmp.path,
          () => undefined,
          (registry, sent) =>
            Effect.gen(function* () {
              const res = yield* executeTool(registry, call({ ops: [{ action: "open", path: a }] }))
              expect(res.output.delivery).toBe("unacknowledged")
              expect(JSON.stringify(res.content)).toContain("no connected client acknowledged")
              expect(sent).toHaveLength(1)
            }),
        )
      }),
    10_000,
  )
})
