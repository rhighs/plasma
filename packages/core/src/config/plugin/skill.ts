export * as ConfigSkillPlugin from "./skill.js"

import { define } from "@supercode/plugin/effect/plugin"
import type { Entry } from "@supercode/schema/config"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import path from "path"
import { Effect, FiberMap, PubSub, Semaphore, Stream } from "effect"
import { Config } from "../../config.js"
import { ConfigCompat } from "../compat.js"
import { Watcher } from "../../filesystem/watcher.js"
import { Location } from "../../location.js"
import { AbsolutePath } from "../../schema.js"
import { Skill } from "../../skill.js"
import { SkillDiscovery } from "../../skill/discovery.js"
import { SkillFile } from "./skill-file.js"

type Source = Skill.DirectorySource | Skill.UrlSource
type Scoped = { source: Source; scope: "user" | "project" }

export const Plugin = define({
  id: "supercode.config.skill",
  effect: Effect.fn(function* (ctx) {
    const config = yield* Config.Service
    const discovery = yield* SkillDiscovery.Service
    const fs = yield* FSUtil.Service
    const global = yield* Global.Service
    const location = yield* Location.Service
    const watcher = yield* Watcher.Service
    const registry = yield* Skill.Service
    const loaded: { entries: Entry[]; layout: ConfigCompat.Layout; skills: Skill.Info[] } = {
      entries: yield* config.entries(),
      layout: ConfigCompat.empty,
      skills: [],
    }
    const watches = yield* FiberMap.make<string>()
    const changes = yield* PubSub.sliding<string>(1)
    const lock = Semaphore.makeUnsafe(1)

    const watch = Effect.fn("ConfigSkillPlugin.watch")(function* (directory: string, type: "file" | "directory") {
      const target = path.resolve(directory)
      const updates = yield* watcher.subscribe({ path: target, type })
      yield* FiberMap.run(
        watches,
        `${type}:${target}`,
        updates.pipe(Stream.runForEach((update) => PubSub.publish(changes, update.path).pipe(Effect.asVoid))),
        { onlyIfMissing: true, startImmediately: true },
      )
    })

    function firstMissing(target: string): Effect.Effect<string | undefined> {
      const parent = path.dirname(target)
      if (parent === target) return Effect.undefined
      return fs.isDir(parent).pipe(Effect.flatMap((exists) => (exists ? Effect.succeed(target) : firstMissing(parent))))
    }

    const watchDirectory: (directory: string) => Effect.Effect<string[]> = Effect.fn(
      "ConfigSkillPlugin.watchDirectory",
    )(function* (directory: string) {
      const target = path.resolve(directory)
      const resolved = yield* fs.realPath(directory).pipe(Effect.orElseSucceed(() => undefined))
      if (resolved) {
        yield* watch(resolved, "directory")
        if (resolved !== target) yield* watch(target, "file")
        return resolved === target ? [target] : [target, resolved]
      }
      const missing = yield* firstMissing(target)
      if (missing) yield* watch(missing, "file")
      if (
        yield* fs.realPath(directory).pipe(
          Effect.as(true),
          Effect.orElseSucceed(() => false),
        )
      ) {
        if (missing) yield* FiberMap.remove(watches, `file:${path.resolve(missing)}`)
        return yield* watchDirectory(directory)
      }
      return [target]
    })

    const sources = () => {
      const result: Scoped[] = []
      const add = (source: Source, scope: Scoped["scope"]) => {
        if (result.some((item) => Skill.Source.equals(item.source, source))) return
        result.push({ source, scope })
      }
      const directory = (item: AbsolutePath, scope: Scoped["scope"]) =>
        add(Skill.DirectorySource.make({ type: "directory", path: item }), scope)
      const configured = (entries: Entry[], scope: Scoped["scope"]) => {
        for (const entry of entries) {
          if (entry.type !== "directory") continue
          directory(AbsolutePath.make(path.join(entry.path, "skill")), scope)
          directory(AbsolutePath.make(path.join(entry.path, "skills")), scope)
        }
        for (const item of entries.flatMap((entry) => (entry.type === "document" ? (entry.info.skills ?? []) : []))) {
          if (URL.canParse(item) && /^(https?:)$/.test(new URL(item).protocol)) {
            add(Skill.UrlSource.make({ type: "url", url: item }), scope)
            continue
          }
          const expanded = item.startsWith("~/") ? path.join(global.home, item.slice(2)) : item
          directory(
            AbsolutePath.make(path.isAbsolute(expanded) ? expanded : path.join(location.directory, expanded)),
            scope,
          )
        }
      }
      // Scope outranks origin: global compat < global config < project compat < project config.
      const split =
        loaded.entries.findLastIndex(
          (entry) => entry.path !== undefined && FSUtil.contains(global.config, entry.path),
        ) + 1
      loaded.layout.global.skills.forEach((item) => directory(item, "user"))
      configured(loaded.entries.slice(0, split), "user")
      loaded.layout.project.skills.forEach((item) => directory(item, "project"))
      configured(loaded.entries.slice(split), "project")
      return result
    }

    const load = Effect.fn("ConfigSkillPlugin.load")(function* ({ source, scope }: Scoped) {
      const directories =
        source.type === "directory"
          ? [source.path]
          : yield* discovery.pull(source.url).pipe(
              Effect.catchCause((cause) =>
                Effect.logWarning("failed to load skill source", {
                  source: Skill.Source.key(source),
                  cause,
                }).pipe(Effect.as([] as AbsolutePath[])),
              ),
            )
      const roots = (yield* Effect.forEach(directories, watchDirectory)).flat()
      const skills: Skill.Info[] = []
      const states: Skill.RootStatus[] = []
      const seen = new Set<string>()
      for (const directory of directories) {
        const exists = yield* fs.realPath(directory).pipe(
          Effect.as(true),
          Effect.orElseSucceed(() => false),
        )
        const scanned =
          exists && (yield* fs.isDir(directory))
            ? yield* fs
                .scan("{*.md,**/SKILL.md}", {
                  cwd: directory,
                  absolute: true,
                  include: "file",
                  symlink: true,
                  dot: true,
                })
                .pipe(Effect.orElseSucceed(() => undefined))
            : undefined
        states.push(!exists ? "missing" : scanned ? "loaded" : "unreadable")
        const files = scanned ?? []
        for (const filepath of files.toSorted()) {
          const resolved = yield* fs.realPath(filepath).pipe(Effect.orElseSucceed(() => filepath))
          if (seen.has(resolved)) continue
          seen.add(resolved)
          if (!roots.some((root) => FSUtil.contains(root, resolved))) yield* watch(path.dirname(resolved), "directory")
          const content = yield* fs.readFileStringSafe(filepath).pipe(Effect.orElseSucceed(() => undefined))
          if (!content) continue
          const parsed = SkillFile.parse(directory, filepath, content)
          if (parsed._tag === "Skipped") {
            yield* Effect.logDebug("skill file skipped", {
              filepath,
              reason: parsed.reason,
              ...(parsed.reason === "frontmatter" ? { issue: parsed.issue } : {}),
            })
            continue
          }
          skills.push({ ...parsed.skill, scope })
        }
      }
      yield* Effect.logDebug("skill source loaded", {
        source: Skill.Source.key(source),
        type: source.type,
        directories,
        skills: skills.map((skill) => skill.id),
      })
      return {
        skills,
        root: Skill.Root.make({
          source: source.type === "directory" ? source.path : source.url,
          type: source.type,
          status: states.find((state) => state === "loaded") ?? states[0] ?? "unavailable",
          skills: skills.length,
        }),
      }
    })

    const refresh = Effect.fn("ConfigSkillPlugin.refresh")(
      function* (file?: string) {
        yield* FiberMap.clear(watches)
        const roots = config.compatibility ? yield* config.compatibility() : ConfigCompat.none
        loaded.layout = yield* ConfigCompat.layout(roots, loaded.entries)
        const skills = new Map<Skill.ID, Skill.Info>()
        const current = sources()
        const reports: Skill.Root[] = []
        for (const source of current) {
          const result = yield* load(source)
          reports.push(result.root)
          for (const skill of result.skills) skills.set(skill.id, skill)
        }
        loaded.skills = Array.from(skills.values())
        yield* registry.setRoots(reports)
        if (file) {
          yield* Effect.logInfo("skills rescanned", {
            file,
            sources: current.map((item) => Skill.Source.key(item.source)),
            skills: loaded.skills.map((skill) => skill.id),
          })
        }
      },
      (effect, ..._args: [file?: string]) => lock.withPermit(effect),
    )

    // Editor saves arrive as bursts of watcher events; settle before rescanning once. Subscribe
    // before debouncing so no update slips through while the debounce starts its pull.
    const updates = yield* PubSub.subscribe(changes)
    yield* Stream.fromSubscription(updates).pipe(
      Stream.debounce("100 millis"),
      Stream.runForEach((file) => refresh(file).pipe(Effect.andThen(ctx.skill.reload()))),
      Effect.forkScoped({ startImmediately: true }),
    )
    // Config reports ecosystem roots appearing or disappearing; the roots themselves are not recursively watched.
    yield* config.changes().pipe(
      Stream.runForEach((update) => PubSub.publish(changes, update.path)),
      Effect.forkScoped({ startImmediately: true }),
    )
    yield* refresh()
    yield* ctx.skill.transform((editor) => {
      for (const skill of loaded.skills) editor.add(skill)
    })
    yield* ctx.event.subscribe().pipe(
      Stream.filter((event) => event.type === "config.updated"),
      Stream.runForEach(() =>
        config.entries().pipe(
          Effect.tap((entries) => Effect.sync(() => (loaded.entries = entries))),
          Effect.andThen(refresh()),
          Effect.andThen(ctx.skill.reload()),
        ),
      ),
      Effect.forkScoped({ startImmediately: true }),
    )
  }),
})
