export * as Config from "./config.js"

import { makeLocationNode } from "@supercode/util/effect/app-node"
import path from "path"
import { isDeepStrictEqual } from "node:util"
import { applyEdits, modify, type ParseError, parse } from "jsonc-parser"
import { Context, Effect, FiberMap, Layer, Option, PubSub, Ref, Schema, Semaphore, Stream } from "effect"
import { Directory, Document, Info, type Patch, type Entry, Event } from "@supercode/schema/config"
import { Credential } from "./credential.js"
import { Bus } from "./bus.js"
import { Watcher } from "./filesystem/watcher.js"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import { Location } from "./location.js"
import { AbsolutePath } from "./schema.js"
import { ConfigVariable } from "./config/variable.js"
import { ConfigNormalize } from "./config/normalize.js"
import { ConfigDiscovery } from "./config/discovery.js"
import { ConfigWatch } from "./config/watch.js"
import { WellKnown } from "./wellknown.js"
import { isRecord } from "@supercode/ai/utils/record"

export function latest<K extends keyof Info>(entries: readonly Entry[], key: K): Info[K] | undefined {
  return entries.findLast((entry): entry is Document => entry.type === "document" && entry.info[key] !== undefined)
    ?.info[key]
}

export interface Interface {
  /** Returns location config documents and discovery sources from lowest to highest priority. */
  readonly entries: () => Effect.Effect<Entry[]>
  /** Compatibility roots consumed by internal compatibility plugins. */
  readonly compatibility?: () => Effect.Effect<CompatibilityRoots>
  /** Raw filesystem updates under config roots; domain owners filter them for the files they parse. */
  readonly changes: () => Stream.Stream<Watcher.Update>
  readonly reload?: () => Effect.Effect<void>
  /** Updates supported global config fields, preserving unrelated JSONC content; resolves after the reload. */
  readonly update?: (patch: Patch) => Effect.Effect<void, FSUtil.Error | PatchInvalidError | GlobalInvalidError>
  /** Returns the global config document as written, before variable substitution and normalization. */
  readonly global?: () => Effect.Effect<{ readonly [key: string]: Schema.Json }, FSUtil.Error | GlobalInvalidError>
}

export interface CompatibilityRoots {
  readonly claude: readonly AbsolutePath[]
  readonly agents: readonly AbsolutePath[]
  readonly opencode: readonly AbsolutePath[]
}

export class PatchInvalidError extends Schema.TaggedError<PatchInvalidError>()("Config.PatchInvalid", {
  path: Schema.Array(Schema.String),
  message: Schema.String,
}) {}

export class GlobalInvalidError extends Schema.TaggedError<GlobalInvalidError>()("Config.GlobalInvalid", {
  file: Schema.String,
  message: Schema.String,
}) {}

export const Options = Schema.Struct({
  project: Schema.optional(Schema.Boolean),
  // false skips the global config dir, ~/.claude, and ~/.agents; wellknown,
  // file, and content entries still load.
  global: Schema.optional(Schema.Boolean),
  file: Schema.optional(Schema.String),
  content: Schema.optional(Schema.String),
})
export type Options = typeof Options.Type

export class Service extends Context.Service<Service, Interface>()("@supercode/Config") {}

export interface TestInterface extends Interface {
  /** Replaces the entries returned by subsequent entries() calls. */
  readonly setEntries: (entries: Entry[]) => Effect.Effect<void>
  /** Emits one filesystem update to every changes() subscriber. */
  readonly emitChange: (update: Watcher.Update) => Effect.Effect<void>
}

export class Test extends Context.Service<Test, TestInterface>()("@supercode/Config/Test") {}

/** In-memory config for tests: static entries with replaceable state and a test-driven change feed. */
export const testLayer = (
  initial: Entry[] = [],
  compatibility: CompatibilityRoots = { claude: [], agents: [], opencode: [] },
) =>
  Layer.effectContext(
    Effect.gen(function* () {
      const entries = yield* Ref.make(initial)
      const updates = yield* PubSub.unbounded<Watcher.Update>()
      const service = Test.of({
        entries: () => Ref.get(entries),
        compatibility: () => Effect.succeed(compatibility),
        changes: () => Stream.fromPubSub(updates),
        setEntries: (next) => Ref.set(entries, next),
        emitChange: (update) => PubSub.publish(updates, update).pipe(Effect.asVoid),
      })
      return Context.empty().pipe(Context.add(Service, service), Context.add(Test, service))
    }),
  )

export const layer = (options?: Options) =>
  Layer.effect(
    Service,
    Effect.gen(function* () {
      const fs = yield* FSUtil.Service
      const location = yield* Location.Service
      const watcher = yield* Watcher.Service
      const bus = yield* Bus.Service
      const credentials = yield* Credential.Service
      const globalService = yield* Global.Service
      const wellknown = yield* WellKnown.Service
      const reloadLock = Semaphore.makeUnsafe(1)
      const updateLock = Semaphore.makeUnsafe(1)
      const decodeOptions = { errors: "all", onExcessProperty: "ignore", propertyOrder: "original" } as const
      const decodeInfo = Schema.decodeUnknownOption(Info, decodeOptions)
      const inspect = (text: string): { info?: Info; diagnostics: readonly ConfigNormalize.Diagnostic[] } => {
        const errors: ParseError[] = []
        const input: unknown = parse(text, errors, { allowTrailingComma: true })
        if (errors.length)
          return {
            diagnostics: [{ kind: "invalid", path: ["$"], message: "rejected malformed JSON or JSONC document" }],
          }
        const result = ConfigNormalize.normalize(input)
        if (result.type === "rejected") return result
        const info = Option.getOrUndefined(decodeInfo(result.encoded))
        if (info) return { info, diagnostics: result.diagnostics }
        return {
          diagnostics: [
            ...result.diagnostics,
            { kind: "invalid", path: ["$"], message: "rejected configuration after final validation" },
          ],
        }
      }
      const parseInfo = Effect.fn("Config.parseInfo")(function* (text: string, source: string) {
        const result = inspect(text)
        yield* Effect.forEach(result.diagnostics, (diagnostic) =>
          Effect.logWarning("configuration normalization diagnostic", {
            source,
            path: diagnostic.path[0] === "$" ? "$" : `$.${diagnostic.path.join(".")}`,
            kind: diagnostic.kind,
            action: diagnostic.message,
          }),
        )
        return result.info
      })
      const validate = (text: string, filepath: string) =>
        ConfigVariable.substitute({ type: "path", path: filepath, text }).pipe(
          Effect.map(inspect),
          Effect.catch((error) =>
            Effect.succeed({
              info: undefined,
              diagnostics: [{ kind: "invalid" as const, path: ["$"], message: error.message }],
            }),
          ),
        )

      const loadFile = Effect.fnUntraced(function* (filepath: string) {
        const text = yield* fs.readFileStringSafe(filepath)
        if (text === undefined) return
        const substituted = yield* ConfigVariable.substitute({ type: "path", path: filepath, text })
        const info = yield* parseInfo(substituted, filepath)
        if (!info) return
        return new Document({ type: "document", path: AbsolutePath.make(filepath), info })
      })

      const loadWellknownEntry = Effect.fnUntraced(function* (entry: WellKnown.Entry) {
        const auth = entry.manifest.auth
        if (!auth) return []
        const credential = (yield* credentials.list(entry.integrationID)).at(-1)
        if (!credential || credential.value.type !== "key") return []
        const variables = { [auth.env]: credential.value.key }
        const configs = yield* wellknown
          .resolve(entry, variables)
          .pipe(
            Effect.catch(() =>
              Effect.logWarning("failed to load wellknown config", { source: entry.origin }).pipe(
                Effect.as([] as const),
              ),
            ),
          )
        return yield* Effect.forEach(configs, (config) =>
          ConfigVariable.substitute({
            type: "virtual",
            source: entry.origin,
            dir: entry.origin,
            text: JSON.stringify(config),
            env: variables,
          }).pipe(
            Effect.flatMap((text) => parseInfo(text, entry.origin)),
            Effect.map((info) => (info ? new Document({ type: "document", info }) : undefined)),
          ),
        ).pipe(Effect.map((documents) => documents.filter((document) => document !== undefined)))
      })

      const loadWellknown = Effect.fn("Config.loadWellknown")(function* () {
        const entries = yield* wellknown
          .entries()
          .pipe(
            Effect.catch((error) =>
              Effect.logWarning("failed to discover wellknown config", { error }).pipe(Effect.as([] as const)),
            ),
          )
        return yield* Effect.forEach(entries, loadWellknownEntry).pipe(Effect.map((documents) => documents.flat()))
      })

      const loadDirectory = Effect.fnUntraced(function* (directory: AbsolutePath) {
        return [
          ...(yield* Effect.forEach(ConfigDiscovery.names, (file) => loadFile(path.join(directory, file))).pipe(
            Effect.map((configs) => configs.filter((config): config is Document => config !== undefined)),
          )),
          new Directory({ type: "directory", path: directory }),
        ]
      })

      const load = Effect.fn("Config.load")(function* (sources: ConfigDiscovery.Sources) {
        const direct = yield* Effect.forEach(sources.direct, (filepath) => loadFile(filepath)).pipe(
          Effect.orDie,
          Effect.map((entries) => entries.filter((entry): entry is Document => entry !== undefined)),
        )

        const explicit = sources.explicit
          ? yield* loadFile(sources.explicit).pipe(
              Effect.map((config) => (config ? [config] : [])),
              Effect.orDie,
            )
          : []
        const content =
          options?.content !== undefined
            ? yield* ConfigVariable.substitute({
                type: "virtual",
                source: "SUPERCODE_CONFIG_CONTENT",
                dir: location.directory,
                text: options.content,
              }).pipe(
                Effect.flatMap((text) => parseInfo(text, "SUPERCODE_CONFIG_CONTENT")),
                Effect.map((info) =>
                  info
                    ? [
                        new Document({
                          type: "document",
                          path: AbsolutePath.make(path.join(globalService.config, "supercode.jsonc")),
                          info,
                        }),
                      ]
                    : [],
                ),
                Effect.orDie,
              )
            : []

        // Global entries sit below explicit and direct files; project
        // directories rank above them.
        const globalSupplementary = sources.global ? yield* loadDirectory(sources.global).pipe(Effect.orDie) : []
        const projectSupplementary = yield* Effect.forEach(
          sources.project.filter((root) => root.present),
          (root) => loadDirectory(root.path),
        ).pipe(
          Effect.orDie,
          Effect.map((entries) => entries.flat()),
        )
        return [
          ...(yield* loadWellknown().pipe(Effect.orDie)),
          ...globalSupplementary,
          ...explicit,
          ...direct,
          ...projectSupplementary,
          ...content,
        ]
      })

      const initial = yield* ConfigDiscovery.discover(options)
      let sources = initial
      let configs = yield* load(initial)
      const updates = yield* PubSub.unbounded<Watcher.Update>()
      const reloads = yield* PubSub.sliding<void>(1)
      // Readiness rescans recover writes made before a watch attached.
      const requestReload = PubSub.publish(reloads, undefined).pipe(Effect.asVoid)
      const watched = yield* FiberMap.make<string>()
      const reconcile = Effect.fn("Config.reconcileWatches")(function* (sources: ConfigDiscovery.Sources) {
        const plan = ConfigWatch.plan(sources)
        for (const key of Array.from(watched, ([key]) => key)) {
          if (!plan.has(key)) yield* FiberMap.remove(watched, key)
        }
        for (const [key, target] of plan) {
          yield* watcher
            .subscribe(target, requestReload)
            .pipe(
              Effect.flatMap(
                Stream.runForEach((update) => PubSub.publish(updates, update).pipe(Effect.andThen(requestReload))),
              ),
              FiberMap.run(watched, key, { onlyIfMissing: true, startImmediately: true }),
            )
        }
      })

      const reload = Effect.fn("Config.reload")(
        function* () {
          const discovered = yield* ConfigDiscovery.discover(options)
          const next = yield* load(discovered)
          yield* reconcile(discovered)
          const compatibilityChanged =
            !isDeepStrictEqual(sources.claude, discovered.claude) ||
            !isDeepStrictEqual(sources.agents, discovered.agents) ||
            !isDeepStrictEqual(sources.opencode, discovered.opencode)
          if (isDeepStrictEqual(configs, next) && !compatibilityChanged) return
          sources = discovered
          configs = next
          yield* bus.publish(Event.Updated, {})
        },
        (effect) => reloadLock.withPermit(effect),
      )

      // Subscribe eagerly so synchronous watch readiness isn't dropped.
      const pendingReloads = yield* PubSub.subscribe(reloads)
      yield* Stream.fromSubscription(pendingReloads).pipe(
        Stream.debounce("100 millis"),
        Stream.runForEach(() =>
          reload().pipe(Effect.catchCause((cause) => Effect.logError("failed to reload config", { cause }))),
        ),
        Effect.forkScoped({ startImmediately: true }),
      )
      yield* bus.subscribe(Credential.Event.Switched).pipe(
        Stream.filterEffect((event) =>
          wellknown.entries().pipe(
            Effect.map((entries) => entries.some((entry) => entry.integrationID === event.data.integrationID)),
            Effect.orElseSucceed(() => false),
          ),
        ),
        Stream.runForEach(() =>
          reload().pipe(Effect.catchCause((cause) => Effect.logError("failed to reload wellknown config", { cause }))),
        ),
        Effect.forkScoped({ startImmediately: true }),
      )
      yield* bus.subscribe(WellKnown.Event.Updated).pipe(
        Stream.runForEach(() =>
          reload().pipe(Effect.catchCause((cause) => Effect.logError("failed to reload wellknown sources", { cause }))),
        ),
        Effect.forkScoped({ startImmediately: true }),
      )
      yield* Effect.sleep("10 minutes").pipe(
        Effect.andThen(
          Effect.suspend(() => {
            if (!wellknown.snapshot().length) return Effect.void
            return Effect.gen(function* () {
              const changed = yield* wellknown
                .refresh()
                .pipe(
                  Effect.catch((error) =>
                    Effect.logWarning("failed to refresh wellknown manifests", { error }).pipe(Effect.as(false)),
                  ),
                )
              if (!changed) yield* reload()
            }).pipe(Effect.catchCause((cause) => Effect.logWarning("failed to refresh wellknown config", { cause })))
          }),
        ),
        Effect.forever,
        Effect.forkScoped({ startImmediately: true }),
      )
      yield* reloadLock.withPermit(reconcile(initial))

      const globalFile = Effect.fnUntraced(function* () {
        const directory = initial.global ?? AbsolutePath.make(globalService.config)
        const candidates = ConfigDiscovery.names.map((name) => path.join(directory, name))
        return (yield* Effect.filter(candidates, fs.isFile)).at(-1) ?? path.join(directory, "supercode.jsonc")
      })

      const update = Effect.fn("Config.update")(
        function* (patch: Patch) {
          if (Object.hasOwn(patch, "harness"))
            return yield* new PatchInvalidError({ path: ["harness"], message: "harness settings are file-only" })
          const filepath = yield* globalFile()
          const text = (yield* fs.readFileStringSafe(filepath)) ?? "{}\n"
          const before = yield* validate(text, filepath)
          if (!before.info)
            return yield* new GlobalInvalidError({ file: filepath, message: describe(before.diagnostics) })
          const updated = yield* Effect.try({
            try: () =>
              edits(patch).reduce(
                (acc, [key, value]) =>
                  applyEdits(acc, modify(acc, key, value, { formattingOptions: { tabSize: 2, insertSpaces: true } })),
                text,
              ),
            catch: (cause) => new PatchInvalidError({ path: [], message: String(cause) }),
          })
          const after = yield* validate(updated, filepath)
          const seen = new Set(before.diagnostics.map((diagnostic) => JSON.stringify(diagnostic)))
          const added = after.diagnostics.filter((diagnostic) => !seen.has(JSON.stringify(diagnostic)))
          if (added.length || !after.info)
            return yield* new PatchInvalidError({ path: added[0]?.path ?? [], message: describe(added) })
          yield* fs.writeWithDirs(filepath, updated.endsWith("\n") ? updated : `${updated}\n`)
          yield* reload()
        },
        (effect) =>
          updateLock
            .withPermit(effect)
            .pipe(
              Effect.provideService(FSUtil.Service, fs),
              Effect.provideService(Global.Service, globalService),
              Effect.provideService(Location.Service, location),
            ),
      )

      const global = Effect.fn("Config.global")(function* () {
        const filepath = yield* globalFile()
        const text = yield* fs.readFileStringSafe(filepath)
        if (text === undefined) return {}
        const errors: ParseError[] = []
        const input = decodeDocument(parse(text, errors, { allowTrailingComma: true }))
        if (errors.length || Option.isNone(input))
          return yield* new GlobalInvalidError({
            file: filepath,
            message: "global config is not a JSON or JSONC object",
          })
        return input.value
      })

      return Service.of({
        entries: Effect.fnUntraced(function* () {
          return configs
        }),
        compatibility: () =>
          Effect.all({
            claude: Effect.filter(sources.claude, fs.isDir),
            agents: Effect.filter(sources.agents, fs.isDir),
            opencode: Effect.filter(sources.opencode, fs.isDir),
          }),
        changes: () => Stream.fromPubSub(updates),
        reload: () =>
          reload().pipe(
            Effect.catchCause((cause) => Effect.logError("failed to reload config", { cause })),
            Effect.provideService(FSUtil.Service, fs),
            Effect.provideService(Global.Service, globalService),
            Effect.provideService(Location.Service, location),
          ),
        update,
        global,
      })
    }),
  )

const decodeDocument = Schema.decodeUnknownOption(Schema.Record(Schema.String, Schema.Json))

const containers = new Set([
  "model_tiers",
  "goal",
  "compat",
  "compat.claude",
  "compaction",
  "compaction.keep",
  "experimental",
  "workflow",
  "hooks",
  "mcp",
  "mcp.servers",
  "csp",
  "csp.providers",
  "providers",
])

// Nested settings and record fields are patched per key; everything else is a leaf value.
// Agent overrides patch per field so setting a model never drops an entry's other keys.
const isContainer = (path: readonly string[]) =>
  containers.has(path.join(".")) || (path.length <= 2 && path[0] === "agents")

function edits(value: object, prefix: string[] = []): [string[], unknown][] {
  return Object.entries(value).flatMap(([key, item]): [string[], unknown][] => {
    const next = [...prefix, key]
    if (isContainer(next) && isRecord(item)) return edits(item, next)
    return [[next, item ?? undefined]]
  })
}

function describe(diagnostics: readonly ConfigNormalize.Diagnostic[]) {
  return diagnostics
    .map((diagnostic) => `${diagnostic.path[0] === "$" ? "$" : diagnostic.path.join(".")}: ${diagnostic.message}`)
    .join("; ")
}

export function configured(options?: Options) {
  return makeLocationNode({
    service: Service,
    layer: layer(options),
    deps: [Watcher.node, Bus.node, FSUtil.node, Global.node, Location.node, Credential.node, WellKnown.node],
  })
}

export const node = configured()
