export * as ConfigCompat from "./compat.js"

import path from "path"
import { Effect, Option, Schema } from "effect"
import type { Entry } from "@supercode/schema/config"
import { ConfigMCP } from "@supercode/schema/config/mcp"
import type { ServerConfig } from "@supercode/schema/mcp"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import { Config } from "../config.js"
import { Location } from "../location.js"
import { AbsolutePath } from "../schema.js"

export interface Roots {
  readonly skills: readonly AbsolutePath[]
  readonly commands: readonly { readonly path: AbsolutePath; readonly claude: boolean }[]
}

export interface Layout {
  readonly global: Roots
  readonly project: Roots
}

export const none: Config.CompatibilityRoots = { claude: [], agents: [], opencode: [] }

export const empty: Layout = { global: { skills: [], commands: [] }, project: { skills: [], commands: [] } }

export const enabled = (entries: readonly Entry[], key: "skills" | "mcp") =>
  Config.latest(entries, "compat")?.claude?.[key] === true

// Lowest to highest precedence within each scope: Claude plugins, Claude, OpenCode, then agent-agnostic `.agents`.
export const layout = Effect.fn("ConfigCompat.layout")(function* (
  roots: Config.CompatibilityRoots,
  entries: readonly Entry[],
) {
  const fs = yield* FSUtil.Service
  const global = yield* Global.Service
  const location = yield* Location.Service
  const xdg = path.dirname(global.config)
  const globals = new Set([
    path.join(global.home, ".claude"),
    path.join(global.home, ".agents"),
    path.join(xdg, "agents"),
    path.join(xdg, "opencode"),
  ])
  const claude = enabled(entries, "skills") ? roots.claude : []
  const plugins = claude.length ? yield* claudePlugins(fs, global.home, claude, location.directory) : []
  const scope = (keep: (root: string) => boolean): Roots => {
    const claudeRoots = claude.filter(keep)
    const opencodeRoots = roots.opencode.filter(keep)
    const pluginRoots = keep(path.join(global.home, ".claude")) ? plugins : []
    return {
      skills: [
        ...[...pluginRoots, ...claudeRoots].map((root) => join(root, "skills")),
        ...opencodeRoots.flatMap((root) => [join(root, "skill"), join(root, "skills")]),
        ...roots.agents.filter(keep).map((root) => join(root, "skills")),
      ],
      commands: [
        ...[...pluginRoots, ...claudeRoots].map((root) => ({ path: AbsolutePath.make(root), claude: true })),
        ...opencodeRoots.map((root) => ({ path: root, claude: false })),
      ],
    }
  }
  return {
    global: scope((root) => globals.has(root)),
    project: scope((root) => !globals.has(root)),
  } satisfies Layout
})

export const mcp = Effect.fn("ConfigCompat.mcp")(function* () {
  const fs = yield* FSUtil.Service
  const global = yield* Global.Service
  const location = yield* Location.Service
  const directories = [...new Set([location.project.directory, location.directory])]
  const user = Option.getOrUndefined(decodeClaudeJson(yield* read(fs, path.join(global.home, ".claude.json"))))
  const projects = directories.flatMap((dir) => {
    const item = user?.projects?.[dir]
    return item ? [item] : []
  })
  const settings = yield* Effect.forEach(
    directories.flatMap((dir) => [
      path.join(dir, ".claude", "settings.json"),
      path.join(dir, ".claude", "settings.local.json"),
    ]),
    (file) => read(fs, file).pipe(Effect.map((text) => Option.getOrUndefined(decodeSettings(text)))),
  ).pipe(Effect.map((items) => items.filter((item) => item !== undefined)))
  const approved = new Set([
    ...projects.flatMap((item) => item.enabledMcpjsonServers ?? []),
    ...settings.flatMap((item) => item.enabledMcpjsonServers ?? []),
  ])
  const rejected = new Set([
    ...projects.flatMap((item) => item.disabledMcpjsonServers ?? []),
    ...settings.flatMap((item) => item.disabledMcpjsonServers ?? []),
  ])
  const all = settings.some((item) => item.enableAllProjectMcpServers === true)
  const disabled = new Set(projects.flatMap((item) => item.disabledMcpServers ?? []))
  const shared = yield* Effect.forEach(directories, (dir) =>
    read(fs, path.join(dir, ".mcp.json")).pipe(
      Effect.map((text) => Option.getOrUndefined(decodeMcpJson(text))?.mcpServers ?? {}),
    ),
  )
  const servers = new Map<string, ServerConfig>()
  const add = (items: Record<string, unknown> | undefined, allow: (name: string) => boolean) => {
    for (const [name, item] of Object.entries(items ?? {})) {
      if (!allow(name)) continue
      const server = convert(item, disabled.has(name))
      if (server) servers.set(name, server)
    }
  }
  add(user?.mcpServers, () => true)
  for (const items of shared) add(items, (name) => !rejected.has(name) && (all || approved.has(name)))
  for (const item of projects) add(item.mcpServers, () => true)
  return servers
})

function join(root: string, name: string) {
  return AbsolutePath.make(path.join(root, name))
}

function read(fs: FSUtil.Interface, file: string) {
  return fs.readFileStringSafe(file).pipe(Effect.orElseSucceed(() => undefined))
}

const claudePlugins = Effect.fnUntraced(function* (
  fs: FSUtil.Interface,
  home: string,
  roots: readonly string[],
  directory: string,
) {
  const installed = Option.getOrUndefined(
    decodeInstalled(yield* read(fs, path.join(home, ".claude", "plugins", "installed_plugins.json"))),
  )
  if (!installed) return []
  const files = [
    path.join(home, ".claude", "settings.json"),
    ...roots
      .filter((root) => root !== path.join(home, ".claude"))
      .flatMap((root) => [path.join(root, "settings.json"), path.join(root, "settings.local.json")]),
  ]
  const toggles = yield* Effect.forEach(files, (file) =>
    read(fs, file).pipe(Effect.map((text) => Option.getOrUndefined(decodeSettings(text))?.enabledPlugins ?? {})),
  )
  const on: Record<string, unknown> = Object.assign({}, ...toggles)
  return Object.entries(installed.plugins)
    .filter(([key]) => on[key] === true)
    .flatMap(([, installs]) =>
      installs
        .filter((item) => !item.projectPath || FSUtil.contains(item.projectPath, directory))
        .map((item) => AbsolutePath.make(item.installPath)),
    )
})

function convert(input: unknown, disabled: boolean): ServerConfig | undefined {
  const server = Option.getOrUndefined(decodeServer(input))
  if (!server) return
  const flag = disabled ? { disabled: true } : {}
  if (server.command && (server.type === undefined || server.type === "stdio"))
    return new ConfigMCP.Local({
      type: "local",
      command: [server.command, ...(server.args ?? [])].map(expand),
      ...(server.env && Object.keys(server.env).length ? { environment: expandAll(server.env) } : {}),
      ...flag,
    })
  if (server.url && (server.type === "http" || server.type === "sse"))
    return new ConfigMCP.Remote({
      type: "remote",
      url: expand(server.url),
      ...(server.headers && Object.keys(server.headers).length ? { headers: expandAll(server.headers) } : {}),
      ...flag,
    })
}

// Claude Code expands ${VAR} and ${VAR:-default} in MCP server fields.
function expand(value: string) {
  return value.replace(/\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}/g, (match, name: string, fallback?: string) => {
    return process.env[name] ?? fallback ?? match
  })
}

function expandAll(record: Record<string, string>) {
  return Object.fromEntries(Object.entries(record).map(([k, v]) => [k, expand(v)]))
}

const Names = Schema.Array(Schema.String)
const Servers = Schema.Record(Schema.String, Schema.Unknown)
const decodeServer = Schema.decodeUnknownOption(
  Schema.Struct({
    type: Schema.optional(Schema.String),
    command: Schema.optional(Schema.String),
    args: Schema.optional(Names),
    env: Schema.optional(Schema.Record(Schema.String, Schema.String)),
    url: Schema.optional(Schema.String),
    headers: Schema.optional(Schema.Record(Schema.String, Schema.String)),
  }),
)
const decodeClaudeJson = Schema.decodeUnknownOption(
  Schema.fromJsonString(
    Schema.Struct({
      mcpServers: Schema.optional(Servers),
      projects: Schema.optional(
        Schema.Record(
          Schema.String,
          Schema.Struct({
            mcpServers: Schema.optional(Servers),
            enabledMcpjsonServers: Schema.optional(Names),
            disabledMcpjsonServers: Schema.optional(Names),
            disabledMcpServers: Schema.optional(Names),
          }),
        ),
      ),
    }),
  ),
)
const decodeMcpJson = Schema.decodeUnknownOption(
  Schema.fromJsonString(Schema.Struct({ mcpServers: Schema.optional(Servers) })),
)
const decodeSettings = Schema.decodeUnknownOption(
  Schema.fromJsonString(
    Schema.Struct({
      enabledPlugins: Schema.optional(Schema.Record(Schema.String, Schema.Unknown)),
      enabledMcpjsonServers: Schema.optional(Names),
      disabledMcpjsonServers: Schema.optional(Names),
      enableAllProjectMcpServers: Schema.optional(Schema.Boolean),
    }),
  ),
)
const decodeInstalled = Schema.decodeUnknownOption(
  Schema.fromJsonString(
    Schema.Struct({
      plugins: Schema.Record(
        Schema.String,
        Schema.Array(Schema.Struct({ installPath: Schema.String, projectPath: Schema.optional(Schema.String) })),
      ),
    }),
  ),
)
