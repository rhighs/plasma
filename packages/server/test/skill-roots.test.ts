import { expect } from "bun:test"
import fs from "fs/promises"
import path from "path"
import { Effect } from "effect"
import { tmpdir } from "../../core/test/fixture/tmpdir"
import { it } from "../../core/test/lib/effect"
import { ServerFetch } from "../src/fetch"

type Root = { source: string; type: string; status: string; skills: number }

it.live("skill roots report which sources the server found and what they hold", () =>
  Effect.gen(function* () {
    const tmp = yield* Effect.acquireDisposable(Effect.promise(() => tmpdir("supercode-skill-roots-")))
    const shipped = path.join(tmp.path, ".agents", "skills")
    const absent = path.join(tmp.path, "elsewhere")
    yield* Effect.promise(async () => {
      await fs.mkdir(path.join(shipped, "ship"), { recursive: true })
      await fs.writeFile(path.join(shipped, "ship", "SKILL.md"), "---\nname: ship\ndescription: Ship it\n---\n# ship")
      await fs.writeFile(path.join(tmp.path, "supercode.json"), JSON.stringify({ skills: [absent] }))
    })
    const handler = yield* ServerFetch.make({
      app: { version: "test" },
      database: { path: ":memory:" },
      fs: { filewatcher: false },
      models: { fetch: false },
    })
    const get = (route: string) =>
      Effect.promise(async () => {
        const res = await handler(
          new Request(`http://supercode.local${route}?location[directory]=${encodeURIComponent(tmp.path)}`),
        )
        return { status: res.status, body: (await res.json()) as { data: Root[] } }
      })

    const roots = yield* get("/api/skill/root")
    const list = yield* get("/api/skill")

    expect(roots.status).toBe(200)
    const real = yield* Effect.promise(() => fs.realpath(shipped))
    expect(roots.body.data.find((root) => root.source === shipped || root.source === real)).toMatchObject({
      type: "directory",
      status: "loaded",
      skills: 1,
    })
    expect(roots.body.data.find((root) => root.source === absent)).toMatchObject({ status: "missing", skills: 0 })
    expect(list.body.data.map((skill) => (skill as unknown as { id: string }).id)).toContain("ship")
  }).pipe(Effect.scoped),
)
