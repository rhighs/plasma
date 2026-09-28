import path from "path"
import { describe, expect } from "bun:test"
import { Effect, Layer, Stream } from "effect"
import { Document, Info } from "@supercode/schema/config"
import { ConfigMCP } from "@supercode/schema/config/mcp"
import type { ServerConfig } from "@supercode/schema/mcp"
import { Config } from "@supercode/core/config"
import { ConfigCompat } from "@supercode/core/config/compat"
import { ConfigMcpPlugin } from "@supercode/core/config/plugin/mcp"
import { Location } from "@supercode/core/location"
import { Mcp } from "@supercode/core/mcp/index"
import { AbsolutePath } from "@supercode/core/schema"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { location } from "../fixture/location"
import { tmpdir } from "../fixture/tmpdir"
import { testEffect } from "../lib/effect"

const it = testEffect(AppNodeBuilder.build(LayerNode.group([FSUtil.node])))

const fixture = async (root: string) => {
  const home = path.join(root, "home")
  const project = path.join(root, "project")
  await Bun.write(
    path.join(home, ".claude.json"),
    JSON.stringify({
      numStartups: 3,
      mcpServers: {
        stdio: {
          type: "stdio",
          command: "npx",
          args: ["-y", "pkg", "${COMPAT_TEST_TOKEN}", "${COMPAT_MISSING:-fallback}"],
          env: { KEY: "${COMPAT_TEST_TOKEN}" },
        },
        bare: { command: "tool" },
        http: { type: "http", url: "https://mcp.test/${COMPAT_TEST_TOKEN}", headers: { Authorization: "Bearer x" } },
        sse: { type: "sse", url: "https://sse.test" },
        ws: { type: "ws", url: "wss://ws.test" },
        shadowed: { command: "claude-version" },
        local: { command: "user-version" },
      },
      projects: {
        [project]: {
          allowedTools: [],
          mcpServers: { local: { command: "local-version" } },
          enabledMcpjsonServers: ["approved"],
          disabledMcpServers: ["bare"],
        },
      },
    }),
  )
  await Bun.write(
    path.join(project, ".mcp.json"),
    JSON.stringify({
      mcpServers: {
        approved: { command: "approved" },
        unapproved: { command: "unapproved" },
      },
    }),
  )
  return { home, project }
}

const provide = (root: string, home: string, project: string) =>
  Effect.provide(
    Layer.mergeAll(
      Layer.succeed(Global.Service, Global.Service.of({ ...Global.make({ config: path.join(root, "global") }), home })),
      Layer.succeed(Location.Service, Location.Service.of(location({ directory: AbsolutePath.make(project) }))),
    ),
  )

describe("ConfigCompat.mcp", () => {
  it.live("maps Claude Code servers and honors project approvals", () =>
    Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
      Effect.flatMap((tmp) =>
        Effect.gen(function* () {
          const dirs = yield* Effect.promise(() => fixture(tmp.path))
          process.env.COMPAT_TEST_TOKEN = "secret"
          const servers = yield* ConfigCompat.mcp().pipe(provide(tmp.path, dirs.home, dirs.project))
          delete process.env.COMPAT_TEST_TOKEN
          expect(Object.fromEntries(servers)).toEqual({
            stdio: new ConfigMCP.Local({
              type: "local",
              command: ["npx", "-y", "pkg", "secret", "fallback"],
              environment: { KEY: "secret" },
            }),
            bare: new ConfigMCP.Local({ type: "local", command: ["tool"], disabled: true }),
            http: new ConfigMCP.Remote({
              type: "remote",
              url: "https://mcp.test/secret",
              headers: { Authorization: "Bearer x" },
            }),
            sse: new ConfigMCP.Remote({ type: "remote", url: "https://sse.test" }),
            shadowed: new ConfigMCP.Local({ type: "local", command: ["claude-version"] }),
            local: new ConfigMCP.Local({ type: "local", command: ["local-version"] }),
            approved: new ConfigMCP.Local({ type: "local", command: ["approved"] }),
          })
        }),
      ),
    ),
  )
})

describe("ConfigMcpPlugin Claude import", () => {
  for (const enabled of [false, true])
    it.live(`imports Claude servers only when enabled (${enabled})`, () =>
      Effect.acquireDisposable(Effect.promise(() => tmpdir())).pipe(
        Effect.flatMap((tmp) =>
          Effect.gen(function* () {
            const dirs = yield* Effect.promise(() => fixture(tmp.path))
            const servers = new Map<string, { config: ServerConfig; global: boolean }>()
            const editor: Mcp.Editor = {
              list: () => [],
              get: () => undefined,
              set: (name, config, opts) => void servers.set(name, { config, global: opts?.global === true }),
              update: () => {},
              remove: (name) => void servers.delete(name),
            }
            const document = new Document({
              type: "document",
              info: new Info({
                compat: { claude: { mcp: enabled } },
                mcp: new ConfigMCP.Info({
                  servers: { shadowed: new ConfigMCP.Local({ type: "local", command: ["supercode-version"] }) },
                }),
              }),
            })
            yield* Effect.scoped(
              ConfigMcpPlugin.register(Stream.empty).pipe(
                Effect.provide(Config.testLayer([document])),
                Effect.provide(
                  Layer.mock(Mcp.Service, {
                    transform: (fn) =>
                      Effect.sync(() => {
                        fn(editor)
                        return { dispose: Effect.void }
                      }),
                    reload: () => Effect.void,
                  }),
                ),
                provide(tmp.path, dirs.home, dirs.project),
              ),
            )
            expect([...servers.keys()].toSorted()).toEqual(
              enabled ? ["approved", "bare", "http", "local", "shadowed", "sse", "stdio"] : ["shadowed"],
            )
            expect(servers.get("shadowed")?.config).toMatchObject({ command: ["supercode-version"] })
          }),
        ),
      ),
    )
})
