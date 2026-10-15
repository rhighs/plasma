import type { ConfigEntry, ConfigUpdateInput, JsonValue, SupercodeClient } from "@supercode/client"
import type { Component, JSX } from "solid-js"
import type { Config } from "../../config"

export type TabID = "general" | "appearance" | "models" | "providers" | "agent" | "workflows" | "hooks" | "mcp" | "keys"
export type Kind = "toggle" | "choice" | "number" | "text" | "list" | "action"
export type Merge = "latest" | "leaf" | "record" | "additive"

export type Ctx = {
  readonly tui: Config.Resolved
  readonly entries: readonly ConfigEntry[]
  readonly global: { readonly [key: string]: JsonValue }
  readonly update: Config.Interface["update"]
  readonly api: SupercodeClient
  /** Opens a dialog sheet over the settings page. */
  readonly openDialog: (render: () => JSX.Element) => void
}

export type SearchEntry = {
  readonly id: string
  readonly tab: TabID
  readonly group: string
  readonly label: string
  readonly description: string
  readonly keywords?: readonly string[]
}

export type ScreenProps = {
  readonly setting: Setting
  readonly ctx: Ctx
  readonly close: () => void
  readonly back: (fn: (() => boolean) | undefined) => void
}

export type Setting = SearchEntry & {
  readonly kind: Kind
  readonly source: "tui" | "server"
  readonly path: readonly string[]
  readonly merge?: Merge
  readonly default: unknown
  readonly values?: readonly unknown[] | ((ctx: Ctx) => readonly unknown[])
  readonly labels?: readonly string[]
  readonly min?: number
  readonly max?: number
  readonly step?: number
  readonly format?: (value: unknown) => string
  readonly env?: string
  readonly read: (ctx: Ctx) => unknown
  readonly write?: (ctx: Ctx, value: unknown) => Promise<unknown>
  /** Runs instead of a value change for `kind: "action"` rows, which open a surface instead of storing a value. */
  readonly run?: (ctx: Ctx) => void
  readonly screen?: Component<ScreenProps>
}

export type TabProps = {
  readonly focus?: string
  readonly capture: (on: boolean) => void
  readonly back: (fn: (() => boolean) | undefined) => void
}

export type Tab = { readonly id: TabID; readonly title: string } & (
  | { readonly entries: readonly Setting[] }
  | { readonly render: Component<TabProps>; readonly search: readonly SearchEntry[] }
)

export const titles: Record<TabID, string> = {
  general: "General",
  appearance: "Appearance",
  models: "Models",
  providers: "Providers",
  agent: "Agent",
  workflows: "Workflows",
  hooks: "Hooks",
  mcp: "MCP",
  keys: "Keys",
}

type Input = Omit<Setting, "id" | "source" | "read"> & Partial<Pick<Setting, "id" | "read">>

export function tuiSetting(input: Input): Setting {
  return {
    id: input.path.join("."),
    source: "tui",
    read: (ctx) => get(ctx.tui, input.path) ?? input.default,
    write: (ctx, value) => ctx.update((draft: Record<string, unknown>) => assign(draft, input.path, value)),
    ...input,
  }
}

export function serverSetting(input: Input): Setting {
  return {
    id: input.path.join("."),
    source: "server",
    merge: "latest",
    read: (ctx) => get(ctx.global, input.path) ?? input.default,
    write: (ctx, value) => ctx.api.config.update(patch(input.path, value)),
    ...input,
  }
}

export function values(setting: Setting, ctx: Ctx) {
  if (typeof setting.values === "function") return setting.values(ctx)
  if (setting.values) return setting.values
  if (setting.kind === "toggle") return [false, true]
  return undefined
}

export function display(setting: Setting, value: unknown) {
  if (setting.kind === "action") return ""
  if (setting.format) return setting.format(value)
  if (value === undefined || value === null || value === "") return "unset"
  const idx = setting.values && typeof setting.values !== "function" ? setting.values.indexOf(value) : -1
  if (idx >= 0 && setting.labels?.[idx]) return setting.labels[idx]
  if (setting.kind === "toggle") return value ? "on" : "off"
  if (Array.isArray(value)) return value.join(", ")
  return String(value)
}

export function get(src: unknown, path: readonly string[]): unknown {
  return path.reduce<unknown>((acc, k) => {
    if (!acc || typeof acc !== "object") return undefined
    return (acc as Record<string, unknown>)[k]
  }, src)
}

function assign(draft: Record<string, unknown>, path: readonly string[], value: unknown) {
  const parent = path.slice(0, -1).reduce<Record<string, unknown>>((acc, k) => {
    if (!acc[k] || typeof acc[k] !== "object") acc[k] = {}
    return acc[k] as Record<string, unknown>
  }, draft)
  const key = path.at(-1)!
  if (value === null || value === undefined) {
    delete parent[key]
    return
  }
  parent[key] = value
}

function patch(path: readonly string[], value: unknown) {
  return path.reduceRight<unknown>((acc, k) => ({ [k]: acc }), value ?? null) as ConfigUpdateInput
}
