export * as Lsp from "./lsp.js"

import { Context, Effect, Layer, Schema } from "effect"
import { createHash } from "node:crypto"
import path from "path"
import { fileURLToPath, pathToFileURL } from "node:url"
import { Lsp } from "@supercode/schema/lsp"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { LspClient } from "./lsp/client.js"
import { Location } from "./location.js"
import { Ripgrep } from "./ripgrep.js"
import { State } from "./state.js"

export interface Server {
  readonly name: string
  readonly extensions: readonly string[]
  readonly command: readonly string[]
  readonly env?: Record<string, string>
  readonly initialization?: Record<string, unknown>
}

type Data = { servers: Map<string, Server> }

export type Editor = {
  set: (server: Server) => void
  remove: (name: string) => void
}

export const Operation = Lsp.Operation
export type Operation = typeof Operation.Type

export interface Item {
  readonly path: string
  readonly line: number
  readonly character: number
  readonly name?: string
  readonly text?: string
}

export interface Result {
  readonly backend: "lsp" | "text"
  readonly semantic: boolean
  readonly server?: string
  readonly revision: string
  readonly reason?: string
  readonly items: readonly Item[]
}

export interface Capability extends LspClient.Capabilities {
  readonly server?: string
}

export interface QueryInput {
  readonly op: Operation
  readonly file: string
  readonly line: number
  readonly character: number
  readonly revision?: string
  readonly text?: string
}

export class StaleError extends Schema.TaggedError<StaleError>()("Lsp.StaleError", {
  file: Schema.String,
  expected: Schema.String,
  actual: Schema.String,
}) {
  override get message() {
    return `${this.file} changed since revision ${this.expected} (now ${this.actual}); re-run the query`
  }
}

export class FileError extends Schema.TaggedError<FileError>()("Lsp.FileError", {
  file: Schema.String,
  message: Schema.String,
}) {}

export interface Interface extends State.Transformable<Editor> {
  readonly capabilities: (file: string) => Effect.Effect<Capability>
  readonly query: (input: QueryInput) => Effect.Effect<Result, StaleError | FileError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Lsp") {}

const none: LspClient.Capabilities = { definition: false, references: false, symbols: false }

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const location = yield* Location.Service
    const ripgrep = yield* Ripgrep.Service
    const clients = new Map<string, Promise<LspClient.Interface>>()
    const state = State.create<Data, Editor>({
      name: "lsp",
      initial: () => ({ servers: new Map() }),
      editor: (editor) => ({
        set: (server) => void editor.servers.set(server.name, server),
        remove: (name) => void editor.servers.delete(name),
      }),
    })

    yield* Effect.addFinalizer(() =>
      Effect.promise(() =>
        Promise.all([...clients.values()].map((c) => c.then((client) => client.close()).catch(() => undefined))),
      ),
    )

    const serverFor = (file: string) =>
      [...state.get().servers.values()].find((server) => server.extensions.includes(path.extname(file)))

    const clientFor = (server: Server) => {
      const key = JSON.stringify([server.name, server.command, server.env, server.initialization])
      const cached = clients.get(key)
      if (cached) return cached
      const created = LspClient.connect({
        command: server.command,
        cwd: location.directory,
        env: server.env,
        initialization: server.initialization,
      })
      clients.set(key, created)
      created.catch(() => clients.delete(key))
      return created
    }

    const capabilities = Effect.fn("Lsp.capabilities")(function* (file: string) {
      const server = serverFor(file)
      if (!server) return { ...none }
      const caps = yield* Effect.promise(() => clientFor(server)).pipe(
        Effect.map((client) => client.capabilities),
        Effect.orElseSucceed(() => none),
      )
      return { ...caps, server: server.name }
    })

    const query = Effect.fn("Lsp.query")(function* (input: QueryInput) {
      const text =
        input.text ??
        (yield* Effect.tryPromise({
          try: () => Bun.file(input.file).text(),
          catch: () => new FileError({ file: input.file, message: `Unable to read ${input.file}` }),
        }))
      const revision = createHash("sha256").update(text).digest("hex").slice(0, 16)
      if (input.revision && input.revision !== revision)
        return yield* new StaleError({ file: input.file, expected: input.revision, actual: revision })

      const server = serverFor(input.file)
      const fallback = (reason: string) => textFallback(input, text, revision, reason)
      if (!server) return yield* fallback(`No language server configured for ${path.extname(input.file) || input.file}`)

      const attempt = yield* Effect.tryPromise(async () => {
        const client = await clientFor(server)
        if (!client.capabilities[input.op]) return { unsupported: true as const }
        const uri = pathToFileURL(input.file).href
        client.sync(uri, path.extname(input.file).slice(1), text)
        const pos = { line: input.line - 1, character: input.character - 1 }
        if (input.op === "symbols") return { items: flatten(await client.symbols(uri), input.file) }
        const locs = input.op === "definition" ? await client.definition(uri, pos) : await client.references(uri, pos)
        return { items: locs.map(toItem) }
      }).pipe(Effect.option)

      if (attempt._tag === "None") return yield* fallback(`${server.name} failed to answer; results are text matches`)
      if ("unsupported" in attempt.value)
        return yield* fallback(`${server.name} does not support ${input.op}; results are text matches`)
      return {
        backend: "lsp",
        semantic: true,
        server: server.name,
        revision,
        items: attempt.value.items,
      } satisfies Result
    })

    const textFallback = (input: QueryInput, text: string, revision: string, reason: string) =>
      Effect.gen(function* () {
        const base = { backend: "text", semantic: false, revision, reason } as const
        if (input.op === "symbols") return { ...base, items: [] } satisfies Result
        const word = wordAt(text.split("\n")[input.line - 1] ?? "", input.character - 1)
        if (!word) return { ...base, reason: `${reason}; no identifier at position`, items: [] } satisfies Result
        const matches = yield* ripgrep
          .grep({ cwd: location.directory, pattern: `\\b${word}\\b`, limit: 200 })
          .pipe(Effect.orElseSucceed(() => []))
        return {
          ...base,
          items: matches.map((match) => ({
            path: path.resolve(location.directory, match.entry.path),
            line: match.line,
            character: (match.submatches[0]?.start ?? 0) + 1,
            text: match.text.trim(),
          })),
        } satisfies Result
      })

    return Service.of({ transform: state.transform, reload: state.reload, capabilities, query })
  }),
)

const wordAt = (line: string, idx: number) => {
  const re = /[A-Za-z_$][\w$]*/g
  for (const m of line.matchAll(re)) if (idx >= m.index && idx <= m.index + m[0].length) return m[0]
  return undefined
}

const toItem = (loc: LspClient.Location): Item => ({
  path: fileURLToPath(loc.uri),
  line: loc.range.start.line + 1,
  character: loc.range.start.character + 1,
})

const flatten = (symbols: readonly LspClient.Symbol[], file: string): Item[] =>
  symbols.flatMap((sym) => [
    { path: file, name: sym.name, line: sym.range.start.line + 1, character: sym.range.start.character + 1 },
    ...flatten(sym.children, file),
  ])

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [Location.node, Ripgrep.node],
})
