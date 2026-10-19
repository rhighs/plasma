import { describe, expect } from "bun:test"
import path from "path"
import { Effect, Layer } from "effect"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Environment } from "@supercode/core/environment/index"
import { FileAccess } from "@supercode/core/file-access"
import { Location } from "@supercode/core/location"
import { Lsp } from "@supercode/core/lsp"
import { Permission } from "@supercode/core/permission"
import { Ripgrep } from "@supercode/core/ripgrep"
import { AbsolutePath } from "@supercode/core/schema"
import { Session } from "@supercode/core/session"
import { Tool } from "@supercode/core/tool"
import { LspTool } from "@supercode/core/tool/plugin/lsp"
import { location } from "./fixture/location"
import { tmpdirScoped } from "./fixture/tmpdir"
import { it } from "./lib/effect"
import { permissionLayer } from "./lib/permission"
import { executeTool, registerToolPlugin, toolIdentity } from "./lib/tool"

const server = path.join(import.meta.dir, "fixture", "lsp-server.ts")
const sessionID = Session.ID.make("ses_lsp_tool_test")

const lspToolNode = makeLocationNode({
  name: "test/lsp-tool-plugin",
  layer: Layer.effectDiscard(registerToolPlugin(LspTool.Plugin)),
  deps: [Tool.node, Lsp.node, Location.node, FileAccess.node, Permission.node],
})

const withTools = <A, E, R>(
  directory: string,
  body: (registry: Tool.Interface, lsp: Lsp.Interface) => Effect.Effect<A, E, R>,
) =>
  Effect.gen(function* () {
    return yield* body(yield* Tool.Service, yield* Lsp.Service)
  }).pipe(
    Effect.provide(
      AppNodeBuilder.build(LayerNode.group([Tool.node, Lsp.node, Environment.node, Ripgrep.node, lspToolNode]), [
        Location.node.replace(
          Layer.succeed(Location.Service, Location.Service.of(location({ directory: AbsolutePath.make(directory) }))),
        ),
        Permission.node.replace(permissionLayer({ assert: () => Effect.void })),
      ]),
    ),
  )

const call = (input: unknown) => ({
  sessionID,
  ...toolIdentity,
  call: { type: "tool-call" as const, id: "call-lsp", name: "lsp", input },
})

const configure = (lsp: Lsp.Interface, mode: string, extensions = [".ts"]) =>
  lsp.transform((editor) => editor.set({ name: "fake", extensions, command: [process.execPath, server, mode] }))

describe("lsp tool", () => {
  it.live("answers definition, references and symbols from the language server and tracks document versions", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const file = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(file, "const foo = 1\nfoo\n"))
      yield* withTools(tmp.path, (registry, lsp) =>
        Effect.gen(function* () {
          yield* configure(lsp, "full")
          const def = yield* executeTool(registry, call({ op: "definition", path: file, line: 2, character: 1 }))
          expect(def.status).toBe("completed")
          expect(def.output).toMatchObject({ backend: "lsp", semantic: true, server: "fake" })
          expect(def.output.items).toEqual([{ path: file, line: 1, character: 7 }])

          const first = yield* executeTool(registry, call({ op: "references", path: file, line: 2, character: 1 }))
          expect(first.output.items[0].line).toBe(2)
          yield* Effect.promise(() => Bun.write(file, "const foo = 2\nfoo\n"))
          const second = yield* executeTool(registry, call({ op: "references", path: file, line: 2, character: 1 }))
          expect(second.output.items[0].line).toBe(3)
          expect(second.output.revision).not.toBe(first.output.revision)

          const syms = yield* executeTool(registry, call({ op: "symbols", path: file, line: 1, character: 1 }))
          expect(syms.output.items.map((item: { name: string }) => item.name)).toEqual(["outer", "inner"])
        }),
      )
    }),
  )

  it.live("analyses an unsaved buffer instead of the file on disk and revisions its text", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const file = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(file, "const foo = 1\n"))
      yield* withTools(tmp.path, (_registry, lsp) =>
        Effect.gen(function* () {
          yield* configure(lsp, "full")
          const disk = yield* lsp.query({ op: "references", file, line: 1, character: 7 })
          const buf = yield* lsp.query({ op: "references", file, line: 1, character: 7, text: "const foo = 1\nfoo\n" })
          expect(buf.revision).not.toBe(disk.revision)
          const stale = yield* lsp
            .query({ op: "references", file, line: 1, character: 7, text: "x", revision: disk.revision })
            .pipe(Effect.flip)
          expect(stale._tag).toBe("Lsp.StaleError")
        }),
      )
    }),
  )

  it.live("rejects a stale revision", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const file = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(file, "const foo = 1\n"))
      yield* withTools(tmp.path, (registry, lsp) =>
        Effect.gen(function* () {
          yield* configure(lsp, "full")
          const first = yield* executeTool(registry, call({ op: "definition", path: file, line: 1, character: 7 }))
          yield* Effect.promise(() => Bun.write(file, "const bar = 1\n"))
          const stale = yield* executeTool(
            registry,
            call({ op: "definition", path: file, line: 1, character: 7, revision: first.output.revision }),
          )
          expect(stale.status).toBe("error")
          expect(JSON.stringify(stale.error)).toContain("changed since revision")
        }),
      )
    }),
  )

  it.live("labels text matches when the server lacks the operation or none is configured", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const file = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(file, "const foo = 1\nfoo\n"))
      yield* withTools(tmp.path, (registry, lsp) =>
        Effect.gen(function* () {
          const unconfigured = yield* executeTool(
            registry,
            call({ op: "references", path: file, line: 2, character: 1 }),
          )
          expect(unconfigured.output).toMatchObject({ backend: "text", semantic: false })
          expect(unconfigured.output.items.map((item: { line: number }) => item.line)).toEqual([1, 2])
          expect(JSON.stringify(unconfigured.content)).toContain("not semantically verified")

          yield* configure(lsp, "defs-only")
          expect(yield* lsp.capabilities(file)).toEqual({
            server: "fake",
            definition: true,
            references: false,
            symbols: false,
          })
          const refs = yield* executeTool(registry, call({ op: "references", path: file, line: 2, character: 1 }))
          expect(refs.output).toMatchObject({ backend: "text", semantic: false })
          expect(refs.output.reason).toContain("does not support references")
          const def = yield* executeTool(registry, call({ op: "definition", path: file, line: 2, character: 1 }))
          expect(def.output).toMatchObject({ backend: "lsp", semantic: true })
        }),
      )
    }),
  )

  it.live("falls back to text when the server cannot start", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const file = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(file, "const foo = 1\nfoo\n"))
      yield* withTools(tmp.path, (registry, lsp) =>
        Effect.gen(function* () {
          yield* lsp.transform((editor) =>
            editor.set({ name: "broken", extensions: [".ts"], command: ["/nonexistent/lsp-binary"] }),
          )
          const res = yield* executeTool(registry, call({ op: "definition", path: file, line: 2, character: 1 }))
          expect(res.output).toMatchObject({ backend: "text", semantic: false })
          expect(res.output.reason).toContain("broken failed to answer")
        }),
      )
    }),
  )

  it.live("falls back to text when the server emits a malformed frame", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const file = path.join(tmp.path, "a.ts")
      yield* Effect.promise(() => Bun.write(file, "const foo = 1\nfoo\n"))
      yield* withTools(tmp.path, (registry, lsp) =>
        Effect.gen(function* () {
          yield* configure(lsp, "garbage")
          const res = yield* executeTool(registry, call({ op: "definition", path: file, line: 2, character: 1 }))
          expect(res.output).toMatchObject({ backend: "text", semantic: false })
          expect(res.output.reason).toContain("fake failed to answer")
        }),
      )
    }),
  )
})
