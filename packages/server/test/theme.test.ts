import fs from "node:fs/promises"
import path from "node:path"
import { expect } from "bun:test"
import { Extension } from "@supercode/plugin/extension"
import { Effect, Predicate } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"
import { listThemes } from "../src/themes"

const assets = path.join(import.meta.dir, "../../tui/src/theme/assets")

it.live("serves validated config themes and reports invalid ones", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-theme-endpoint-")))
    const global = path.join(tmp.path, "global")
    yield* Effect.promise(async () => {
      await fs.mkdir(path.join(global, "themes"), { recursive: true })
      await fs.copyFile(path.join(assets, "dracula.json"), path.join(global, "themes", "dracula.json"))
      await fs.copyFile(path.join(assets, "brightened.json"), path.join(global, "themes", "brightened.json"))
      await fs.writeFile(path.join(global, "themes", "broken.json"), "{")
      await fs.writeFile(path.join(global, "themes", "empty.json"), JSON.stringify({ base: {} }))
      await fs.writeFile(path.join(global, "themes", "notes.txt"), "ignored")
    })
    const handler = yield* ServerFetch.make({
      database: { path: ":memory:" },
      config: { directory: global },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const body = yield* Effect.promise(() =>
      handler(new Request("http://supercode.local/api/theme")).then(async (res) => {
        expect(res.status).toBe(200)
        return (await res.json()) as unknown
      }),
    )
    if (!Predicate.isObject(body) || !Predicate.isObject(body.data)) throw new Error("Expected a theme response")
    const data = body.data as {
      themes: { id: string; modes: string[]; colors: Record<string, Record<string, string>> }[]
      invalid: { id: string; message: string }[]
    }
    expect(data.themes.map((t) => t.id)).toEqual(["brightened", "dracula"])
    expect(data.themes.find((t) => t.id === "dracula")?.modes).toEqual(["dark"])
    expect(data.themes.find((t) => t.id === "brightened")?.modes).toEqual(["light"])
    expect(data.themes.find((t) => t.id === "dracula")?.colors["dark"]?.["background.base"]).toMatch(/^#[\da-f]{6,8}$/i)
    expect(data.invalid.map((t) => t.id)).toEqual(["broken", "empty"])
    expect(data.invalid.find((t) => t.id === "broken")?.message).toBe("broken.json is not valid JSON")
  }),
)

it.live("lists extension themes only from intact enabled extensions and flags low contrast", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-theme-ext-")))
    const root = path.join(tmp.path, "extensions")
    const src = path.join(tmp.path, "src")
    const cfg = path.join(tmp.path, "cfg")
    const doc = JSON.parse(yield* Effect.promise(() => fs.readFile(path.join(assets, "dracula.json"), "utf8"))) as {
      base: { background: { base: string }; text: { base: string } }
    }
    const dim = { ...doc, base: { ...doc.base, text: { ...doc.base.text, base: doc.base.background.base } } }
    const res = yield* Effect.promise(async () => {
      await fs.mkdir(path.join(src, "themes"), { recursive: true })
      await fs.writeFile(
        path.join(src, Extension.manifestFile),
        JSON.stringify({
          id: "acme.pack",
          name: "Pack",
          version: "1.0.0",
          permissions: [],
          contributes: {
            themes: [
              { id: "dim", path: "themes/dim.json" },
              { id: "escape", path: "../outside.json" },
              { id: "bad", path: "themes/bad.json" },
            ],
          },
        }),
      )
      await fs.writeFile(path.join(src, "themes", "dim.json"), JSON.stringify(dim))
      await fs.writeFile(path.join(src, "themes", "bad.json"), JSON.stringify({ base: {} }))
      await Extension.install(root, src, "1.0.0")
      const off = await listThemes(cfg, root, "1.0.0")
      await Extension.setEnabled(root, "acme.pack", true)
      const on = await listThemes(cfg, root, "1.0.0")
      return { off, on }
    })
    expect(res.off).toEqual({ themes: [], invalid: [] })
    expect(res.on.themes.map((t) => [t.id, t.source, t.extension])).toEqual([
      ["acme.pack/dim", "extension", "acme.pack"],
    ])
    expect(res.on.themes[0]?.issues.some((i) => i.startsWith("dark: text.base on background.base"))).toBe(true)
    expect(res.on.invalid.map((t) => [t.id, t.message])).toEqual([
      ["acme.pack/escape", "../outside.json is outside the extension"],
      ["acme.pack/bad", expect.stringContaining("")],
    ])
  }),
)
