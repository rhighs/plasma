import { readdir, readFile } from "node:fs/promises"
import path from "node:path"
import { Extension } from "@supercode/plugin/extension"
import { Theme } from "@supercode/schema/theme"
import { flattenTheme, themeIssues, themeModes } from "@supercode/schema/theme-resolve"
import { Schema } from "effect"

const decode = Schema.decodeUnknownSync(Theme.ThemeDocument)
const decodeJson = Schema.decodeUnknownSync(Schema.fromJsonString(Schema.Unknown))

export async function listThemes(cfg: string, extRoot: string, host: string): Promise<Theme.List> {
  const entries = await readdir(path.join(cfg, "themes"), { withFileTypes: true }).catch(() => [])
  const files = entries
    .filter((e) => (e.isFile() || e.isSymbolicLink()) && path.extname(e.name) === ".json")
    .map((e) => e.name)
    .sort()
  const local = await Promise.all(
    files.map(async (name) => {
      const id = path.basename(name, ".json")
      const raw = await readFile(path.join(cfg, "themes", name), "utf8").then(
        (text) => ({ text }),
        () => ({ err: `${name} could not be read` }),
      )
      return "text" in raw
        ? build({ id, source: "config" }, parse(raw.text, name))
        : fail({ id, source: "config" }, raw.err)
    }),
  )
  const contributed = await Extension.themes(extRoot, host).then(
    (all) =>
      all.map((t) => {
        const head = { id: `${t.extension}/${t.id}`, source: "extension" as const, extension: t.extension }
        return "error" in t ? fail(head, t.error) : build(head, validate(t.value))
      }),
    () => [],
  )
  const all = [...local, ...contributed]
  return {
    themes: all.flatMap((r) => ("entry" in r ? [r.entry] : [])),
    invalid: all.flatMap((r) => ("invalid" in r ? [r.invalid] : [])),
  }
}

type Head = { id: string; source: Theme.Source; extension?: string }
type Doc = { doc: Theme.ThemeDocument } | { err: string }
type Result = { entry: Theme.Entry } | { invalid: Theme.Invalid }

function parse(text: string, name: string): Doc {
  try {
    return validate(decodeJson(text))
  } catch {
    return { err: `${name} is not valid JSON` }
  }
}

function validate(value: unknown): Doc {
  try {
    return { doc: decode(value) }
  } catch (err) {
    return { err: err instanceof Error ? err.message : String(err) }
  }
}

function fail(head: Head, message: string): Result {
  return { invalid: { ...head, message } }
}

function build(head: Head, res: Doc): Result {
  if ("err" in res) return fail(head, res.err)
  try {
    const modes = themeModes(res.doc)
    const colors = Object.fromEntries(modes.map((m) => [m, flattenTheme(res.doc, m)]))
    return {
      entry: {
        ...head,
        modes,
        colors,
        issues: modes.flatMap((m) => themeIssues(colors[m]!).map((i) => `${m}: ${i}`)),
      },
    }
  } catch (err) {
    return fail(head, err instanceof Error ? err.message : String(err))
  }
}
