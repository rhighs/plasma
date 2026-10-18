export * as ConfigCommandPlugin from "./command.js"

import { define } from "@supercode/plugin/effect/plugin"
import { Info, type Entry } from "@supercode/schema/config"
import { ConfigCommand } from "@supercode/schema/config/command"
import { Model } from "@supercode/schema/model"
import { Provider } from "@supercode/schema/provider"
import { AppProcess } from "@supercode/util/process"
import path from "path"
import { Effect, FiberMap, Option, PubSub, Schema, Stream } from "effect"
import { ChildProcess } from "effect/unstable/process"
import { Agent } from "../../agent.js"
import { Config } from "../../config.js"
import { Watcher } from "../../filesystem/watcher.js"
import { Global } from "@supercode/util/global"
import { ConfigCompat } from "../compat.js"
import { Location } from "../../location.js"
import { Session } from "../../session.js"
import { TaskRunner } from "../../task/runner.js"
import { ShellSelect } from "../../shell/select.js"
import { FSUtil } from "@supercode/util/fs-util"
import { ConfigMarkdown } from "../markdown.js"

const decodeCommand = Schema.decodeUnknownOption(ConfigCommand.Info)

export const Plugin = define({
  id: "supercode.config.command",
  effect: Effect.fn(function* (ctx) {
    const config = yield* Config.Service
    const fs = yield* FSUtil.Service
    const global = yield* Global.Service
    const watcher = yield* Watcher.Service
    const changes = yield* PubSub.sliding<void>(1)
    const notify = () => PubSub.publish(changes, undefined)
    const watches = yield* FiberMap.make<string>()
    const loadRoot = Effect.fnUntraced(function* (root: string, claude = false) {
      const commands = yield* loadDirectory(fs, root, claude)
      return [{ commands: Object.fromEntries(commands.map((command) => [command.name, command.info])) }]
    })
    const loadEntry = Effect.fnUntraced(function* (entry: Entry) {
      if (entry.type === "document") return [{ commands: entry.info.commands }]
      if (entry.type !== "directory") return []
      return yield* loadRoot(entry.path)
    })
    const loadCompat = Effect.fnUntraced(function* (roots: ConfigCompat.Roots["commands"]) {
      for (const root of roots) {
        for (const name of sourceDirectories) {
          const target = path.join(root.path, name)
          if (!(yield* fs.isDir(target))) continue
          yield* watcher
            .subscribe({ path: target, type: "directory" })
            .pipe(
              Effect.flatMap(Stream.runForEach(() => notify())),
              FiberMap.run(watches, target, { onlyIfMissing: true, startImmediately: true }),
            )
        }
      }
      return (yield* Effect.forEach(roots, (root) => loadRoot(root.path, root.claude))).flat()
    })
    const location = yield* Location.Service
    const processes = yield* AppProcess.Service
    const shell = yield* ShellSelect.Service
    const sessions = yield* Session.Service
    const agents = yield* Agent.Service
    const runner = yield* TaskRunner.Service
    // Scope outranks origin: global compat < global config < project compat < project config.
    const load = Effect.fn("ConfigCommandPlugin.load")(function* () {
      const entries = yield* config.entries()
      const roots = config.compatibility ? yield* config.compatibility() : ConfigCompat.none
      const layout = yield* ConfigCompat.layout(roots, entries)
      const split =
        entries.findLastIndex((entry) => entry.path !== undefined && FSUtil.contains(global.config, entry.path)) + 1
      const configured = (items: Entry[]) =>
        Effect.forEach(items, loadEntry).pipe(Effect.map((documents) => documents.flat()))
      yield* FiberMap.clear(watches)
      return [
        ...(yield* loadCompat(layout.global.commands)),
        ...(yield* configured(entries.slice(0, split))),
        ...(yield* loadCompat(layout.project.commands)),
        ...(yield* configured(entries.slice(split))),
      ]
    })
    const loaded = { documents: [] as { commands: Info["commands"] }[] }
    const reload = load().pipe(
      Effect.tap((documents) => Effect.sync(() => (loaded.documents = documents))),
      Effect.andThen(ctx.command.reload()),
    )
    // One trigger feed serializes reloads and shares one debounce window;
    // subscribing before the initial scan means updates racing the scan still
    // trigger a rebuild. Each source is subscribed eagerly on its own fiber
    // (Stream.merge and Stream.debounce both open upstream a fiber hop later)
    // so no update slips through while the debounce starts its pull.
    // Changes outside recursively watched config directories are ecosystem roots appearing or disappearing.
    yield* config.changes().pipe(
      Stream.filterEffect((update) =>
        Effect.map(
          config.entries(),
          (entries) => isCommandSource(entries, update.path) || !isConfigDirectory(entries, update.path),
        ),
      ),
      Stream.runForEach(notify),
      Effect.forkScoped({ startImmediately: true }),
    )
    yield* ctx.event.subscribe().pipe(
      Stream.filter((event) => event.type === "config.updated"),
      Stream.runForEach(notify),
      Effect.forkScoped({ startImmediately: true }),
    )
    const updates = yield* PubSub.subscribe(changes)
    yield* Stream.fromSubscription(updates).pipe(
      Stream.debounce("100 millis"),
      Stream.runForEach(() => reload),
      Effect.forkScoped({ startImmediately: true }),
    )
    loaded.documents = yield* load()
    yield* ctx.command.transform((editor) => {
      for (const document of loaded.documents) {
        for (const [name, command] of Object.entries(document.commands ?? {})) {
          const subagent = command.subagent ?? command.subtask
          editor.add({
            name,
            description: command.description,
            execute: (input) =>
              Effect.gen(function* () {
                const agent = command.agent === undefined ? undefined : Agent.ID.make(command.agent)
                const commandAgent = agent === undefined ? undefined : (yield* ctx.agent.get({ agentID: agent })).data
                const model =
                  command.model === undefined
                    ? commandAgent?.model
                    : {
                        id: Model.ID.make(command.model.model),
                        providerID: Provider.ID.make(command.model.providerID),
                        ...(command.model.variant === undefined
                          ? {}
                          : { variant: Model.VariantID.make(command.model.variant) }),
                      }
                const text = yield* evaluateTemplate(command.template, input.prompt.text, {
                  location,
                  processes,
                  shell,
                })
                if (subagent ?? commandAgent?.mode === "subagent") {
                  const parent = yield* sessions.get(input.sessionID)
                  const selected = yield* agents.select(agent ?? parent.agent)
                  const { text: _text, ...extra } = input.prompt
                  const launched = yield* runner
                    .launch({
                      parentID: parent.id,
                      title: command.description ?? name,
                      prompt: text,
                      agent: selected.id,
                      anyAgent: true,
                      ...((model ?? selected.info?.model ?? parent.model)
                        ? { model: model ?? selected.info?.model ?? parent.model }
                        : {}),
                      background: true,
                      extra,
                    })
                    .pipe(Effect.mapError((error) => new Error(error.message)))
                  yield* runner.background(launched)
                  return
                }
                if (agent !== undefined) {
                  const session = yield* ctx.session.get({ sessionID: input.sessionID })
                  if (session.agent !== agent) yield* ctx.session.switchAgent({ sessionID: input.sessionID, agent })
                }
                if (model !== undefined) yield* ctx.session.switchModel({ sessionID: input.sessionID, model })
                yield* ctx.session.prompt({
                  ...input.prompt,
                  sessionID: input.sessionID,
                  text,
                  delivery: input.delivery,
                })
              }).pipe(Effect.asVoid),
          })
        }
      }
    })
  }),
})

// Keep in sync with the loadDirectory scan pattern and the name-strip regex in decode.
const sourceDirectories = ["command", "commands"] as const

// Matches anything at or under <root>/{command,commands}. No file-suffix check:
// directory-level events such as renames carry no per-file paths.
function isCommandSource(entries: Entry[], file: string) {
  return entries.some(
    (entry) =>
      entry.type === "directory" &&
      sourceDirectories.some((name) => FSUtil.contains(path.join(entry.path, name), file)),
  )
}

function isConfigDirectory(entries: Entry[], file: string) {
  return entries.some((entry) => entry.type === "directory" && FSUtil.contains(entry.path, file))
}

function loadDirectory(fs: FSUtil.Interface, directory: string, claude: boolean) {
  return Effect.gen(function* () {
    const files = yield* fs
      .scan("{command,commands}/**/*.md", { cwd: directory, absolute: true, dot: true, symlink: true })
      .pipe(Effect.orElseSucceed(() => [] as string[]))
    return yield* Effect.forEach(files.toSorted(), (filepath) =>
      fs.readFileStringSafe(filepath).pipe(
        Effect.map((content) => (content === undefined ? undefined : decode(directory, filepath, content, claude))),
        Effect.orElseSucceed(() => undefined),
      ),
    ).pipe(
      Effect.map((commands) =>
        commands.filter((command): command is { name: string; info: ConfigCommand.Info } => command !== undefined),
      ),
    )
  })
}

function decode(directory: string, filepath: string, content: string, claude: boolean) {
  const markdown = ConfigMarkdown.parseOption(content)
  if (!markdown) return
  // Claude Code model aliases such as `sonnet` are not provider/model references.
  const { model, ...data } = markdown.data
  const info = Option.getOrUndefined(
    decodeCommand({ ...data, ...(claude || model === undefined ? {} : { model }), template: markdown.content.trim() }),
  )
  if (!info) return
  return {
    name: path
      .relative(directory, filepath)
      .replaceAll("\\", "/")
      .replace(/^(command|commands)\//, "")
      .replace(/\.md$/, ""),
    info,
  }
}

function evaluateTemplate(
  template: string,
  input: string,
  services: {
    readonly location: Location.Info
    readonly processes: AppProcess.Interface
    readonly shell: ShellSelect.Interface
  },
) {
  return Effect.gen(function* () {
    const args = parseArguments(input)
    const placeholders = template.match(placeholderRegex) ?? []
    const last = Math.max(0, ...placeholders.map((item) => Number(item.slice(1))))
    const expanded = template.replaceAll(placeholderRegex, (_, index) => {
      const position = Number(index)
      const argIndex = position - 1
      if (argIndex >= args.length) return ""
      if (position === last) return args.slice(argIndex).join(" ")
      return args[argIndex]
    })
    const withArguments = expanded.replaceAll("$ARGUMENTS", () => input)
    const text =
      placeholders.length === 0 && !template.includes("$ARGUMENTS") && input.trim()
        ? `${withArguments}\n\n${input}`.trim()
        : withArguments.trim()
    const matches = Array.from(text.matchAll(shellRegex))
    if (matches.length === 0) return text
    const shell = yield* services.shell.resolve({ priority: "config" })
    const outputs = yield* Effect.forEach(
      matches,
      (match) => {
        const source = match[1] ?? ""
        return services.processes
          .run(
            ChildProcess.make(shell, ShellSelect.args(shell, source), {
              cwd: services.location.directory,
              stdin: "ignore",
            }),
            { combineOutput: true },
          )
          .pipe(
            Effect.map((result) => (result.output ?? Buffer.concat([result.stdout, result.stderr])).toString("utf8")),
            Effect.mapError(
              (error) => new Error(`Shell interpolation failed for ${JSON.stringify(source)}: ${error.message}`),
            ),
          )
      },
      { concurrency: 2 },
    )
    const iterator = outputs[Symbol.iterator]()
    return text.replace(shellRegex, () => iterator.next().value ?? "")
  })
}

function parseArguments(input: string) {
  return (input.match(argsRegex) ?? []).map((arg) => arg.replace(quoteTrimRegex, ""))
}

const argsRegex = /(?:\[Image\s+\d+\]|"[^"]*"|'[^']*'|[^\s"']+)/gi
const placeholderRegex = /\$(\d+)/g
const quoteTrimRegex = /^["']|["']$/g
const shellRegex = /!`([^`]+)`/g
