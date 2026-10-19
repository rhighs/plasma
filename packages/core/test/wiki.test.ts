import fs from "node:fs/promises"
import path from "node:path"
import { describe, expect } from "bun:test"
import { Effect, Layer } from "effect"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { Wiki } from "@supercode/core/wiki"
import { location } from "./fixture/location"
import { tmpdirScoped } from "./fixture/tmpdir"
import { it } from "./lib/effect"

const at = (directory: string) =>
  Layer.succeed(Location.Service, Location.Service.of(location({ directory: AbsolutePath.make(directory) })))

describe("Wiki", () => {
  it.live("lists generated pages and reads one by path, excluding scratch directories", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      const root = path.join(tmp.path, ".superwiki")
      yield* Effect.promise(async () => {
        await fs.mkdir(path.join(root, "pages"), { recursive: true })
        await fs.mkdir(path.join(root, "intermediate"))
        await fs.writeFile(path.join(root, "pages", "core.md"), "# Core\n")
        await fs.writeFile(path.join(root, "knowledge-graph.json"), "{}")
        await fs.writeFile(path.join(root, "intermediate", "batch-0.json"), "{}")
        await fs.writeFile(path.join(root, "pages", "image.png"), "x")
      })
      const body = Effect.gen(function* () {
        const index = yield* Wiki.list()
        expect(index.root).toBe(root)
        expect(index.pages.map((page) => page.path)).toEqual(["knowledge-graph.json", "pages/core.md"])
        const page = yield* Wiki.read("pages/core.md")
        expect(page).toMatchObject({ path: "pages/core.md", content: "# Core\n" })
        expect(page.revision).toHaveLength(16)
      }).pipe(Effect.provide(at(tmp.path)))
      yield* body
    }),
  )

  it.live("answers an absent wiki with an empty index and refuses escapes, scratch files and unknown pages", () =>
    Effect.gen(function* () {
      const tmp = yield* tmpdirScoped()
      yield* Effect.promise(async () => {
        await fs.mkdir(path.join(tmp.path, ".superwiki", "intermediate"), { recursive: true })
        await fs.writeFile(path.join(tmp.path, ".superwiki", "intermediate", "a.json"), "{}")
        await fs.writeFile(path.join(tmp.path, "secret.md"), "secret")
        await fs.symlink(path.join(tmp.path, "secret.md"), path.join(tmp.path, ".superwiki", "link.md"))
      })
      const empty = yield* tmpdirScoped()
      yield* Effect.gen(function* () {
        expect((yield* Wiki.list()).pages).toEqual([])
      }).pipe(Effect.provide(at(empty.path)))
      yield* Effect.gen(function* () {
        expect((yield* Wiki.read("../secret.md").pipe(Effect.flip))._tag).toBe("Wiki.InvalidPathError")
        expect((yield* Wiki.read("intermediate/a.json").pipe(Effect.flip))._tag).toBe("Wiki.InvalidPathError")
        expect((yield* Wiki.read("/etc/hosts").pipe(Effect.flip))._tag).toBe("Wiki.InvalidPathError")
        expect((yield* Wiki.read("link.md").pipe(Effect.flip))._tag).toBe("Wiki.NotFoundError")
        expect((yield* Wiki.read("missing.md").pipe(Effect.flip))._tag).toBe("Wiki.NotFoundError")
      }).pipe(Effect.provide(at(tmp.path)))
    }),
  )
})
