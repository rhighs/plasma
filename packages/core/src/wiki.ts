export * as Wiki from "./wiki.js"

import { Wiki } from "@supercode/schema/wiki"
import { createHash } from "node:crypto"
import { readdir, realpath, stat } from "node:fs/promises"
import path from "node:path"
import { Effect, Schema } from "effect"
import { Location } from "./location.js"

export const DIRECTORY = ".superwiki"

const SKIPPED = new Set(["intermediate", "tmp", "node_modules"])

const READABLE = new Set([".md", ".json", ".txt"])

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("Wiki.NotFoundError", {
  path: Schema.String,
}) {}

export class InvalidPathError extends Schema.TaggedError<InvalidPathError>()("Wiki.InvalidPathError", {
  path: Schema.String,
}) {}

export const list = Effect.fn("Wiki.list")(function* () {
  const location = yield* Location.Service
  const root = path.join(location.directory, DIRECTORY)
  const pages = yield* Effect.tryPromise(() => walk(root, "")).pipe(Effect.orElseSucceed((): Wiki.Page[] => []))
  return { root, pages: pages.toSorted((a, b) => a.path.localeCompare(b.path)) } satisfies Wiki.Index
})

export const read = Effect.fn("Wiki.read")(function* (page: string) {
  const location = yield* Location.Service
  const root = path.join(location.directory, DIRECTORY)
  const target = path.resolve(root, page)
  const rel = path.relative(root, target)
  if (!page || rel.startsWith("..") || path.isAbsolute(rel) || !READABLE.has(path.extname(target)))
    return yield* new InvalidPathError({ path: page })
  if (rel.split(path.sep).some((part) => SKIPPED.has(part))) return yield* new InvalidPathError({ path: page })
  const info = yield* Effect.tryPromise(async () => {
    const [real, base] = await Promise.all([realpath(target), realpath(root)])
    if (path.relative(base, real).startsWith("..")) throw new Error("outside")
    const val = await stat(real)
    if (!val.isFile()) throw new Error("not a file")
    return val
  }).pipe(Effect.mapError(() => new NotFoundError({ path: page })))
  const content = yield* Effect.promise(() => Bun.file(target).text())
  return {
    path: rel.split(path.sep).join("/"),
    content,
    revision: createHash("sha256").update(content).digest("hex").slice(0, 16),
    modified: info.mtimeMs,
  } satisfies Wiki.Content
})

const walk = async (root: string, rel: string): Promise<Wiki.Page[]> => {
  const entries = await readdir(path.join(root, rel), { withFileTypes: true })
  const nested = await Promise.all(
    entries.map(async (entry): Promise<Wiki.Page[]> => {
      if (SKIPPED.has(entry.name)) return []
      const next = path.join(rel, entry.name)
      if (entry.isDirectory()) return walk(root, next)
      if (!entry.isFile() || !READABLE.has(path.extname(entry.name))) return []
      const info = await stat(path.join(root, next))
      return [{ path: next.split(path.sep).join("/"), size: info.size, modified: info.mtimeMs }]
    }),
  )
  return nested.flat()
}
