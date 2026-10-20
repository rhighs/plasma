export * as HarnessConfig from "./config.js"

import { Config } from "@supercode/schema/config"
import { ConfigHarness } from "@supercode/schema/config/harness"
import { Harness } from "@supercode/schema/harness"
import { FSUtil } from "@supercode/util/fs-util"
import { Option, Schema } from "effect"
import path from "node:path"

export interface ProviderSettings {
  readonly enabled: boolean
  readonly executable?: string
  readonly profile?: string
}

/** Effective server-local launch configuration. Never send this value to a client. */
export interface Settings {
  readonly enabled: boolean
  readonly default?: Harness.Provider
  readonly providers: Readonly<Record<Harness.Provider, ProviderSettings>>
}

/** Identifies the operator-owned config directory allowed to select launch-local values. */
export interface ResolveOptions {
  readonly serverConfigDirectory: string
}

/** Immutable server-only record of the complete provider configuration admitted to a launch. */
export interface LaunchSettings {
  readonly provider: Harness.Provider
  readonly enabled: true
  /** Opaque identity for the loaded effective server configuration generation. */
  readonly configurationRevision: Harness.ConfigurationRevision
  readonly executable?: string
  /**
   * The exact provider-owned configuration root admitted to this launch. It
   * contains no credential material itself and is never a public value.
   */
  readonly environment?: Readonly<Record<string, string>>
}

/** The subset of one config document that may cross a client-facing boundary. */
export interface PublicInfo {
  readonly enabled?: boolean
  readonly default?: Harness.Provider
  readonly providers?: {
    readonly codex?: { readonly enabled?: boolean }
    readonly claude?: { readonly enabled?: boolean }
  }
}

const entryRevisions = new WeakMap<readonly Config.Entry[], Harness.ConfigurationRevision>()
const settingsRevisions = new WeakMap<Settings, Harness.ConfigurationRevision>()

/**
 * Folds priority-ordered config documents from lowest to highest precedence.
 * Project documents may choose enabled providers and a default, but never the
 * process executable or profile that the server owns.
 */
export function resolve(entries: readonly Config.Entry[], options: ResolveOptions): Settings {
  const configs = entries.flatMap((entry) =>
    entry.type === "document" && entry.info.harness
      ? [
          {
            info: entry.info.harness,
            serverOwned: entry.path !== undefined && FSUtil.contains(options.serverConfigDirectory, entry.path),
          },
        ]
      : [],
  )
  const serverConfigs = configs.filter((config) => config.serverOwned).map((config) => config.info)
  const resolvedConfigs = configs.map((config) => config.info)
  const enabled = value(resolvedConfigs, (config) => config.enabled) ?? false
  const defaultProvider = value(resolvedConfigs, (config) => config.default)
  const settings = {
    enabled,
    ...(defaultProvider === undefined ? {} : { default: defaultProvider }),
    providers: {
      codex: provider(serverConfigs, resolvedConfigs, "codex", enabled),
      claude: provider(serverConfigs, resolvedConfigs, "claude", enabled),
    },
  }
  settingsRevisions.set(settings, entryRevision(entries))
  return settings
}

export function eligible(settings: Settings, provider: Harness.Provider) {
  return settings.providers[provider].enabled
}

/**
 * Copies every current provider setting that affects admission or process
 * launch. A configured profile is converted to the provider's documented
 * server-local environment variable here, before a child process is created.
 * Freezing both snapshots prevents config reloads from changing an admitted
 * launch. Add new provider launch fields here rather than spreading a config
 * object into the snapshot.
 */
export function snapshot(settings: Settings, provider: Harness.Provider): LaunchSettings | undefined {
  const selected = settings.providers[provider]
  if (!selected.enabled) return
  const environment = profileEnvironment(provider, selected.profile)
  if (selected.profile !== undefined && environment === undefined) return
  return Object.freeze({
    provider,
    enabled: true,
    configurationRevision: settingsRevision(settings),
    ...(selected.executable === undefined ? {} : { executable: selected.executable }),
    ...(environment === undefined ? {} : { environment }),
  })
}

/**
 * Produces the immutable evidence retained with one admitted launch. It is
 * derived from the same effective settings that build the private child
 * command, but reduces those settings to client-safe classifications before
 * persistence. Never add raw launch values here.
 */
export function launchEvidence(
  settings: LaunchSettings,
  readiness: Harness.Readiness,
): Harness.LaunchEvidence | undefined {
  if (readiness.state !== "ready" || readiness.evidence === undefined) return
  return Object.freeze({
    configuration: Object.freeze({
      revision: settings.configurationRevision,
      executable: settings.executable === undefined ? "provider-default" : "configured",
      profile: settings.environment === undefined ? "provider-default" : "configured",
      environment: "minimal-allowlist",
    }),
    protocol: readiness.protocol,
    version: readiness.evidence.version,
    authentication: readiness.evidence.authentication,
    capabilities: Object.freeze([...readiness.evidence.capabilities]),
  })
}

function entryRevision(entries: readonly Config.Entry[]) {
  const existing = entryRevisions.get(entries)
  if (existing) return existing
  const created = Harness.ConfigurationRevision.make(`hcfg_${crypto.randomUUID().replaceAll("-", "")}`)
  entryRevisions.set(entries, created)
  return created
}

function settingsRevision(settings: Settings) {
  const existing = settingsRevisions.get(settings)
  if (existing) return existing
  const created = Harness.ConfigurationRevision.make(`hcfg_${crypto.randomUUID().replaceAll("-", "")}`)
  settingsRevisions.set(settings, created)
  return created
}

/**
 * Returns only an explicit, absolute provider configuration root. We never
 * resolve a profile name against a project directory: that would make a
 * client-visible location quietly influence server-owned credentials.
 */
export function profileEnvironment(
  provider: Harness.Provider,
  profile: string | undefined,
): Readonly<Record<string, string>> | undefined {
  if (profile === undefined) return
  if (!profile || profile.trim() !== profile || !path.isAbsolute(profile)) return
  if (provider === "codex") return Object.freeze({ CODEX_HOME: profile } satisfies Record<string, string>)
  return Object.freeze({ CLAUDE_CONFIG_DIR: profile } satisfies Record<string, string>)
}

/**
 * Strips server-local launch references before a Config document crosses a
 * public API boundary. It intentionally never spreads the input object.
 */
export function redact(info: ConfigHarness.Info | undefined): PublicInfo | undefined {
  if (!info) return
  const codex = publicProvider(info.providers?.codex)
  const claude = publicProvider(info.providers?.claude)
  return {
    ...(info.enabled === undefined ? {} : { enabled: info.enabled }),
    ...(info.default === undefined ? {} : { default: info.default }),
    ...(codex === undefined && claude === undefined
      ? {}
      : {
          providers: {
            ...(codex === undefined ? {} : { codex }),
            ...(claude === undefined ? {} : { claude }),
          },
        }),
  }
}

/** Reduces effective settings to the public configuration contract. */
export function publicSettings(settings: Settings): PublicInfo {
  return {
    enabled: settings.enabled,
    ...(settings.default === undefined ? {} : { default: settings.default }),
    providers: {
      codex: { enabled: settings.providers.codex.enabled },
      claude: { enabled: settings.providers.claude.enabled },
    },
  }
}

/** Produces a client-safe config entry without mutating server-local config state. */
export function redactEntry(entry: Config.Entry): Config.Entry {
  if (entry.type !== "document" || entry.info.harness === undefined) return entry
  return new Config.Document({
    type: "document",
    ...(entry.path === undefined ? {} : { path: entry.path }),
    info: new Config.Info({ ...entry.info, harness: redact(entry.info.harness) }),
  })
}

/**
 * The experimental global-config endpoint returns raw JSON rather than typed
 * Config entries. Redact its harness block independently so that endpoint
 * cannot bypass the client-facing launch-settings boundary.
 */
export function redactGlobal(input: Readonly<Record<string, Schema.Json>>): Readonly<Record<string, Schema.Json>> {
  if (!Object.hasOwn(input, "harness")) return input
  const { harness, ...rest } = input
  const decoded = Option.getOrUndefined(Schema.decodeUnknownOption(ConfigHarness.Info)(harness))
  const publicInfo = redact(decoded)
  if (publicInfo === undefined) return rest
  const providers = {
    ...(publicInfo.providers?.codex === undefined
      ? {}
      : {
          codex:
            publicInfo.providers.codex.enabled === undefined ? {} : { enabled: publicInfo.providers.codex.enabled },
        }),
    ...(publicInfo.providers?.claude === undefined
      ? {}
      : {
          claude:
            publicInfo.providers.claude.enabled === undefined ? {} : { enabled: publicInfo.providers.claude.enabled },
        }),
  }
  const publicHarness = Schema.decodeUnknownSync(Schema.Json)({
    ...(publicInfo.enabled === undefined ? {} : { enabled: publicInfo.enabled }),
    ...(publicInfo.default === undefined ? {} : { default: publicInfo.default }),
    ...(Object.keys(providers).length === 0 ? {} : { providers }),
  })
  return { ...rest, harness: publicHarness }
}

function provider(
  serverConfigs: readonly ConfigHarness.Info[],
  configs: readonly ConfigHarness.Info[],
  id: Harness.Provider,
  globallyEnabled: boolean,
): ProviderSettings {
  const enabled = globallyEnabled && (value(configs, (config) => config.providers?.[id]?.enabled) ?? true)
  const executable = value(serverConfigs, (config) => config.providers?.[id]?.executable)
  const profile = value(serverConfigs, (config) => config.providers?.[id]?.profile)
  return {
    enabled,
    ...(executable === undefined ? {} : { executable }),
    ...(profile === undefined ? {} : { profile }),
  }
}

function value<T>(
  configs: readonly ConfigHarness.Info[],
  select: (config: ConfigHarness.Info) => T | undefined,
): T | undefined {
  return configs.reduce<T | undefined>((current, config) => select(config) ?? current, undefined)
}

function publicProvider(config: ConfigHarness.ProviderConfig | undefined) {
  if (!config) return
  return config.enabled === undefined ? {} : { enabled: config.enabled }
}
